use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustx_common::app::KeymapCache;
use rustx_common::gfx::{Canvas, FontCache, ScaledCanvas};
use rustx_common::icons::{draw_symbol, Symbol};
use rustx_common::theme::{self as th, adwaita, AccentPalette};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::*;
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

pub const WIDTH: i32 = 340;
pub const HEIGHT: i32 = 360;
pub const RADIUS: i32 = adwaita::RADIUS_MD;

// Disjoint spring key namespace 0x05__ reserved for clipboard.rs
pub const KEY_CLIP_HOVER_Y: u64 = 0x0501_0000_0000_0000;
pub const KEY_CLIP_HOVER_A: u64 = 0x0502_0000_0000_0000;
const ROW_TOP: i32 = 62;
const ROW_STEP: i32 = 36;
const VISIBLE: usize = 8;
const CHUNK: usize = 64 * 1024;
const MAX_ITEM: usize = 32 * 1024 * 1024;
const MAX_HISTORY: usize = 64 * 1024 * 1024;
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(5);

fn max_chunk(conn: &RustConnection) -> usize {
    conn.maximum_request_bytes()
        .saturating_sub(32)
        .min(CHUNK)
        .max(1)
}

#[derive(Clone)]
struct Item {
    target: Atom,
    bytes: Arc<[u8]>,
    preview: String,
}

struct Incoming {
    window: Window,
    time: Timestamp,
    target: Atom,
    incremental: Option<Vec<u8>>,
    deadline: Instant,
}

struct Outgoing {
    requestor: Window,
    property: Atom,
    target: Atom,
    item: Item,
    offset: usize,
    deadline: Instant,
}

pub struct Clipboard {
    root: Window,
    window: Window,
    selection: Atom,
    property: Atom,
    png: Atom,
    jpeg: Atom,
    utf8: Atom,
    text_plain: Atom,
    targets: Atom,
    incr: Atom,
    incoming: Option<Incoming>,
    outgoing: Vec<Outgoing>,
    requestor_masks: HashMap<Window, EventMask>,
    active: Option<Item>,
    history: Vec<Item>,
    filter: String,
    scroll: usize,
    hover_row: Option<usize>,
    hover_del: bool,
    hover_clear: bool,
    pub focus: Option<(Window, Window)>,
}

pub enum Click {
    Stay,
    Paste,
}

impl Clipboard {
    pub fn new(conn: &RustConnection, root: Window) -> Result<Self, Box<dyn std::error::Error>> {
        let atom = |name: &[u8]| -> Result<Atom, Box<dyn std::error::Error>> {
            Ok(conn.intern_atom(false, name)?.reply()?.atom)
        };
        let window = conn.generate_id()?;
        conn.create_window(
            0,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )?
        .check()?;
        let mut clipboard = Self {
            root,
            window,
            selection: atom(b"CLIPBOARD")?,
            property: atom(b"_RUSTX_CLIPBOARD_DATA")?,
            png: atom(b"image/png")?,
            jpeg: atom(b"image/jpeg")?,
            utf8: atom(b"UTF8_STRING")?,
            text_plain: atom(b"text/plain;charset=utf-8")?,
            targets: atom(b"TARGETS")?,
            incr: atom(b"INCR")?,
            incoming: None,
            outgoing: Vec::new(),
            requestor_masks: HashMap::new(),
            active: None,
            history: Vec::new(),
            filter: String::new(),
            scroll: 0,
            hover_row: None,
            hover_del: false,
            hover_clear: false,
            focus: None,
        };
        conn.xfixes_query_version(2, 0)?.reply()?;
        conn.xfixes_select_selection_input(
            window,
            clipboard.selection,
            SelectionEventMask::SET_SELECTION_OWNER
                | SelectionEventMask::SELECTION_WINDOW_DESTROY
                | SelectionEventMask::SELECTION_CLIENT_CLOSE,
        )?
        .check()?;
        if conn
            .get_selection_owner(clipboard.selection)?
            .reply()?
            .owner
            != x11rb::NONE
        {
            clipboard.request(conn, clipboard.png, x11rb::CURRENT_TIME);
        }
        Ok(clipboard)
    }

    fn request(&mut self, conn: &RustConnection, target: Atom, time: Timestamp) {
        self.cancel_incoming(conn);
        let Ok(window) = conn.generate_id() else {
            return;
        };
        let _ = conn.create_window(
            0,
            window,
            self.root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        );
        let _ = conn.convert_selection(window, self.selection, target, self.property, time);
        self.incoming = Some(Incoming {
            window,
            time,
            target,
            incremental: None,
            deadline: Instant::now() + TRANSFER_TIMEOUT,
        });
    }

    fn cancel_incoming(&mut self, conn: &RustConnection) {
        if let Some(incoming) = self.incoming.take() {
            let _ = conn.destroy_window(incoming.window);
        }
    }

    fn fallback(&mut self, conn: &RustConnection, incoming: Incoming) {
        let _ = conn.destroy_window(incoming.window);
        if incoming.target == self.png {
            self.request(conn, self.jpeg, incoming.time);
        } else if incoming.target == self.jpeg {
            self.request(conn, self.utf8, incoming.time);
        } else if incoming.target == self.utf8 {
            self.request(conn, self.text_plain, incoming.time);
        }
    }

    fn remember(&mut self, item: Item) {
        if item.bytes.len() > MAX_HISTORY {
            return;
        }
        self.history
            .retain(|old| old.target != item.target || old.bytes != item.bytes);
        self.history.insert(0, item);
        let mut total = 0;
        self.history.truncate(
            self.history
                .iter()
                .take(25)
                .take_while(|entry| {
                    total += entry.bytes.len();
                    total <= MAX_HISTORY
                })
                .count(),
        );
        self.scroll = self
            .scroll
            .min(self.filtered().count().saturating_sub(VISIBLE));
    }

    fn make_item(&self, target: Atom, bytes: Vec<u8>) -> Option<Item> {
        if bytes.is_empty() || bytes.len() > MAX_ITEM {
            return None;
        }
        let preview = if target == self.png || target == self.jpeg {
            let (format, label) = if target == self.png {
                (image::ImageFormat::Png, "PNG")
            } else {
                (image::ImageFormat::Jpeg, "JPEG")
            };
            let (w, h) = image::ImageReader::with_format(Cursor::new(&bytes), format)
                .into_dimensions()
                .ok()?;
            format!("{w} × {h} · {label}")
        } else {
            let text = std::str::from_utf8(&bytes).ok()?;
            text.chars()
                .take(150)
                .map(|ch| if ch.is_control() { ' ' } else { ch })
                .collect()
        };
        let target = if target == self.text_plain {
            self.utf8
        } else {
            target
        };
        Some(Item {
            target,
            bytes: bytes.into(),
            preview,
        })
    }

    pub fn copy_png(&mut self, conn: &RustConnection, bytes: Vec<u8>) -> bool {
        let Some(item) = self.make_item(self.png, bytes) else {
            return false;
        };
        if !self.own(conn, item.clone(), x11rb::CURRENT_TIME) {
            return false;
        }
        self.remember(item);
        true
    }

    fn own(&mut self, conn: &RustConnection, item: Item, time: Timestamp) -> bool {
        // X silently ignores stale selection timestamps. Don't paste another owner's data.
        if conn.set_selection_owner(self.window, self.selection, time).is_err()
            || !conn.get_selection_owner(self.selection).ok().and_then(|c| c.reply().ok())
                .is_some_and(|r| r.owner == self.window)
        {
            return false;
        }
        self.cancel_incoming(conn);
        self.active = Some(item);
        true
    }

    fn property(&self, conn: &RustConnection, window: Window) -> Option<GetPropertyReply> {
        let reply = conn
            .get_property(
                true,
                window,
                self.property,
                AtomEnum::ANY,
                0,
                (MAX_ITEM / 4) as u32,
            )
            .ok()?
            .reply()
            .ok()?;
        if reply.bytes_after != 0 {
            return None;
        }
        Some(reply)
    }

    // Returns whether the visible history changed.
    pub fn event(&mut self, conn: &RustConnection, event: &Event) -> bool {
        match event {
            Event::XfixesSelectionNotify(e)
                if e.window == self.window && e.selection == self.selection =>
            {
                self.cancel_incoming(conn);
                if e.owner != self.window && e.owner != x11rb::NONE {
                    self.request(conn, self.png, e.timestamp);
                }
            }
            Event::SelectionClear(e) if e.owner == self.window && e.selection == self.selection => {
                if conn
                    .get_selection_owner(self.selection)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .is_some_and(|r| r.owner != self.window)
                {
                    self.active = None;
                }
            }
            Event::SelectionNotify(e)
                if e.selection == self.selection
                    && self
                        .incoming
                        .as_ref()
                        .is_some_and(|i| i.window == e.requestor && i.target == e.target) =>
            {
                let mut incoming = self.incoming.take().unwrap();
                if e.property == self.property {
                    if let Some(reply) = self.property(conn, incoming.window) {
                        if reply.type_ == self.incr
                            && reply
                                .value32()
                                .and_then(|mut v| v.next())
                                .is_some_and(|size| size as usize <= MAX_ITEM)
                        {
                            incoming.incremental = Some(Vec::new());
                            incoming.deadline = Instant::now() + TRANSFER_TIMEOUT;
                            self.incoming = Some(incoming);
                            return false;
                        }
                        if reply.type_ == incoming.target && reply.format == 8 {
                            if let Some(item) = self.make_item(incoming.target, reply.value) {
                                let _ = conn.destroy_window(incoming.window);
                                self.remember(item);
                                return true;
                            }
                        }
                    }
                }
                self.fallback(conn, incoming);
            }
            Event::PropertyNotify(e)
                if e.atom == self.property
                    && e.state == Property::NEW_VALUE
                    && self
                        .incoming
                        .as_ref()
                        .is_some_and(|i| i.window == e.window && i.incremental.is_some()) =>
            {
                let mut incoming = self.incoming.take().unwrap();
                let Some(reply) = self.property(conn, incoming.window) else {
                    self.fallback(conn, incoming);
                    return false;
                };
                let mut bytes = incoming.incremental.take().unwrap();
                if reply.type_ != incoming.target || reply.format != 8 {
                    self.fallback(conn, incoming);
                    return false;
                }
                if reply.value.is_empty() {
                    if let Some(item) = self.make_item(incoming.target, bytes) {
                        let _ = conn.destroy_window(incoming.window);
                        self.remember(item);
                        return true;
                    }
                } else if bytes.len() + reply.value.len() <= MAX_ITEM {
                    bytes.extend(reply.value);
                    incoming.incremental = Some(bytes);
                    incoming.deadline = Instant::now() + TRANSFER_TIMEOUT;
                    self.incoming = Some(incoming);
                    return false;
                }
                self.fallback(conn, incoming);
            }
            Event::SelectionRequest(e)
                if e.owner == self.window && e.selection == self.selection =>
            {
                self.serve(conn, e);
            }
            Event::DestroyNotify(e) => {
                self.outgoing.retain(|t| t.requestor != e.window);
                self.requestor_masks.remove(&e.window);
            }
            Event::PropertyNotify(e) if e.state == Property::DELETE => {
                if let Some(index) = self
                    .outgoing
                    .iter()
                    .position(|t| t.requestor == e.window && t.property == e.atom)
                {
                    let chunk = max_chunk(conn);
                    let transfer = &mut self.outgoing[index];
                    let end = (transfer.offset + chunk).min(transfer.item.bytes.len());
                    let _ = conn.change_property8(
                        PropMode::REPLACE,
                        e.window,
                        e.atom,
                        transfer.target,
                        &transfer.item.bytes[transfer.offset..end],
                    );
                    if end == transfer.offset {
                        self.outgoing.swap_remove(index);
                        self.release_requestor(conn, e.window);
                    } else {
                        transfer.offset = end;
                        transfer.deadline = Instant::now() + TRANSFER_TIMEOUT;
                    }
                }
            }
            _ => {}
        }
        false
    }

    fn serve(&mut self, conn: &RustConnection, e: &SelectionRequestEvent) {
        let property = if e.property == x11rb::NONE {
            e.target
        } else {
            e.property
        };
        let accepted = e.requestor != self.window
            && self.active.as_ref().is_some_and(|item| {
                if e.target == self.targets {
                    let targets = [self.targets, item.target, self.text_plain];
                    let count = if item.target == self.utf8 { 3 } else { 2 };
                    conn.change_property32(
                        PropMode::REPLACE,
                        e.requestor,
                        property,
                        AtomEnum::ATOM,
                        &targets[..count],
                    )
                    .is_ok()
                } else if e.target != item.target
                    && !(item.target == self.utf8 && e.target == self.text_plain)
                {
                    false
                } else if item.bytes.len()
                    <= conn
                        .maximum_request_bytes()
                        .saturating_sub(32)
                        .min(256 * 1024)
                {
                    conn.change_property8(
                        PropMode::REPLACE,
                        e.requestor,
                        property,
                        e.target,
                        &item.bytes,
                    )
                    .is_ok()
                } else if self.outgoing.len() < 8
                    && !self
                        .outgoing
                        .iter()
                        .any(|t| t.requestor == e.requestor && t.property == property)
                {
                    // Record only the mask bits serve() adds so release_requestor never clobbers shell changes.
                    let Some(attrs) = conn
                        .get_window_attributes(e.requestor)
                        .ok()
                        .and_then(|c| c.reply().ok())
                    else {
                        return false;
                    };
                    let needed = EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY;
                    let added = EventMask::from(u32::from(needed) & !u32::from(attrs.your_event_mask));
                    if added != EventMask::NO_EVENT {
                        let entry = self
                            .requestor_masks
                            .entry(e.requestor)
                            .or_insert(EventMask::NO_EVENT);
                        *entry |= added;
                        let _ = conn.change_window_attributes(
                            e.requestor,
                            &ChangeWindowAttributesAux::new()
                                .event_mask(attrs.your_event_mask | added),
                        );
                    }
                    let _ = conn.change_property32(
                        PropMode::REPLACE,
                        e.requestor,
                        property,
                        self.incr,
                        &[item.bytes.len() as u32],
                    );
                    self.outgoing.push(Outgoing {
                        requestor: e.requestor,
                        property,
                        target: e.target,
                        item: item.clone(),
                        offset: 0,
                        deadline: Instant::now() + TRANSFER_TIMEOUT,
                    });
                    true
                } else {
                    false
                }
            });
        let _ = conn.send_event(
            false,
            e.requestor,
            EventMask::NO_EVENT,
            SelectionNotifyEvent {
                response_type: SELECTION_NOTIFY_EVENT,
                sequence: 0,
                time: e.time,
                requestor: e.requestor,
                selection: e.selection,
                target: e.target,
                property: if accepted { property } else { x11rb::NONE },
            },
        );
    }

    fn release_requestor(&mut self, conn: &RustConnection, requestor: Window) {
        if !self.outgoing.iter().any(|t| t.requestor == requestor) {
            if let Some(added) = self.requestor_masks.remove(&requestor) {
                if let Some(attrs) = conn
                    .get_window_attributes(requestor)
                    .ok()
                    .and_then(|c| c.reply().ok())
                {
                    let mask = EventMask::from(u32::from(attrs.your_event_mask) & !u32::from(added));
                    let _ = conn.change_window_attributes(
                        requestor,
                        &ChangeWindowAttributesAux::new().event_mask(mask),
                    );
                }
            }
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.incoming.iter().map(|i| i.deadline)
            .chain(self.outgoing.iter().map(|t| t.deadline))
            .min()
    }

    pub fn expire(&mut self, conn: &RustConnection) {
        let now = Instant::now();
        if self
            .incoming
            .as_ref()
            .is_some_and(|incoming| incoming.deadline <= now)
        {
            let incoming = self.incoming.take().unwrap();
            self.fallback(conn, incoming);
        }
        while let Some(index) = self.outgoing.iter().position(|t| t.deadline <= now) {
            let transfer = self.outgoing.swap_remove(index);
            self.release_requestor(conn, transfer.requestor);
        }
    }

    pub fn reset_filter(&mut self) {
        self.filter.clear();
        self.scroll = 0;
    }

    fn filtered(&self) -> impl Iterator<Item = (usize, &Item)> {
        let filter = self.filter.to_lowercase();
        self.history
            .iter()
            .enumerate()
            .filter(move |(_, item)| item.preview.to_lowercase().contains(&filter))
    }

    pub fn key(&mut self, sym: u32, ch: Option<char>) {
        if sym == 0xff08 {
            self.filter.pop();
        } else if let Some(ch) =
            ch.filter(|ch| !ch.is_control() && self.filter.chars().count() < 30)
        {
            self.filter.push(ch);
        }
        self.scroll = 0;
    }

    pub fn click(
        &mut self,
        conn: &RustConnection,
        x: i32,
        y: i32,
        button: u8,
        time: Timestamp,
    ) -> Click {
        match button {
            4 => self.scroll = self.scroll.saturating_sub(1),
            5 => {
                self.scroll = (self.scroll + 1).min(self.filtered().count().saturating_sub(VISIBLE))
            }
            1 if (264..328).contains(&x) && (12..46).contains(&y) => {
                self.cancel_incoming(conn);
                self.history.clear();
            }
            1 if (12..328).contains(&x)
                && (ROW_TOP..ROW_TOP + VISIBLE as i32 * ROW_STEP).contains(&y)
                && (y - ROW_TOP) % ROW_STEP < ROW_STEP - 3 =>
            {
                let row = (y - ROW_TOP) as usize / ROW_STEP as usize;
                let index = self.filtered().nth(self.scroll + row).map(|(i, _)| i);
                if let Some(index) = index {
                    if x >= 292 {
                        self.history.remove(index);
                    } else {
                        let item = self.history[index].clone();
                        if !self.own(conn, item.clone(), time) {
                            return Click::Stay;
                        }
                        self.remember(item);
                        return Click::Paste;
                    }
                }
            }
            _ => {}
        }
        self.scroll = self
            .scroll
            .min(self.filtered().count().saturating_sub(VISIBLE));
        Click::Stay
    }

    pub fn set_hover(&mut self, x: i32, y: i32) -> bool {
        let (row, del, clear) = hover_hit(x, y, self.visible_count());
        let changed = row != self.hover_row || del != self.hover_del || clear != self.hover_clear;
        self.hover_row = row;
        self.hover_del = del;
        self.hover_clear = clear;
        changed
    }

    pub fn clear_hover(&mut self) -> bool {
        let changed = self.hover_row.is_some() || self.hover_del || self.hover_clear;
        self.hover_row = None;
        self.hover_del = false;
        self.hover_clear = false;
        changed
    }

    pub fn hover_row(&self) -> Option<usize> {
        self.hover_row
    }

    pub fn hover_row_y(row: usize) -> i32 {
        ROW_TOP + row as i32 * ROW_STEP
    }

    fn visible_count(&self) -> usize {
        self.filtered().skip(self.scroll).take(VISIBLE).count()
    }

    pub fn draw(
        &self,
        canvas: &mut Canvas,
        fonts: &mut FontCache,
        scale: f32,
        accent: AccentPalette,
        hover_y: f32,
        hover_alpha: f32,
    ) {
        let mut sc = ScaledCanvas::new(canvas, scale);
        sc.fill_rounded_rect(12, 12, 244, 34, adwaita::RADIUS_SM, accent.input_bg, 255);
        if !self.filter.is_empty() {
            sc.stroke_rounded_rect(11, 11, 246, 36, adwaita::RADIUS_SM + 1, accent.primary, 55);
            sc.stroke_rounded_rect(12, 12, 244, 34, adwaita::RADIUS_SM, accent.primary, 195);
        } else {
            sc.stroke_rounded_rect(12, 12, 244, 34, adwaita::RADIUS_SM, accent.border_subtle, 190);
        }
        let filter = if self.filter.is_empty() {
            "Filter clipboard…"
        } else {
            &self.filter
        };
        let filter = sc.truncate_text(fonts, filter, 12.0, 224);
        sc.draw_text(
            fonts,
            &filter,
            22,
            34,
            12.0,
            if self.filter.is_empty() { accent.text_muted } else { accent.text_primary },
        );
        let clear_bg = if self.hover_clear { accent.danger_solid } else { accent.surface_elevated };
        let clear_fg = if self.hover_clear { th::DANGER_TEXT } else { accent.text_primary };
        sc.fill_rounded_rect(264, 12, 64, 34, adwaita::RADIUS_SM, clear_bg, 255);
        sc.stroke_rounded_rect(264, 12, 64, 34, adwaita::RADIUS_SM, accent.border_hairline, 180);
        sc.draw_text_bold(fonts, "Clear", 281, 34, 12.0, clear_fg);
        let visible_rows: Vec<_> = self.filtered().skip(self.scroll).take(VISIBLE).collect();
        if visible_rows.is_empty() {
            sc.draw_text(fonts, "No clipboard items", 22, 84, 12.0, accent.text_muted);
            return;
        }
        // Pass 1: base row cards
        for row in 0..visible_rows.len() {
            let y = ROW_TOP + row as i32 * ROW_STEP;
            sc.fill_rounded_rect(12, y, 316, ROW_STEP - 3, adwaita::RADIUS_SM, accent.surface_elevated, 255);
        }
        // Sliding spring hover highlight (fades smoothly in and out even after mouse leave)
        let ha = (hover_alpha.clamp(0.0, 1.0) * 245.0).round() as u8;
        if ha > 5 {
            let hy = hover_y
                .round()
                .clamp(ROW_TOP as f32, (ROW_TOP + (visible_rows.len().saturating_sub(1) as i32) * ROW_STEP) as f32)
                as i32;
            sc.fill_rounded_rect(12, hy, 316, ROW_STEP - 3, adwaita::RADIUS_SM, accent.surface_active, ha);
        }
        // Pass 2: borders, icons, text, and delete buttons
        for (row, (_, item)) in visible_rows.iter().enumerate() {
            let y = ROW_TOP + row as i32 * ROW_STEP;
            let del_hov = self.hover_row == Some(row) && self.hover_del;
            sc.stroke_rounded_rect(12, y, 316, ROW_STEP - 3, adwaita::RADIUS_SM, accent.border_hairline, 160);
            let mut x = 22;
            if item.target == self.png || item.target == self.jpeg {
                sc.stroke_rounded_rect(x, y + 9, 18, 14, 3, accent.soft_fg, 255);
                sc.fill_circle(x + 6, y + 14, 2.0, accent.soft_fg, 255);
                sc.fill_rect(x + 9, y + 17, 6, 3, accent.soft_fg, 255);
                x += 26;
            }
            let preview = sc.truncate_text(fonts, &item.preview, 12.0, 284 - x);
            sc.draw_text(fonts, &preview, x, y + 21, 12.0, accent.text_primary);
            if del_hov {
                sc.fill_circle(310, y + 16, 9.0, accent.danger_solid, 235);
            }
            draw_symbol(
                &mut sc,
                Symbol::Close,
                310,
                y + 16,
                12,
                if del_hov { th::DANGER_TEXT } else { accent.text_muted },
            );
        }
    }
}

fn hover_hit(x: i32, y: i32, visible_rows: usize) -> (Option<usize>, bool, bool) {
    if (264..328).contains(&x) && (12..46).contains(&y) {
        return (None, false, true);
    }
    if (12..328).contains(&x)
        && (ROW_TOP..ROW_TOP + VISIBLE as i32 * ROW_STEP).contains(&y)
        && (y - ROW_TOP) % ROW_STEP < ROW_STEP - 3
    {
        let row = (y - ROW_TOP) as usize / ROW_STEP as usize;
        if row < visible_rows {
            return (Some(row), x >= 292, false);
        }
    }
    (None, false, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_hover_hit_matches_click_rects() {
        assert_eq!(hover_hit(280, 28, 3), (None, false, true));
        assert_eq!(hover_hit(100, ROW_TOP + 4, 3), (Some(0), false, false));
        assert_eq!(hover_hit(300, ROW_TOP + 4, 3), (Some(0), true, false));
        assert_eq!(hover_hit(100, ROW_TOP + 3 * ROW_STEP + 4, 3), (None, false, false));
        assert_eq!(hover_hit(100, ROW_TOP + ROW_STEP - 1, 3), (None, false, false));
    }
}

pub fn paste(
    conn: &RustConnection,
    keymap: &KeymapCache,
    root: Window,
    focus: Window,
    client: Window,
) {
    // The focused widget may have been destroyed or reparented while the menu was open.
    let mut ancestor = focus;
    for _ in 0..32 {
        if ancestor == client || ancestor == root {
            break;
        }
        let Some(tree) = conn.query_tree(ancestor).ok().and_then(|c| c.reply().ok()) else {
            return;
        };
        ancestor = tree.parent;
    }
    if ancestor != client {
        return;
    }
    let class_of = |window| {
        conn.get_property(false, window, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .filter(|reply| !reply.value.is_empty())
            .map(|reply| String::from_utf8_lossy(&reply.value).to_ascii_lowercase())
    };
    let class = class_of(focus)
        .or_else(|| class_of(client))
        .unwrap_or_default();
    let terminal = [
        "terminal",
        "xterm",
        "kitty",
        "alacritty",
        "konsole",
        "wezterm",
        "foot",
        "terminator",
        "tilix",
        "urxvt",
        "st-256color",
        "ghostty",
        "xfce4-terminal",
    ]
    .iter()
    .any(|name| class.contains(name))
        || class.split('\0').any(|part| part == "st");
    if !conn
        .set_input_focus(InputFocus::POINTER_ROOT, focus, x11rb::CURRENT_TIME)
        .ok()
        .is_some_and(|cookie| cookie.check().is_ok())
    {
        return;
    }
    let setup = conn.setup();
    let find = |sym| {
        (setup.min_keycode..=setup.max_keycode)
            .find(|&code| keymap.keycode_to_key(code, false).0 == sym)
    };
    let Some(ctrl) = find(0xffe3) else { return };
    let Some(v) = find(u32::from(b'v')) else {
        return;
    };
    let shift = if terminal {
        let Some(shift) = find(0xffe1) else { return };
        Some(shift)
    } else {
        None
    };
    let Some(down) = conn.query_keymap().ok().and_then(|cookie| cookie.reply().ok()) else {
        return;
    };
    let pressed = |code: u8| down.keys[usize::from(code / 8)] & (1 << (code % 8)) != 0;
    if pressed(v) {
        return;
    }
    let modifiers: Vec<_> = [Some(ctrl), shift]
        .into_iter()
        .flatten()
        .filter(|&code| !pressed(code))
        .collect();
    let fake = |kind, code| {
        let _ = conn.xtest_fake_input(kind, code, 0, root, 0, 0, 0);
    };
    for &code in &modifiers {
        fake(KEY_PRESS_EVENT, code);
    }
    fake(KEY_PRESS_EVENT, v);
    fake(KEY_RELEASE_EVENT, v);
    for &code in modifiers.iter().rev() {
        fake(KEY_RELEASE_EVENT, code);
    }
}

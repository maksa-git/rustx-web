use rustx_common::app::{
    draw_btn, draw_input, draw_pill, draw_slider, draw_status_bar, draw_vscrollbar, draw_wavy_slider,
    fmt_duration, wait_x11_or_pipe, AppCursor, AppWindow, ContextMenu, FileDialog, FileDialogMode,
    FileDialogOutcome, SelfPipe, KEY_BACKSPACE, KEY_ESCAPE, KEY_SPACE,
};
use rustx_common::gfx::{union_expose_rect, Canvas, FontCache, ScaledCanvas};
use rustx_common::theme::AccentPalette;
use rustx_media::audio_decode::{probe_audio_meta, AudioPlayer, PlaybackState, TrackMeta};
use rustx_media::classify::is_audio_ext;
use std::fs;
use std::path::{Path, PathBuf};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

const CARD_H: i32 = 228;
const QUEUE_BAR_H: i32 = 38;
const ROW_H: i32 = 32;
const STATUS_H: i32 = 24;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RepeatMode {
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn next(self) -> Self {
        match self {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            RepeatMode::Off => "Repeat: Off",
            RepeatMode::All => "Repeat: All",
            RepeatMode::One => "Repeat: One",
        }
    }
}

#[derive(Clone)]
struct PlaylistItem {
    path: PathBuf,
    meta: TrackMeta,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DialogPurpose {
    AddFile,
    AddFolder,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverZone {
    None,
    PrevBtn,
    PlayBtn,
    StopBtn,
    NextBtn,
    ShuffleBtn,
    RepeatBtn,
    MuteBtn,
    SeekSlider,
    VolSlider,
    AddFileBtn,
    AddFolderBtn,
    ClearBtn,
    SearchInput,
    QueueRow(usize),
}

pub fn next_track_index(
    cur: usize,
    len: usize,
    repeat: RepeatMode,
    shuffle: bool,
    step: usize,
) -> Option<usize> {
    if len == 0 {
        return None;
    }
    if repeat == RepeatMode::One {
        return Some(cur.min(len - 1));
    }
    if shuffle && len > 1 {
        let pick = (cur.wrapping_mul(2654435761) ^ step.wrapping_add(1)) % len;
        return Some(if pick == cur { (cur + 1) % len } else { pick });
    }
    if cur + 1 < len {
        Some(cur + 1)
    } else if repeat == RepeatMode::All {
        Some(0)
    } else {
        None
    }
}

fn collect_audio_dir(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| is_audio_ext(&e.to_ascii_lowercase()))
                    .unwrap_or(false)
        })
        .collect();
    files.sort_by(|a, b| {
        a.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase()
            .cmp(&b.file_name().and_then(|s| s.to_str()).unwrap_or("").to_lowercase())
    });
    files
}

struct AudioApp {
    queue: Vec<PlaylistItem>,
    filtered: Vec<usize>,
    active_idx: Option<usize>,
    player: AudioPlayer,
    volume: u8,
    muted: bool,
    repeat: RepeatMode,
    shuffle: bool,
    shuffle_step: usize,
    filter: String,
    filter_focused: bool,
    scroll: usize,
    dragging_seek: bool,
    dragging_vol: bool,
    status_msg: Option<String>,
    hover: HoverZone,
    ctx_menu: Option<ContextMenu>,
    dialog: Option<(FileDialog, DialogPurpose)>,
    last_click: Option<(usize, std::time::Instant)>,
}

impl AudioApp {
    fn rebuild_filter(&mut self) {
        let q = self.filter.trim().to_lowercase();
        self.filtered = self
            .queue
            .iter()
            .enumerate()
            .filter(|(_, it)| {
                q.is_empty()
                    || it.meta.title.to_lowercase().contains(&q)
                    || it.meta.artist.to_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect();
        self.scroll = 0;
    }

    fn add_path(&mut self, p: &Path) {
        if p.is_dir() {
            for f in collect_audio_dir(p) {
                self.add_path(&f);
            }
        } else if p.is_file() && !self.queue.iter().any(|q| q.path == p) {
            let meta = probe_audio_meta(p);
            self.queue.push(PlaylistItem {
                path: p.to_path_buf(),
                meta,
            });
        }
    }

    fn play_idx(&mut self, idx: usize, pipe: &SelfPipe, win: &AppWindow) {
        let Some(item) = self.queue.get(idx).cloned() else {
            return;
        };
        self.active_idx = Some(idx);
        self.status_msg = None;
        let p = pipe.clone();
        self.player.play(item.path.clone(), item.meta.duration_secs, move || p.wake());
        win.set_title(&format!("{} — RustX Audio", item.meta.title));
    }

    fn visible_rows(win_h: i32) -> usize {
        ((win_h - CARD_H - QUEUE_BAR_H - STATUS_H) / ROW_H).max(3) as usize
    }

    fn hit_test(&self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> HoverZone {
        if ly < CARD_H {
            if ly >= 142 && ly <= 170 {
                if lx >= 190 && lx <= 238 {
                    return HoverZone::PrevBtn;
                }
                if lx >= 244 && lx <= 316 {
                    return HoverZone::PlayBtn;
                }
                if lx >= 322 && lx <= 370 {
                    return HoverZone::StopBtn;
                }
                if lx >= 376 && lx <= 424 {
                    return HoverZone::NextBtn;
                }
                if lx >= 438 && lx <= 504 {
                    return HoverZone::ShuffleBtn;
                }
                if lx >= 510 && lx <= 596 {
                    return HoverZone::RepeatBtn;
                }
            }
            if ly >= 182 && ly <= 210 {
                let vol_w = 104;
                let vol_x = win_w - 20 - vol_w;
                let mute_x = vol_x - 54;
                if lx >= mute_x && lx <= mute_x + 48 {
                    return HoverZone::MuteBtn;
                }
                if lx >= vol_x - 8 && lx <= vol_x + vol_w + 8 {
                    return HoverZone::VolSlider;
                }
                let seek_x = 190 + 42;
                let seek_w = (mute_x - 56 - seek_x).max(60);
                if lx >= seek_x - 8 && lx <= seek_x + seek_w + 8 {
                    return HoverZone::SeekSlider;
                }
            }
            return HoverZone::None;
        }

        if ly < CARD_H + QUEUE_BAR_H {
            let y = CARD_H + 6;
            if ly >= y && ly <= y + 26 {
                if lx >= 14 && lx <= 78 {
                    return HoverZone::AddFileBtn;
                }
                if lx >= 84 && lx <= 162 {
                    return HoverZone::AddFolderBtn;
                }
                if lx >= 168 && lx <= 220 {
                    return HoverZone::ClearBtn;
                }
                if lx >= win_w - 220 && lx <= win_w - 14 {
                    return HoverZone::SearchInput;
                }
            }
            return HoverZone::None;
        }

        let list_y = CARD_H + QUEUE_BAR_H;
        let vis = Self::visible_rows(win_h);
        if ly >= list_y && ly < win_h - STATUS_H {
            let row = ((ly - list_y) / ROW_H) as usize;
            if row < vis && self.scroll + row < self.filtered.len() {
                return HoverZone::QueueRow(self.scroll + row);
            }
        }
        HoverZone::None
    }
}

fn draw_app(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    app: &AudioApp,
    win_w: i32,
    win_h: i32,
    scale: f32,
    accent: AccentPalette,
) {
    canvas.clear(accent.bg_base);
    let mut sc = ScaledCanvas::new(canvas, scale);

    // Player Hero Card (M3 22px flat tonal surface)
    sc.fill_rounded_rect(10, 8, win_w - 20, CARD_H - 14, 22, accent.bg_header, 255);
    sc.stroke_rounded_rect(10, 8, win_w - 20, CARD_H - 14, 22, accent.border_hairline, 190);

    // Artwork / Live Spectrum Card
    sc.fill_rounded_rect(18, 16, 156, 194, 18, accent.bg_sidebar, 255);
    sc.stroke_rounded_rect(18, 16, 156, 194, 18, accent.border_hairline, 210);
    let bars = app.player.spectrum_bars();
    for (i, &val) in bars.iter().enumerate() {
        let bx = 28 + (i as i32) * 6;
        let bh = ((val * 124.0).round() as i32).clamp(4, 124);
        let by = 196 - bh;
        let col = if i % 2 == 0 { accent.primary } else { accent.tertiary };
        sc.fill_rounded_rect(bx, by, 4, bh, 2, col, 235);
    }

    let cur_item = app.active_idx.and_then(|i| app.queue.get(i));
    let title = cur_item.map(|i| i.meta.title.as_str()).unwrap_or("No Track Selected");
    let artist = cur_item
        .map(|i| {
            if i.meta.artist.is_empty() {
                "Local Audio".to_string()
            } else if i.meta.album.is_empty() {
                i.meta.artist.clone()
            } else {
                format!("{}  ·  {}", i.meta.artist, i.meta.album)
            }
        })
        .unwrap_or_else(|| "Open an MP3, FLAC, OGG, WAV, or AAC track".to_string());

    let t_disp = sc.truncate_text_bold(fonts, title, 18.0, win_w - 220);
    sc.draw_text_bold(fonts, &t_disp, 190, 44, 18.0, accent.text_primary);
    let a_disp = sc.truncate_text(fonts, &artist, 12.5, win_w - 220);
    sc.draw_text(fonts, &a_disp, 190, 68, 12.5, accent.text_secondary);

    if let Some(it) = cur_item {
        let badge = format!(
            "{}  ·  {} Hz  ·  {} ch",
            it.meta.codec,
            it.meta.sample_rate,
            it.meta.channels
        );
        draw_pill(&mut sc, fonts, 190, 84, 210, 24, &badge, true, false, accent);
    }

    let st = app.player.state();
    let play_lbl = match st {
        PlaybackState::Playing => "Pause",
        PlaybackState::Paused => "Resume",
        PlaybackState::Stopped => "Play",
    };
    draw_btn(&mut sc, fonts, 190, 142, 48, 28, "Prev", app.hover == HoverZone::PrevBtn, false, accent);
    let play_rad = if st == PlaybackState::Playing { 10 } else { 14 };
    let play_bg = if app.hover == HoverZone::PlayBtn { accent.hover } else { accent.primary };
    sc.fill_rounded_rect(244, 142, 72, 28, play_rad, play_bg, 255);
    let ptw = sc.measure_text_bold(fonts, play_lbl, 11.5);
    sc.draw_text_bold(fonts, play_lbl, 244 + (72 - ptw) / 2, 160, 11.5, accent.on_primary);
    draw_btn(&mut sc, fonts, 322, 142, 48, 28, "Stop", app.hover == HoverZone::StopBtn, false, accent);
    draw_btn(&mut sc, fonts, 376, 142, 48, 28, "Next", app.hover == HoverZone::NextBtn, false, accent);
    draw_btn(&mut sc, fonts, 438, 142, 66, 28, "Shuffle", app.hover == HoverZone::ShuffleBtn, app.shuffle, accent);
    draw_btn(
        &mut sc,
        fonts,
        510,
        142,
        86,
        28,
        app.repeat.label(),
        app.hover == HoverZone::RepeatBtn,
        app.repeat != RepeatMode::Off,
        accent,
    );

    // Seek + Volume Row
    let pos_s = app.player.position_secs();
    let dur_s = app.player.duration_secs();
    let vol_w = 104;
    let vol_x = win_w - 22 - vol_w;
    let mute_x = vol_x - 54;
    let seek_x = 190 + 42;
    let seek_w = (mute_x - 56 - seek_x).max(60);

    sc.draw_text(fonts, &fmt_duration(pos_s), 190, 200, 11.0, accent.text_secondary);
    let seek_frac = if dur_s > 0.1 { (pos_s / dur_s) as f32 } else { 0.0 };
    let wave_phase = if st == PlaybackState::Playing { (pos_s as f32) * 3.0 } else { 0.0 };
    draw_wavy_slider(
        &mut sc,
        seek_x,
        196,
        seek_w,
        seek_frac,
        app.hover == HoverZone::SeekSlider,
        wave_phase,
        accent,
    );
    sc.draw_text(fonts, &fmt_duration(dur_s), seek_x + seek_w + 10, 200, 11.0, accent.text_muted);

    draw_btn(
        &mut sc,
        fonts,
        mute_x,
        184,
        48,
        24,
        if app.muted { "Muted" } else { "Vol" },
        app.hover == HoverZone::MuteBtn,
        app.muted,
        accent,
    );
    draw_slider(
        &mut sc,
        vol_x,
        196,
        vol_w,
        app.volume as f32 / 100.0,
        app.hover == HoverZone::VolSlider,
        accent,
    );

    // Queue Toolbar
    sc.fill_rect(0, CARD_H, win_w, QUEUE_BAR_H, accent.bg_sidebar, 255);
    sc.fill_rect(0, CARD_H + QUEUE_BAR_H - 1, win_w, 1, accent.border_hairline, 255);
    draw_btn(&mut sc, fonts, 14, CARD_H + 6, 64, 26, "+ File", app.hover == HoverZone::AddFileBtn, false, accent);
    draw_btn(&mut sc, fonts, 84, CARD_H + 6, 78, 26, "+ Folder", app.hover == HoverZone::AddFolderBtn, false, accent);
    draw_btn(&mut sc, fonts, 168, CARD_H + 6, 52, 26, "Clear", app.hover == HoverZone::ClearBtn, false, accent);
    draw_input(
        &mut sc,
        fonts,
        win_w - 220,
        CARD_H + 6,
        206,
        26,
        &app.filter,
        "Filter playlist...",
        app.filter_focused,
        accent,
    );

    // Queue Rows (M3 14px pill items)
    let list_y = CARD_H + QUEUE_BAR_H;
    let vis = AudioApp::visible_rows(win_h);
    for r in 0..vis {
        let Some(&q_idx) = app.filtered.get(app.scroll + r) else { break };
        let item = &app.queue[q_idx];
        let ry = list_y + (r as i32) * ROW_H;
        let act = app.active_idx == Some(q_idx);
        let hov = app.hover == HoverZone::QueueRow(app.scroll + r);
        if act {
            sc.fill_rounded_rect(10, ry + 2, win_w - 26, ROW_H - 4, 14, accent.soft_bg, 255);
            sc.stroke_rounded_rect(10, ry + 2, win_w - 26, ROW_H - 4, 14, accent.primary, 190);
        } else if hov {
            sc.fill_rounded_rect(10, ry + 2, win_w - 26, ROW_H - 4, 14, accent.surface_elevated, 255);
        }
        sc.draw_text(
            fonts,
            &format!("{:02}", q_idx + 1),
            20,
            ry + 20,
            11.0,
            if act { accent.soft_fg } else { accent.text_muted },
        );
        let title_str = if item.meta.artist.is_empty() {
            item.meta.title.clone()
        } else {
            format!("{} — {}", item.meta.artist, item.meta.title)
        };
        let dt = sc.truncate_text_w(fonts, &title_str, 12.0, win_w - 150, act);
        sc.draw_text_w(fonts, &dt, 50, ry + 20, 12.0, if act { accent.soft_fg } else { accent.text_primary }, act);
        let d_lbl = if item.meta.duration_secs > 0.0 {
            fmt_duration(item.meta.duration_secs)
        } else {
            "—".to_string()
        };
        let dw = sc.measure_text(fonts, &d_lbl, 11.0);
        sc.draw_text(fonts, &d_lbl, win_w - 28 - dw, ry + 20, 11.0, accent.text_secondary);
    }

    draw_vscrollbar(
        &mut sc,
        win_w - 9,
        list_y + 2,
        (vis as i32) * ROW_H - 4,
        app.filtered.len() as i32,
        vis as i32,
        app.scroll as i32,
        accent,
    );

    let err = app.player.error();
    let left = app
        .status_msg
        .as_deref()
        .or(err.as_deref())
        .unwrap_or(match st {
            PlaybackState::Playing => "Playing",
            PlaybackState::Paused => "Paused",
            PlaybackState::Stopped => "Ready",
        });
    let right = format!("{} tracks  ·  Vol {}%", app.queue.len(), app.volume);
    draw_status_bar(&mut sc, fonts, win_w, win_h, STATUS_H, left, &right, accent);

    if let Some(ref menu) = app.ctx_menu {
        menu.draw(&mut sc, fonts, accent);
    }
    if let Some((ref dlg, _)) = app.dialog {
        dlg.draw(&mut sc, fonts, win_w, win_h, accent);
    }
}

fn main() {
    let args: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();

    let mut win = match AppWindow::new("RustX Audio", "rustx-audio", 780, 560) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };
    let mut canvas = win.init_canvas();
    let mut fonts = FontCache::new();
    let pipe = SelfPipe::new().expect("SelfPipe init failed");

    let mut app = AudioApp {
        queue: Vec::new(),
        filtered: Vec::new(),
        active_idx: None,
        player: AudioPlayer::new(85, false),
        volume: 85,
        muted: false,
        repeat: RepeatMode::Off,
        shuffle: false,
        shuffle_step: 0,
        filter: String::new(),
        filter_focused: false,
        scroll: 0,
        dragging_seek: false,
        dragging_vol: false,
        status_msg: None,
        hover: HoverZone::None,
        ctx_menu: None,
        dialog: None,
        last_click: None,
    };

    for p in &args {
        if p.is_file() {
            if let Some(parent) = p.parent() {
                app.add_path(parent);
            }
            app.add_path(p);
        } else if p.is_dir() {
            app.add_path(p);
        }
    }
    app.rebuild_filter();
    if let Some(first_file) = args.iter().find(|p| p.is_file()) {
        if let Some(idx) = app.queue.iter().position(|q| &q.path == first_file) {
            app.play_idx(idx, &pipe, &win);
        }
    } else if !app.queue.is_empty() {
        app.play_idx(0, &pipe, &win);
    }

    let mut dirty = true;
    let mut expose_rect: Option<(i32, i32, i32, i32)> = None;

    loop {
        let mut x11_broken = false;
        let mut should_exit = false;
        loop {
            let ev = match win.conn.poll_for_event() {
                Ok(v) => v,
                Err(_) => {
                    x11_broken = true;
                    break;
                }
            };
            let Some(event) = ev else { break };
            match event {
                Event::Expose(e) => {
                    expose_rect = union_expose_rect(
                        expose_rect,
                        e.x as i32,
                        e.y as i32,
                        e.width as i32,
                        e.height as i32,
                    );
                }
                Event::ConfigureNotify(e) => {
                    let nw = e.width as u32;
                    let nh = e.height as u32;
                    if nw != canvas.width || nh != canvas.height {
                        canvas.resize(nw, nh);
                        dirty = true;
                    }
                }
                Event::PropertyNotify(e) if e.window == win.screen.root => {
                    if win.refresh_scale_and_accent() {
                        dirty = true;
                    }
                }
                Event::ClientMessage(e) if win.is_close_msg(&e) => {
                    should_exit = true;
                    break;
                }
                Event::DestroyNotify(e) if e.window == win.win => {
                    should_exit = true;
                    break;
                }
                Event::MotionNotify(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);
                    if let Some((ref mut dlg, _)) = app.dialog {
                        if dlg.handle_motion(lx, ly, lw, lh) {
                            dirty = true;
                        }
                        continue;
                    }
                    if let Some(ref mut menu) = app.ctx_menu {
                        if menu.set_hover(lx, ly) {
                            dirty = true;
                        }
                        continue;
                    }
                    let vol_w = 104;
                    let vol_x = lw - 20 - vol_w;
                    let mute_x = vol_x - 54;
                    let seek_x = 190 + 42;
                    let seek_w = (mute_x - 56 - seek_x).max(60);
                    if app.dragging_seek {
                        let frac = ((lx - seek_x) as f64 / seek_w as f64).clamp(0.0, 1.0);
                        let ms = (frac * app.player.duration_secs() * 1000.0).round() as u64;
                        app.player.seek_ms(ms);
                        dirty = true;
                        continue;
                    }
                    if app.dragging_vol {
                        let frac = ((lx - vol_x) as f32 / vol_w as f32).clamp(0.0, 1.0);
                        app.volume = (frac * 100.0).round() as u8;
                        app.player.set_volume(app.volume);
                        dirty = true;
                        continue;
                    }
                    let nh = app.hit_test(lx, ly, lw, lh);
                    if nh != app.hover {
                        app.hover = nh;
                        win.set_cursor(match nh {
                            HoverZone::SearchInput => AppCursor::Text,
                            HoverZone::None => AppCursor::Default,
                            _ => AppCursor::Pointer,
                        });
                        dirty = true;
                    }
                }
                Event::ButtonRelease(e) if e.detail == 1 => {
                    app.dragging_seek = false;
                    app.dragging_vol = false;
                }
                Event::ButtonPress(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);

                    if let Some((mut dlg, purpose)) = app.dialog.take() {
                        if e.detail == 4 || e.detail == 5 {
                            if dlg.handle_wheel(if e.detail == 4 { -1 } else { 1 }, lh) {
                                dirty = true;
                            }
                            app.dialog = Some((dlg, purpose));
                        } else if e.detail == 1 {
                            match dlg.handle_click(lx, ly, lw, lh) {
                                FileDialogOutcome::None => {
                                    app.dialog = Some((dlg, purpose));
                                }
                                FileDialogOutcome::Cancelled => {}
                                FileDialogOutcome::Confirmed(path) => {
                                    let prev_len = app.queue.len();
                                    app.add_path(&path);
                                    app.rebuild_filter();
                                    if app.active_idx.is_none() && app.queue.len() > prev_len {
                                        app.play_idx(prev_len, &pipe, &win);
                                    }
                                }
                            }
                            dirty = true;
                        } else {
                            app.dialog = Some((dlg, purpose));
                        }
                        continue;
                    }

                    if e.detail == 4 || e.detail == 5 {
                        let vis = AudioApp::visible_rows(lh);
                        let max_s = app.filtered.len().saturating_sub(vis);
                        let next = if e.detail == 4 {
                            app.scroll.saturating_sub(2)
                        } else {
                            (app.scroll + 2).min(max_s)
                        };
                        if next != app.scroll {
                            app.scroll = next;
                            dirty = true;
                        }
                        continue;
                    }

                    if let Some(menu) = app.ctx_menu.take() {
                        if let Some(act) = menu.hit(lx, ly) {
                            match act {
                                1 => {
                                    if let Some(idx) = app.active_idx {
                                        app.play_idx(idx, &pipe, &win);
                                    }
                                }
                                2 => {
                                    if let Some(idx) = app.active_idx {
                                        if idx < app.queue.len() {
                                            app.queue.remove(idx);
                                            app.active_idx = None;
                                            app.rebuild_filter();
                                        }
                                    }
                                }
                                3 => {
                                    app.player.stop();
                                    app.queue.clear();
                                    app.active_idx = None;
                                    app.rebuild_filter();
                                }
                                _ => {}
                            }
                            dirty = true;
                            continue;
                        }
                        dirty = true;
                        if menu.contains(lx, ly) {
                            continue;
                        }
                    }

                    if e.detail == 3 && ly >= CARD_H + QUEUE_BAR_H {
                        if let HoverZone::QueueRow(r) = app.hit_test(lx, ly, lw, lh) {
                            if let Some(&q_idx) = app.filtered.get(r) {
                                app.active_idx = Some(q_idx);
                                app.ctx_menu = Some(ContextMenu::open(
                                    vec![
                                        ("Play Track".into(), 1, true),
                                        ("Remove from Queue".into(), 2, true),
                                        ("Clear Queue".into(), 3, true),
                                    ],
                                    lx,
                                    ly,
                                    lw,
                                    lh,
                                ));
                                dirty = true;
                            }
                        }
                        continue;
                    }

                    if e.detail == 1 {
                        let hit = app.hit_test(lx, ly, lw, lh);
                        app.filter_focused = hit == HoverZone::SearchInput;
                        let vol_w = 104;
                        let vol_x = lw - 20 - vol_w;
                        let mute_x = vol_x - 54;
                        let seek_x = 190 + 42;
                        let seek_w = (mute_x - 56 - seek_x).max(60);

                        match hit {
                            HoverZone::PlayBtn => match app.player.state() {
                                PlaybackState::Playing | PlaybackState::Paused => app.player.toggle_pause(),
                                PlaybackState::Stopped => {
                                    let idx = app.active_idx.unwrap_or(0);
                                    if !app.queue.is_empty() {
                                        app.play_idx(idx, &pipe, &win);
                                    }
                                }
                            },
                            HoverZone::StopBtn => app.player.stop(),
                            HoverZone::PrevBtn if !app.queue.is_empty() => {
                                let cur = app.active_idx.unwrap_or(0);
                                let prev = if cur == 0 { app.queue.len() - 1 } else { cur - 1 };
                                app.play_idx(prev, &pipe, &win);
                            }
                            HoverZone::NextBtn if !app.queue.is_empty() => {
                                let cur = app.active_idx.unwrap_or(0);
                                app.shuffle_step += 1;
                                if let Some(n) = next_track_index(cur, app.queue.len(), RepeatMode::All, app.shuffle, app.shuffle_step) {
                                    app.play_idx(n, &pipe, &win);
                                }
                            }
                            HoverZone::ShuffleBtn => app.shuffle = !app.shuffle,
                            HoverZone::RepeatBtn => app.repeat = app.repeat.next(),
                            HoverZone::MuteBtn => {
                                app.muted = !app.muted;
                                app.player.set_muted(app.muted);
                            }
                            HoverZone::SeekSlider => {
                                app.dragging_seek = true;
                                let frac = ((lx - seek_x) as f64 / seek_w as f64).clamp(0.0, 1.0);
                                let ms = (frac * app.player.duration_secs() * 1000.0).round() as u64;
                                app.player.seek_ms(ms);
                            }
                            HoverZone::VolSlider => {
                                app.dragging_vol = true;
                                let frac = ((lx - vol_x) as f32 / vol_w as f32).clamp(0.0, 1.0);
                                app.volume = (frac * 100.0).round() as u8;
                                app.player.set_volume(app.volume);
                            }
                            HoverZone::AddFileBtn => {
                                let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/tmp"));
                                app.dialog = Some((
                                    FileDialog::open(
                                        FileDialogMode::OpenFile,
                                        "Add Audio File",
                                        &home,
                                        "",
                                        &["mp3", "flac", "ogg", "opus", "wav", "aac", "m4a"],
                                    ),
                                    DialogPurpose::AddFile,
                                ));
                            }
                            HoverZone::AddFolderBtn => {
                                let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/tmp"));
                                app.dialog = Some((
                                    FileDialog::open(FileDialogMode::PickDir, "Add Music Folder", &home, "", &[]),
                                    DialogPurpose::AddFolder,
                                ));
                            }
                            HoverZone::ClearBtn => {
                                app.player.stop();
                                app.queue.clear();
                                app.active_idx = None;
                                app.rebuild_filter();
                            }
                            HoverZone::QueueRow(r) => {
                                let now = std::time::Instant::now();
                                let dbl = app
                                    .last_click
                                    .map(|(pr, t)| pr == r && now.duration_since(t).as_millis() < 400)
                                    .unwrap_or(false);
                                app.last_click = Some((r, now));
                                if let Some(&q_idx) = app.filtered.get(r) {
                                    if dbl {
                                        app.play_idx(q_idx, &pipe, &win);
                                    }
                                }
                            }
                            _ => {}
                        }
                        dirty = true;
                    }
                }
                Event::KeyPress(e) => {
                    let shift = e.state.contains(KeyButMask::SHIFT);
                    let (sym, ch) = win.keymap.keycode_to_key(e.detail, shift);
                    if let Some((ref mut dlg, _)) = app.dialog {
                        match dlg.handle_key(sym, ch) {
                            FileDialogOutcome::None => {}
                            FileDialogOutcome::Cancelled => app.dialog = None,
                            FileDialogOutcome::Confirmed(path) => {
                                app.dialog = None;
                                let prev_len = app.queue.len();
                                app.add_path(&path);
                                app.rebuild_filter();
                                if app.active_idx.is_none() && app.queue.len() > prev_len {
                                    app.play_idx(prev_len, &pipe, &win);
                                }
                            }
                        }
                        dirty = true;
                        continue;
                    }
                    if app.filter_focused {
                        if sym == KEY_ESCAPE {
                            app.filter.clear();
                            app.filter_focused = false;
                            app.rebuild_filter();
                        } else if sym == KEY_BACKSPACE {
                            app.filter.pop();
                            app.rebuild_filter();
                        } else if let Some(c) = ch {
                            if !c.is_control() {
                                app.filter.push(c);
                                app.rebuild_filter();
                            }
                        }
                        dirty = true;
                    } else if sym == KEY_SPACE {
                        app.player.toggle_pause();
                        dirty = true;
                    }
                }
                _ => {}
            }
        }

        if app.player.take_ended() {
            if let Some(cur) = app.active_idx {
                app.shuffle_step += 1;
                if let Some(next) = next_track_index(cur, app.queue.len(), app.repeat, app.shuffle, app.shuffle_step) {
                    app.play_idx(next, &pipe, &win);
                }
            }
            dirty = true;
        }

        if x11_broken || should_exit {
            break;
        }
        if dirty {
            let (lw, lh) = win.logical_size(&canvas);
            draw_app(&mut canvas, &mut fonts, &app, lw, lh, win.win_scale, win.accent);
        }
        if dirty || expose_rect.is_some() {
            win.present(&canvas, dirty, expose_rect);
            dirty = false;
            expose_rect = None;
        }

        let timeout = if app.player.state() == PlaybackState::Playing {
            80
        } else {
            -1
        };
        let (_, pipe_in, x_err) = wait_x11_or_pipe(win.x11_fd, pipe.fd(), timeout);
        if pipe_in {
            pipe.drain();
            dirty = true;
        }
        if x_err {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_track_respects_repeat_modes_and_shuffle() {
        assert_eq!(next_track_index(0, 3, RepeatMode::Off, false, 0), Some(1));
        assert_eq!(next_track_index(2, 3, RepeatMode::Off, false, 0), None);
        assert_eq!(next_track_index(2, 3, RepeatMode::All, false, 0), Some(0));
        assert_eq!(next_track_index(1, 3, RepeatMode::One, false, 0), Some(1));
        let s = next_track_index(1, 5, RepeatMode::All, true, 1).unwrap();
        assert_ne!(s, 1);
    }
}

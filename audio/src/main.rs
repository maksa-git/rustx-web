use rustx_common::app::{
    fmt_duration, next_poll_timeout_ms, AppCursor, AppFrame, AppWindow, SelfPipe, WindowEvent,
    KEY_BACKSPACE, KEY_ESCAPE, KEY_SPACE,
};
use rustx_common::gfx::{Canvas, FontCache, ScaledCanvas};
use rustx_common::icons::{draw_icon_badge, draw_icon_btn, Symbol};
use rustx_common::motion::{load_reduced_motion, SpringPool, BOUNCY, PRESS, SETTLE, SNAPPY};
use rustx_common::theme::{adwaita, state_layer, AccentPalette};
use rustx_common::ui::{
    draw_boxed_row, draw_card, draw_input, draw_pill, draw_status_bar, draw_vscrollbar,
    toolbar_hit, ContextMenu, FileDialog, FileDialogMode, FileDialogOutcome, Rect, ToolbarButton,
};
use rustx_media::audio_decode::{probe_audio_meta, AudioPlayer, PlaybackState, TrackMeta};
use rustx_media::classify::is_audio_ext;
use std::fs;
use std::path::{Path, PathBuf};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

const CARD_H: i32 = 228;
const QUEUE_BAR_H: i32 = 38;
const ROW_H: i32 = 32;
const STATUS_H: i32 = 24;
const SLIDER_PAD: i32 = 9;

const SP_SEEK_THUMB: u64 = 1;
const SP_VOL_THUMB: u64 = 2;
const SP_BTN_PRESS: u64 = 3;
const SP_PLAY_FEEDBACK: u64 = 4;
const SP_ROW_HOVER: u64 = 5;
const SP_TRACK_SWITCH: u64 = 6;
const SP_STATUS_FADE: u64 = 7;

const THUMB_REST: f32 = 7.0;
const THUMB_HOVER: f32 = 8.5;
const THUMB_DRAG: f32 = 9.5;

fn mute_btn_width(vol_w: i32) -> i32 {
    if vol_w > 0 { 48 } else { 36 }
}

fn slider_layout(win_w: i32) -> (i32, i32, i32, i32, i32) {
    let seek_x = 190 + 42;
    if win_w >= 540 {
        let vol_w = 104;
        let vol_x = win_w - 20 - vol_w;
        let mute_x = vol_x - 54;
        let seek_w = (mute_x - 56 - seek_x).max(60);
        (seek_x, seek_w, mute_x, vol_x, vol_w)
    } else {
        let mute_w = mute_btn_width(0);
        let mute_x = (win_w - 56).max(seek_x + 74).min(win_w - 10 - mute_w);
        let seek_w = (mute_x - 46 - seek_x).max(28);
        (seek_x, seek_w, mute_x, 0, 0)
    }
}

fn search_rect(win_w: i32) -> Rect {
    let x = (win_w - 220).max(230);
    let w = (win_w - 14 - x).max(0);
    Rect::new(x, CARD_H + 6, w, 26)
}

fn hero_btn_rects(win_w: i32) -> [Rect; 6] {
    if win_w >= 640 {
        [
            Rect::new(190, 142, 48, 28),
            Rect::new(244, 142, 78, 28),
            Rect::new(328, 142, 48, 28),
            Rect::new(382, 142, 48, 28),
            Rect::new(440, 142, 66, 28),
            Rect::new(512, 142, 106, 28),
        ]
    } else if win_w >= 480 {
        [
            Rect::new(190, 142, 34, 28),
            Rect::new(228, 142, 78, 28),
            Rect::new(310, 142, 34, 28),
            Rect::new(348, 142, 34, 28),
            Rect::new(388, 142, 34, 28),
            Rect::new(426, 142, 34, 28),
        ]
    } else {
        [
            Rect::new(190, 142, 28, 28),
            Rect::new(222, 142, 60, 28),
            Rect::new(286, 142, 28, 28),
            Rect::new(318, 142, 28, 28),
            Rect::new(0, 0, 0, 0),
            Rect::new(0, 0, 0, 0),
        ]
    }
}

fn slider_frac(lx: i32, x: i32, w: i32) -> f32 {
    let usable = (w - SLIDER_PAD * 2).max(1) as f32;
    ((lx - (x + SLIDER_PAD)) as f32 / usable).clamp(0.0, 1.0)
}

fn draw_scale_slider(
    sc: &mut ScaledCanvas,
    x: i32,
    cy: i32,
    w: i32,
    frac: f32,
    thumb_r: f32,
    accent: AccentPalette,
) {
    let frac = frac.clamp(0.0, 1.0);
    let track_h = 4;
    let ty = cy - track_h / 2;
    let r = thumb_r.clamp(6.5, 10.5);
    let usable = (w - SLIDER_PAD * 2).max(0);
    let kx = x + SLIDER_PAD + (usable as f32 * frac).round() as i32;
    if w > 0 {
        sc.fill_rounded_rect(x, ty, w, track_h, 2, accent.surface_active, 255);
    }
    let fill_w = (kx - x).clamp(0, w);
    if fill_w > 2 {
        sc.fill_rounded_rect(x, ty, fill_w, track_h, 2, accent.primary, 255);
    }
    sc.fill_circle(kx, cy + 1, r + 0.5, 0x000000, 72);
    sc.fill_circle(kx, cy, r, 0xFFFFFF, 255);
    sc.stroke_ring_arc(kx, cy, (r - 0.8).max(0.5), r, false, false, 0x000000, 48);
}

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
    if len == 0 || cur >= len {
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
    pressed: HoverZone,
    last_hover_row: Option<usize>,
    ctx_menu: Option<(ContextMenu, usize)>,
    dialog: Option<(FileDialog, DialogPurpose)>,
    last_click: Option<(usize, std::time::Instant)>,
    springs: SpringPool,
}

impl AudioApp {
    fn play_pause(&mut self, pipe: &SelfPipe, win: &AppWindow) {
        match self.player.state() {
            PlaybackState::Playing | PlaybackState::Paused => self.player.toggle_pause(),
            PlaybackState::Stopped => self.play_idx(self.active_idx.unwrap_or(0), pipe, win),
        }
        self.springs.snap(SP_PLAY_FEEDBACK, 1.0);
        self.springs.set_target(SP_PLAY_FEEDBACK, 0.0, SNAPPY);
        self.springs.snap(SP_STATUS_FADE, 0.0);
        self.springs.set_target(SP_STATUS_FADE, 1.0, SETTLE);
    }

    fn clear_queue(&mut self, win: &AppWindow) {
        self.player.stop();
        self.queue.clear();
        self.active_idx = None;
        self.rebuild_filter();
        win.set_title("RustX Audio");
    }

    fn rebuild_filter(&mut self) {
        self.last_click = None;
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
        self.springs.snap(SP_TRACK_SWITCH, 0.0);
        self.springs.set_target(SP_TRACK_SWITCH, 1.0, SNAPPY);
        self.springs.snap(SP_STATUS_FADE, 0.0);
        self.springs.set_target(SP_STATUS_FADE, 1.0, SETTLE);
        win.set_title(&format!("{} — RustX Audio", item.meta.title));
    }

    fn visible_rows(win_h: i32) -> usize {
        ((win_h - CARD_H - QUEUE_BAR_H - STATUS_H) / ROW_H).max(3) as usize
    }

    const QUEUE_BUTTONS: [ToolbarButton<HoverZone, &'static str>; 3] = [
        ToolbarButton::new(HoverZone::AddFileBtn, Rect::new(14, CARD_H + 6, 64, 26), "+ File"),
        ToolbarButton::new(HoverZone::AddFolderBtn, Rect::new(84, CARD_H + 6, 78, 26), "+ Folder"),
        ToolbarButton::new(HoverZone::ClearBtn, Rect::new(168, CARD_H + 6, 52, 26), "Clear"),
    ];

    fn hit_test(&self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> HoverZone {
        if ly < CARD_H {
            let btns = hero_btn_rects(win_w);
            let zones = [
                HoverZone::PrevBtn,
                HoverZone::PlayBtn,
                HoverZone::StopBtn,
                HoverZone::NextBtn,
                HoverZone::ShuffleBtn,
                HoverZone::RepeatBtn,
            ];
            for (r, z) in btns.iter().zip(zones) {
                if r.width > 0 && r.contains(lx, ly) {
                    return z;
                }
            }
            if ly >= 182 && ly <= 210 {
                let (seek_x, seek_w, mute_x, vol_x, vol_w) = slider_layout(win_w);
                let mute_w = mute_btn_width(vol_w);
                if lx >= mute_x && lx <= mute_x + mute_w {
                    return HoverZone::MuteBtn;
                }
                if vol_w > 0 && lx >= vol_x - 8 && lx <= vol_x + vol_w + 8 {
                    return HoverZone::VolSlider;
                }
                if lx >= seek_x - 8 && lx <= seek_x + seek_w + 8 {
                    return HoverZone::SeekSlider;
                }
            }
            return HoverZone::None;
        }

        if ly < CARD_H + QUEUE_BAR_H {
            if let Some(action) = toolbar_hit(&Self::QUEUE_BUTTONS, lx, ly) {
                return action;
            }
            let sr = search_rect(win_w);
            if sr.width >= 60 && sr.contains(lx, ly) {
                return HoverZone::SearchInput;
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

    // Player Hero Card (Adwaita 12px bordered surface)
    draw_card(&mut sc, Rect::new(10, 8, win_w - 20, CARD_H - 14), accent);

    // Artwork / Live Spectrum Card
    sc.fill_rounded_rect(18, 16, 156, 194, adwaita::RADIUS_MD, accent.bg_sidebar, 255);
    sc.stroke_rounded_rect(18, 16, 156, 194, adwaita::RADIUS_MD, accent.border_hairline, 210);
    if app.active_idx.is_none() {
        draw_icon_badge(&mut sc, Rect::new(72, 89, 48, 48), Symbol::Music, true, accent.soft_bg, accent.soft_fg, 24);
    }
    let bars = app.player.spectrum_bars();
    let alt_bar = accent.soft_fg;
    for (i, &val) in bars.iter().enumerate() {
        let bx = 28 + (i as i32) * 6;
        let bh = ((val * 124.0).round() as i32).clamp(4, 124);
        let by = 196 - bh;
        let col = if i % 2 == 0 { accent.primary } else { alt_bar };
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

    let track_t = app.springs.get_or(SP_TRACK_SWITCH, 1.0).clamp(0.0, 1.0);
    let track_dy = ((1.0 - track_t) * 3.0).round() as i32;
    let t_disp = sc.truncate_text_bold(fonts, title, 18.0, win_w - 220);
    sc.draw_text_bold(fonts, &t_disp, 190, 44 + track_dy, 18.0, accent.text_primary);
    let a_disp = sc.truncate_text(fonts, &artist, 12.5, win_w - 220);
    sc.draw_text(fonts, &a_disp, 190, 68 + track_dy, 12.5, accent.text_secondary);

    if let Some(it) = cur_item {
        let badge = format!(
            "{}  ·  {} Hz  ·  {} ch",
            it.meta.codec,
            it.meta.sample_rate,
            it.meta.channels
        );
        let max_bw = (win_w - 214).max(100);
        let bw = (sc.measure_text_bold(fonts, &badge, 11.0) + 24).min(max_bw);
        let btxt = sc.truncate_text_bold(fonts, &badge, 11.0, (bw - 18).max(40));
        draw_pill(&mut sc, fonts, 190, 84, bw, 24, &btxt, true, false, accent);
    }

    let st = app.player.state();
    let play_lbl = match st {
        PlaybackState::Playing => "Pause",
        PlaybackState::Paused => "Resume",
        PlaybackState::Stopped => "Play",
    };
    let press_dy = (app.springs.get(SP_BTN_PRESS).clamp(0.0, 1.0) * 1.5).round() as i32;
    let btns = hero_btn_rects(win_w);
    let btn_r = |idx: usize, zone: HoverZone| {
        let mut r = btns[idx];
        if app.pressed == zone {
            r.y += press_dy;
        }
        r
    };
    draw_icon_btn(&mut sc, fonts, btn_r(0, HoverZone::PrevBtn), "", Symbol::PrevTrack, app.hover == HoverZone::PrevBtn, false, accent);
    let play_fb = app.springs.get(SP_PLAY_FEEDBACK).clamp(0.0, 1.0);
    let play_bg = if app.hover == HoverZone::PlayBtn { accent.hover } else { accent.primary };
    let play_pad = (play_fb * 2.0).round() as i32;
    let base_play = btn_r(1, HoverZone::PlayBtn);
    let play_rect = Rect::new(base_play.x - play_pad, base_play.y, base_play.width + play_pad * 2, base_play.height);
    sc.fill_rounded_rect(play_rect.x, play_rect.y, play_rect.width, play_rect.height, 14, play_bg, 255);
    sc.draw_top_specular(play_rect.x, play_rect.y, play_rect.width, 14, 0xFFFFFF, 28);
    let play_lbl_draw = if base_play.width < 70 { "" } else { play_lbl };
    rustx_common::icons::draw_icon_label(&mut sc, fonts, play_rect, play_lbl_draw, if st == PlaybackState::Playing { Symbol::Pause } else { Symbol::Play }, st == PlaybackState::Playing, accent.on_primary);
    draw_icon_btn(&mut sc, fonts, btn_r(2, HoverZone::StopBtn), "", Symbol::Stop, app.hover == HoverZone::StopBtn, false, accent);
    draw_icon_btn(&mut sc, fonts, btn_r(3, HoverZone::NextBtn), "", Symbol::NextTrack, app.hover == HoverZone::NextBtn, false, accent);
    if btns[4].width > 0 {
        draw_icon_btn(&mut sc, fonts, btn_r(4, HoverZone::ShuffleBtn), "", Symbol::Shuffle, app.hover == HoverZone::ShuffleBtn, app.shuffle, accent);
    }
    if btns[5].width > 0 {
        let rep_lbl = if btns[5].width >= 90 { app.repeat.label() } else { "" };
        draw_icon_btn(&mut sc, fonts, btn_r(5, HoverZone::RepeatBtn), rep_lbl, Symbol::Repeat, app.hover == HoverZone::RepeatBtn, app.repeat != RepeatMode::Off, accent);
    }

    // Seek + Volume Row
    let pos_s = app.player.position_secs();
    let dur_s = app.player.duration_secs();
    let (seek_x, seek_w, mute_x, vol_x, vol_w) = slider_layout(win_w);

    sc.draw_text(fonts, &fmt_duration(pos_s), 190, 200, 11.0, accent.text_secondary);
    let seek_frac = if dur_s > 0.1 { (pos_s / dur_s) as f32 } else { 0.0 };
    draw_scale_slider(
        &mut sc,
        seek_x,
        196,
        seek_w,
        seek_frac,
        app.springs.get_or(SP_SEEK_THUMB, THUMB_REST),
        accent,
    );
    sc.draw_text(fonts, &fmt_duration(dur_s), seek_x + seek_w + 10, 200, 11.0, accent.text_muted);

    let mute_w = mute_btn_width(vol_w);
    draw_icon_btn(&mut sc, fonts, Rect::new(mute_x, 184, mute_w, 24), "", if app.muted { Symbol::VolumeMute } else { Symbol::Volume }, app.hover == HoverZone::MuteBtn, app.muted, accent);
    if vol_w > 0 {
        draw_scale_slider(
            &mut sc,
            vol_x,
            196,
            vol_w,
            app.volume as f32 / 100.0,
            app.springs.get_or(SP_VOL_THUMB, THUMB_REST),
            accent,
        );
    }

    // Queue Toolbar
    sc.fill_rect(0, CARD_H, win_w, QUEUE_BAR_H, accent.bg_sidebar, 255);
    sc.fill_rect(0, CARD_H + QUEUE_BAR_H - 1, win_w, 1, accent.border_hairline, 255);
    for button in &AudioApp::QUEUE_BUTTONS {
        let (label, symbol) = match button.action {
            HoverZone::AddFileBtn => ("File", Symbol::Plus),
            HoverZone::AddFolderBtn => ("Folder", Symbol::Folder),
            _ => ("", Symbol::Delete),
        };
        let mut r = button.bounds;
        if app.pressed == button.action {
            r.y += press_dy;
        }
        draw_icon_btn(&mut sc, fonts, r, label, symbol, app.hover == button.action, false, accent);
    }
    let sr = search_rect(win_w);
    if sr.width >= 60 {
        draw_input(
            &mut sc,
            fonts,
            sr.x,
            sr.y,
            sr.width,
            sr.height,
            &app.filter,
            "Filter playlist...",
            app.filter_focused,
            accent,
        );
    }

    // Queue Rows (Adwaita boxed-list)
    let list_y = CARD_H + QUEUE_BAR_H;
    let vis = AudioApp::visible_rows(win_h);
    let shown_count = app.filtered.len().saturating_sub(app.scroll).min(vis);
    let row_hover_t = app.springs.get(SP_ROW_HOVER).clamp(0.0, 1.0);
    for r in 0..shown_count {
        let Some(&q_idx) = app.filtered.get(app.scroll + r) else { break };
        let item = &app.queue[q_idx];
        let ry = list_y + (r as i32) * ROW_H;
        let act = app.active_idx == Some(q_idx);
        let hov = app.hover == HoverZone::QueueRow(app.scroll + r);
        let row_rect = Rect::new(10, ry, win_w - 26, ROW_H);
        let is_first = r == 0;
        let is_last = r + 1 == shown_count;
        draw_boxed_row(&mut sc, row_rect, is_first, is_last, false, accent);
        if act {
            let tr = if is_first { adwaita::RADIUS_MD } else { 0 };
            let br = if is_last { adwaita::RADIUS_MD } else { 0 };
            sc.fill_rounded_rect_corners(row_rect.x, row_rect.y, row_rect.width, row_rect.height - if is_last { 0 } else { 1 }, tr, tr, br, br, accent.soft_bg, 255);
        } else if hov && row_hover_t > 0.02 {
            let tr = if is_first { adwaita::RADIUS_MD } else { 0 };
            let br = if is_last { adwaita::RADIUS_MD } else { 0 };
            let bg = state_layer(accent.surface_elevated, accent.text_primary, (row_hover_t * 8.0).round() as u32);
            sc.fill_rounded_rect_corners(row_rect.x, row_rect.y, row_rect.width, row_rect.height - if is_last { 0 } else { 1 }, tr, tr, br, br, bg, 255);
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
        let dt = sc.truncate_text_w(fonts, &title_str, 12.0, (win_w - 150).max(60), act);
        sc.draw_text_w(fonts, &dt, 50, ry + 20, 12.0, if act { accent.soft_fg } else { accent.text_primary }, act);
        let d_lbl = if item.meta.duration_secs > 0.0 {
            fmt_duration(item.meta.duration_secs)
        } else {
            "—".to_string()
        };
        let dw = sc.measure_text(fonts, &d_lbl, 11.0);
        sc.draw_text(fonts, &d_lbl, win_w - 28 - dw, ry + 20, 11.0, accent.text_secondary);
    }
    if shown_count > 0 {
        sc.stroke_rounded_rect(10, list_y, win_w - 26, (shown_count as i32) * ROW_H, adwaita::RADIUS_MD, accent.border_hairline, 200);
    } else {
        let empty_msg = if app.queue.is_empty() {
            "Queue is empty — click File or Folder to add tracks"
        } else {
            "No tracks match your filter"
        };
        let ey = list_y + ((win_h - STATUS_H - list_y) / 2).max(24);
        let disp = sc.truncate_text(fonts, empty_msg, 12.0, (win_w - 48).max(80));
        let tw = sc.measure_text(fonts, &disp, 12.0);
        sc.draw_text(fonts, &disp, win_w / 2 - tw / 2, ey, 12.0, accent.text_muted);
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
    let fade_t = app.springs.get_or(SP_STATUS_FADE, 1.0).clamp(0.0, 1.0);
    let mut status_accent = accent;
    if fade_t < 0.99 {
        status_accent.text_secondary = state_layer(
            accent.bg_sidebar,
            accent.text_secondary,
            (fade_t * 100.0).round() as u32,
        );
    }
    draw_status_bar(&mut sc, fonts, win_w, win_h, STATUS_H, left, &right, status_accent);

    if let Some((ref menu, _)) = app.ctx_menu {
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
        pressed: HoverZone::None,
        last_hover_row: None,
        ctx_menu: None,
        dialog: None,
        last_click: None,
        springs: SpringPool::with_reduced_motion(load_reduced_motion()),
    };
    app.springs.snap(SP_SEEK_THUMB, THUMB_REST);
    app.springs.snap(SP_VOL_THUMB, THUMB_REST);
    app.springs.snap(SP_TRACK_SWITCH, 1.0);
    app.springs.snap(SP_STATUS_FADE, 1.0);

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

    let mut frame = AppFrame::default();

    loop {
        let mut x11_broken = false;
        let mut should_exit = false;
        loop {
            let ev = match win.poll_event() {
                Ok(v) => v,
                Err(_) => {
                    x11_broken = true;
                    break;
                }
            };
            let Some(event) = ev else { break };
            match frame.handle_event(&mut win, &mut canvas, &event) {
                WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                    should_exit = true;
                    break;
                }
                WindowEvent::SettingsChanged => {
                    app.springs.set_reduced_motion(load_reduced_motion());
                    frame.invalidate();
                    continue;
                }
                WindowEvent::Unhandled => {}
                _ => continue,
            }
            match event {
                Event::LeaveNotify(_) => {
                    if app.hover != HoverZone::None {
                        app.hover = HoverZone::None;
                        app.springs.set_target(SP_SEEK_THUMB, if app.dragging_seek { THUMB_DRAG } else { THUMB_REST }, BOUNCY);
                        app.springs.set_target(SP_VOL_THUMB, if app.dragging_vol { THUMB_DRAG } else { THUMB_REST }, BOUNCY);
                        app.springs.set_target(SP_ROW_HOVER, 0.0, SNAPPY);
                        frame.invalidate();
                    }
                }
                Event::MotionNotify(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);
                    if let Some((ref mut dlg, _)) = app.dialog {
                        if dlg.handle_motion(lx, ly, lw, lh) {
                            frame.invalidate();
                        }
                        continue;
                    }
                    if let Some((ref mut menu, _)) = app.ctx_menu {
                        if menu.set_hover(lx, ly) {
                            frame.invalidate();
                        }
                        continue;
                    }
                    let (seek_x, seek_w, _mute_x, vol_x, vol_w) = slider_layout(lw);
                    if app.dragging_seek {
                        let frac = slider_frac(lx, seek_x, seek_w) as f64;
                        let ms = (frac * app.player.duration_secs() * 1000.0).round() as u64;
                        app.player.seek_ms(ms);
                        frame.invalidate();
                        continue;
                    }
                    if app.dragging_vol {
                        let frac = slider_frac(lx, vol_x, vol_w);
                        app.volume = (frac * 100.0).round() as u8;
                        app.player.set_volume(app.volume);
                        frame.invalidate();
                        continue;
                    }
                    let nh = app.hit_test(lx, ly, lw, lh);
                    if nh != app.hover {
                        app.hover = nh;
                        app.springs.set_target(
                            SP_SEEK_THUMB,
                            if app.dragging_seek { THUMB_DRAG } else if nh == HoverZone::SeekSlider { THUMB_HOVER } else { THUMB_REST },
                            BOUNCY,
                        );
                        app.springs.set_target(
                            SP_VOL_THUMB,
                            if app.dragging_vol { THUMB_DRAG } else if nh == HoverZone::VolSlider { THUMB_HOVER } else { THUMB_REST },
                            BOUNCY,
                        );
                        if let HoverZone::QueueRow(r) = nh {
                            if app.last_hover_row != Some(r) {
                                app.last_hover_row = Some(r);
                                app.springs.snap(SP_ROW_HOVER, 0.0);
                            }
                            app.springs.set_target(SP_ROW_HOVER, 1.0, SNAPPY);
                        } else {
                            app.springs.set_target(SP_ROW_HOVER, 0.0, SNAPPY);
                        }
                        win.set_cursor(match nh {
                            HoverZone::SearchInput => AppCursor::Text,
                            HoverZone::None => AppCursor::Default,
                            _ => AppCursor::Pointer,
                        });
                        frame.invalidate();
                    }
                }
                Event::ButtonRelease(e) if e.detail == 1 => {
                    app.dragging_seek = false;
                    app.dragging_vol = false;
                    app.pressed = HoverZone::None;
                    app.springs.set_target(SP_SEEK_THUMB, if app.hover == HoverZone::SeekSlider { THUMB_HOVER } else { THUMB_REST }, BOUNCY);
                    app.springs.set_target(SP_VOL_THUMB, if app.hover == HoverZone::VolSlider { THUMB_HOVER } else { THUMB_REST }, BOUNCY);
                    frame.invalidate();
                }
                Event::ButtonPress(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);

                    if let Some((mut dlg, purpose)) = app.dialog.take() {
                        if e.detail == 4 || e.detail == 5 {
                            if dlg.handle_wheel(if e.detail == 4 { -1 } else { 1 }, lh) {
                                frame.invalidate();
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
                            frame.invalidate();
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
                            frame.invalidate();
                        }
                        continue;
                    }

                    if let Some((menu, idx)) = app.ctx_menu.take() {
                        if let Some(act) = menu.hit(lx, ly) {
                            match act {
                                1 => app.play_idx(idx, &pipe, &win),
                                2 if idx < app.queue.len() => {
                                    if app.active_idx == Some(idx) {
                                        app.player.stop();
                                        win.set_title("RustX Audio");
                                    }
                                    app.active_idx = active_after_removal(app.active_idx, idx);
                                    app.queue.remove(idx);
                                    app.rebuild_filter();
                                }
                                3 => app.clear_queue(&win),
                                _ => {}
                            }
                            frame.invalidate();
                            continue;
                        }
                        frame.invalidate();
                        if menu.contains(lx, ly) {
                            continue;
                        }
                    }

                    if e.detail == 3 && ly >= CARD_H + QUEUE_BAR_H {
                        if let HoverZone::QueueRow(r) = app.hit_test(lx, ly, lw, lh) {
                            if let Some(&q_idx) = app.filtered.get(r) {
                                app.ctx_menu = Some((ContextMenu::open(
                                    vec![
                                        ("Play Track".into(), 1, true),
                                        ("Remove from Queue".into(), 2, true),
                                        ("Clear Queue".into(), 3, true),
                                    ],
                                    lx,
                                    ly,
                                    lw,
                                    lh,
                                ), q_idx));
                                frame.invalidate();
                            }
                        }
                        continue;
                    }

                    if e.detail == 1 {
                        let hit = app.hit_test(lx, ly, lw, lh);
                        app.filter_focused = hit == HoverZone::SearchInput;
                        let (seek_x, seek_w, _mute_x, vol_x, vol_w) = slider_layout(lw);
                        if matches!(
                            hit,
                            HoverZone::PrevBtn
                                | HoverZone::PlayBtn
                                | HoverZone::StopBtn
                                | HoverZone::NextBtn
                                | HoverZone::ShuffleBtn
                                | HoverZone::RepeatBtn
                                | HoverZone::AddFileBtn
                                | HoverZone::AddFolderBtn
                                | HoverZone::ClearBtn
                        ) {
                            app.pressed = hit;
                            app.springs.snap(SP_BTN_PRESS, 1.0);
                            app.springs.set_target(SP_BTN_PRESS, 0.0, PRESS);
                        }

                        match hit {
                            HoverZone::PlayBtn => {
                                app.play_pause(&pipe, &win);
                            }
                            HoverZone::StopBtn => {
                                app.player.stop();
                                app.springs.snap(SP_STATUS_FADE, 0.0);
                                app.springs.set_target(SP_STATUS_FADE, 1.0, SETTLE);
                            }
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
                                app.springs.set_target(SP_SEEK_THUMB, THUMB_DRAG, BOUNCY);
                                let frac = slider_frac(lx, seek_x, seek_w) as f64;
                                let ms = (frac * app.player.duration_secs() * 1000.0).round() as u64;
                                app.player.seek_ms(ms);
                            }
                            HoverZone::VolSlider => {
                                app.dragging_vol = true;
                                app.springs.set_target(SP_VOL_THUMB, THUMB_DRAG, BOUNCY);
                                let frac = slider_frac(lx, vol_x, vol_w);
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
                            HoverZone::ClearBtn => app.clear_queue(&win),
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
                        frame.invalidate();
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
                        frame.invalidate();
                        continue;
                    }
                    if sym == KEY_ESCAPE && app.ctx_menu.take().is_some() {
                        frame.invalidate();
                    } else if app.filter_focused {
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
                        frame.invalidate();
                    } else if sym == KEY_SPACE {
                        app.play_pause(&pipe, &win);
                        frame.invalidate();
                    }
                }
                _ => {}
            }
        }

        if x11_broken || should_exit { break; }
        if app.player.take_ended() {
            if let Some(cur) = app.active_idx {
                app.shuffle_step += 1;
                if let Some(next) = next_track_index(cur, app.queue.len(), app.repeat, app.shuffle, app.shuffle_step) {
                    app.play_idx(next, &pipe, &win);
                }
            }
            frame.invalidate();
        }

        let was_anim = app.springs.any_active();
        let still_anim = app.springs.tick();
        if was_anim || still_anim {
            frame.invalidate();
        }
        frame.present(&win, &mut canvas, |canvas| {
            let (lw, lh) = win.logical_size(canvas);
            draw_app(canvas, &mut fonts, &app, lw, lh, win.win_scale, win.accent);
        });

        let idle_ms = if app.player.state() == PlaybackState::Playing {
            80
        } else {
            -1
        };
        let timeout = next_poll_timeout_ms(app.springs.any_active(), idle_ms);
        let Some(pipe_in) = win.wait_for_work(Some(&pipe), timeout) else {
            break;
        };
        if pipe_in {
            frame.invalidate();
        }
    }
}

fn active_after_removal(active: Option<usize>, removed: usize) -> Option<usize> {
    active.filter(|&i| i != removed).map(|i| if i > removed { i - 1 } else { i })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_edits_keep_the_same_track_or_stop() {
        assert_eq!(active_after_removal(Some(2), 0), Some(1));
        assert_eq!(active_after_removal(Some(2), 2), None);
        assert_eq!(active_after_removal(Some(2), 3), Some(2));
        assert_eq!(active_after_removal(None, 0), None);
    }

    #[test]
    fn next_track_respects_repeat_modes_and_shuffle() {
        assert_eq!(next_track_index(0, 3, RepeatMode::Off, false, 0), Some(1));
        assert_eq!(next_track_index(2, 3, RepeatMode::Off, false, 0), None);
        assert_eq!(next_track_index(2, 3, RepeatMode::All, false, 0), Some(0));
        assert_eq!(next_track_index(1, 3, RepeatMode::One, false, 0), Some(1));
        let s = next_track_index(1, 5, RepeatMode::All, true, 1).unwrap();
        assert_ne!(s, 1);
    }

    #[test]
    fn narrow_viewport_layouts_never_overlap() {
        for win_w in [360, 362, 365, 420, 480, 520, 540, 620, 640, 780] {
            let btns = hero_btn_rects(win_w);
            let active: Vec<Rect> = btns.into_iter().filter(|r| r.width > 0).collect();
            for pair in active.windows(2) {
                assert!(
                    pair[0].x + pair[0].width <= pair[1].x,
                    "hero button overlap at win_w={win_w}: {:?} vs {:?}",
                    pair[0],
                    pair[1]
                );
            }
            let last = active.last().unwrap();
            assert!(
                last.x + last.width <= win_w - 10,
                "hero button overflow at win_w={win_w}: {last:?}"
            );

            let (seek_x, seek_w, mute_x, vol_x, vol_w) = slider_layout(win_w);
            let mute_w = mute_btn_width(vol_w);
            assert!(
                seek_x + seek_w + 46 <= mute_x,
                "duration overlaps mute at win_w={win_w}: seek_x={seek_x} seek_w={seek_w} mute_x={mute_x}"
            );
            assert!(
                mute_x + mute_w <= win_w - 10,
                "mute overflows hero card at win_w={win_w}: mute_x={mute_x} mute_w={mute_w} limit={}",
                win_w - 10
            );
            for r in &active {
                assert!(
                    r.y + r.height <= 182,
                    "hero button overlaps slider/mute row at win_w={win_w}: {r:?}"
                );
            }
            if vol_w > 0 {
                assert!(
                    mute_x + mute_w <= vol_x,
                    "mute overlaps vol at win_w={win_w}: mute_x={mute_x} mute_w={mute_w} vol_x={vol_x}"
                );
                assert!(vol_x + vol_w <= win_w - 10, "vol overflows at win_w={win_w}");
            }

            let sr = search_rect(win_w);
            if sr.width >= 60 {
                assert!(sr.x >= 224, "search overlaps queue buttons at win_w={win_w}");
                assert!(sr.x + sr.width <= win_w - 10, "search overflows at win_w={win_w}");
            }
        }
    }
}

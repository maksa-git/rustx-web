use rustx_common::app::{
    fmt_duration, next_poll_timeout_ms, AppCursor, AppFrame, AppWindow, SelfPipe, WindowEvent,
    KEY_LEFT, KEY_RIGHT, KEY_SPACE,
};
use rustx_common::gfx::{scale_i32, scale_u32, Canvas, FontCache, ScaledCanvas};
use rustx_common::icons::{draw_icon_badge, draw_icon_btn, draw_icon_label, draw_symbol_state, Symbol};
use rustx_common::motion::{load_reduced_motion, SpringPool, BOUNCY, PRESS, SETTLE, SNAPPY};
use rustx_common::theme::{adwaita, state_layer, AccentPalette};
use rustx_common::worker::LatestWorker;
use rustx_common::ui::{
    draw_btn, draw_card, draw_flat_btn, draw_linked_btn, draw_pill, draw_primary_btn,
    draw_status_bar, draw_toolbar_background, toolbar_hit, ContextMenu, FileDialog, FileDialogMode,
    FileDialogOutcome, Rect, ToolbarButton,
};
use rustx_media::classify::{is_video_ext, spawn_pkg_install};
use rustx_media::video_decode::{
    fit_letterbox, has_ffmpeg, probe_video, VideoMeta, VideoPlayer, VideoState,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

const TOPBAR_H: i32 = 46;
const DOCK_H: i32 = 68;
const DOCK_MARGIN_BOTTOM: i32 = 12;
const STATUS_H: i32 = 24;
const SLIDER_PAD: i32 = 9;

const SP_SEEK_THUMB: u64 = 1;
const SP_VOL_THUMB: u64 = 2;
const SP_INFO_POP: u64 = 3;
const SP_DOCK_PRESS: u64 = 4;
const SP_PLAY_FEEDBACK: u64 = 5;
const SP_STATUS_FADE: u64 = 6;

const THUMB_REST: f32 = 7.0;
const THUMB_HOVER: f32 = 8.5;
const THUMB_DRAG: f32 = 9.5;

fn osd_palette(base: AccentPalette) -> AccentPalette {
    let win = adwaita::dark::WINDOW_BG_COLOR;
    let card = adwaita::dark::CARD_BG_COLOR;
    let popover = adwaita::dark::POPOVER_BG_COLOR;
    AccentPalette {
        bg_deep: 0x000000,
        bg_base: adwaita::dark::VIEW_BG_COLOR,
        bg_header: adwaita::dark::HEADERBAR_BG_COLOR,
        bg_sidebar: adwaita::dark::SIDEBAR_BG_COLOR,
        surface: popover,
        surface_elevated: card,
        surface_active: state_layer(card, 0xFFFFFF, 10),
        secondary_bg: card,
        secondary_fg: adwaita::dark::WINDOW_FG_COLOR,
        border_hairline: state_layer(win, 0xFFFFFF, 18),
        border_subtle: state_layer(win, 0xFFFFFF, 26),
        text_primary: adwaita::dark::WINDOW_FG_COLOR,
        text_secondary: adwaita::dark::DIM_LABEL_COLOR,
        text_muted: state_layer(win, 0xFFFFFF, 55),
        ..base
    }
}

struct DockLayout {
    dock: Rect,
    seek: Rect,
    back10: Rect,
    play: Rect,
    step: Rect,
    fwd10: Rect,
    stop: Rect,
    mute: Rect,
    vol: Rect,
}

fn dock_layout(win_w: i32, win_h: i32) -> DockLayout {
    let dock_w = (win_w - 24).clamp(280, 780).min((win_w - 8).max(240));
    let dx = (win_w - dock_w) / 2;
    let dy = (win_h - STATUS_H - DOCK_MARGIN_BOTTOM - DOCK_H).max(TOPBAR_H + 8);
    let seek_x = dx + 56;
    let seek_w = (dock_w - 112).max(60);
    let by = dy + 32;
    let show_full = dock_w >= 372;
    let back10 = Rect::new(dx + 12, by, 40, 28);
    let play = Rect::new(dx + 58, by, if show_full { 70 } else { 68 }, 28);
    let (step, fwd10, stop, mute, vol) = if show_full {
        let step = Rect::new(dx + 134, by, 42, 28);
        let fwd10 = Rect::new(dx + 182, by, 40, 28);
        let stop = Rect::new(dx + 228, by, 32, 28);
        let vol_w = (dock_w - 260 - 14 - 32 - 6 - 12).clamp(52, 104);
        let vol_x = dx + dock_w - 14 - vol_w;
        let mute_x = vol_x - 38;
        (
            step,
            fwd10,
            stop,
            Rect::new(mute_x, by + 2, 32, 24),
            Rect::new(vol_x, by + 4, vol_w, 20),
        )
    } else {
        let fwd10 = Rect::new(dx + 132, by, 40, 28);
        let stop = Rect::new(dx + 178, by, 32, 28);
        let mute_x = (dx + dock_w - 12 - 32).max(stop.x + stop.width + 6);
        (
            Rect::new(0, 0, 0, 0),
            fwd10,
            stop,
            Rect::new(mute_x, by + 2, 32, 24),
            Rect::new(0, 0, 0, 0),
        )
    };
    DockLayout {
        dock: Rect::new(dx, dy, dock_w, DOCK_H),
        seek: Rect::new(seek_x, dy + 4, seek_w, 20),
        back10,
        play,
        step,
        fwd10,
        stop,
        mute,
        vol,
    }
}

fn slider_frac(lx: i32, r: Rect) -> f32 {
    let usable = (r.width - SLIDER_PAD * 2).max(1) as f32;
    ((lx - (r.x + SLIDER_PAD)) as f32 / usable).clamp(0.0, 1.0)
}

fn draw_scale_slider(
    sc: &mut ScaledCanvas,
    x: i32,
    cy: i32,
    w: i32,
    frac: f32,
    thumb_r: f32,
    track_col: u32,
    accent: AccentPalette,
) {
    let frac = frac.clamp(0.0, 1.0);
    let track_h = 4;
    let ty = cy - track_h / 2;
    let r = thumb_r.clamp(6.5, 10.5);
    let usable = (w - SLIDER_PAD * 2).max(0);
    let kx = x + SLIDER_PAD + (usable as f32 * frac).round() as i32;
    if w > 0 {
        sc.fill_rounded_rect(x, ty, w, track_h, 2, track_col, 255);
    }
    let fill_w = (kx - x).clamp(0, w);
    if fill_w > 2 {
        sc.fill_rounded_rect(x, ty, fill_w, track_h, 2, accent.primary, 255);
    }
    sc.fill_circle(kx, cy + 1, r + 0.5, 0x000000, 86);
    sc.fill_circle(kx, cy, r, 0xFFFFFF, 255);
    sc.stroke_ring_arc(kx, cy, (r - 0.8).max(0.5), r, false, false, 0x000000, 56);
}

const SPEEDS: [u32; 5] = [50, 100, 125, 150, 200];

pub fn next_speed_x100(cur: u32) -> u32 {
    let idx = SPEEDS.iter().position(|&s| s == cur).unwrap_or(1);
    SPEEDS[(idx + 1) % SPEEDS.len()]
}

pub fn discover_sibling_videos(path: &Path) -> Vec<PathBuf> {
    let Some(dir) = path.parent() else {
        return vec![path.to_path_buf()];
    };
    let mut out: Vec<PathBuf> = fs::read_dir(if dir.as_os_str().is_empty() { Path::new(".") } else { dir })
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| dir.join(e.file_name()))
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| is_video_ext(&e.to_ascii_lowercase()))
                    .unwrap_or(false)
        })
        .collect();
    out.sort_by(|a, b| {
        a.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase()
            .cmp(&b.file_name().and_then(|s| s.to_str()).unwrap_or("").to_lowercase())
    });
    if !out.iter().any(|p| p == path) && path.is_file() {
        out.push(path.to_path_buf());
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverZone {
    None,
    OpenBtn,
    PrevBtn,
    NextBtn,
    SpeedBtn,
    LoopBtn,
    InfoBtn,
    InstallFfmpegBtn,
    Viewport,
    SeekSlider,
    Back10Btn,
    PlayBtn,
    StepBtn,
    Fwd10Btn,
    StopBtn,
    MuteBtn,
    VolSlider,
}

struct VideoApp {
    ffmpeg_ok: bool,
    installing_ffmpeg: bool,
    siblings: Vec<PathBuf>,
    sib_idx: usize,
    current_path: Option<PathBuf>,
    meta: Option<VideoMeta>,
    player: VideoPlayer,
    probe: LatestWorker<PathBuf, Result<VideoMeta, String>>,
    volume: u8,
    muted: bool,
    looping: bool,
    speed_x100: u32,
    show_info: bool,
    dragging_seek: bool,
    dragging_vol: bool,
    status_msg: Option<String>,
    hover: HoverZone,
    pressed: HoverZone,
    ctx_menu: Option<ContextMenu>,
    dialog: Option<FileDialog>,
    springs: SpringPool,
}

impl VideoApp {
    fn set_status(&mut self, msg: impl Into<String>) {
        self.status_msg = Some(msg.into());
        self.springs.snap(SP_STATUS_FADE, 0.0);
        self.springs.set_target(SP_STATUS_FADE, 1.0, SETTLE);
    }

    fn open_video(&mut self, path: PathBuf, win: &AppWindow) {
        self.player.stop();
        self.meta = None;
        self.dragging_seek = false;
        self.set_status("Opening video…");
        win.set_title("RustX Video");
        self.siblings = discover_sibling_videos(&path);
        self.sib_idx = self.siblings.iter().position(|p| p == &path).unwrap_or(0);
        self.current_path = Some(path.clone());
        self.probe.submit(path);
    }

    fn play_pause(&mut self, size: (i32, i32), scale: f32, pipe: &SelfPipe) {
        self.springs.snap(SP_PLAY_FEEDBACK, 1.0);
        self.springs.set_target(SP_PLAY_FEEDBACK, 0.0, SNAPPY);
        self.springs.snap(SP_STATUS_FADE, 0.0);
        self.springs.set_target(SP_STATUS_FADE, 1.0, SETTLE);
        if self.player.state() != VideoState::Stopped {
            self.player.toggle_pause();
            return;
        }
        let (Some(path), Some(meta)) = (&self.current_path, &self.meta) else { return };
        let box_w = scale_u32(size.0.max(64) as u32, scale);
        let box_h = scale_u32((size.1 - TOPBAR_H - STATUS_H).max(64) as u32, scale);
        self.status_msg = None;
        let p = pipe.clone();
        self.player.set_looping(self.looping);
        self.player.set_speed_x100(self.speed_x100);
        self.player.play(path.clone(), meta.clone(), box_w, box_h, move || p.wake());
    }

    fn toggle_info(&mut self) {
        self.show_info = !self.show_info;
        self.springs.set_target(
            SP_INFO_POP,
            if self.show_info { 1.0 } else { 0.0 },
            SNAPPY,
        );
    }

    fn toolbar_buttons(win_w: i32, speed_label: &str) -> [ToolbarButton<HoverZone, &str>; 6] {
        let (open_w, nav_w) = if win_w < 300 { (54, 28) } else { (68, 36) };
        let prev_x = 10 + open_w + 6;
        let next_x = prev_x + nav_w;
        [
            ToolbarButton::new(HoverZone::OpenBtn, Rect::new(10, 10, open_w, 26), if win_w < 300 { "" } else { "Open" }),
            ToolbarButton::new(HoverZone::PrevBtn, Rect::new(prev_x, 10, nav_w, 26), "Prev"),
            ToolbarButton::new(HoverZone::NextBtn, Rect::new(next_x, 10, nav_w, 26), "Next"),
            ToolbarButton::new(HoverZone::SpeedBtn, Rect::new(win_w - 138, 10, 50, 26), speed_label),
            ToolbarButton::new(HoverZone::LoopBtn, Rect::new(win_w - 82, 10, 34, 26), "Loop"),
            ToolbarButton::new(HoverZone::InfoBtn, Rect::new(win_w - 44, 10, 34, 26), "Info"),
        ]
    }

    fn hit_test(&self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> HoverZone {
        if ly < TOPBAR_H {
            return toolbar_hit(&Self::toolbar_buttons(win_w, ""), lx, ly).unwrap_or(HoverZone::None);
        }

        let dl = dock_layout(win_w, win_h);
        if dl.dock.contains(lx, ly) {
            if ly >= dl.seek.y - 2 && ly <= dl.seek.y + dl.seek.height + 2
                && lx >= dl.seek.x && lx <= dl.seek.x + dl.seek.width
            {
                return HoverZone::SeekSlider;
            }
            if dl.back10.contains(lx, ly) {
                return HoverZone::Back10Btn;
            }
            if dl.play.contains(lx, ly) {
                return HoverZone::PlayBtn;
            }
            if dl.step.width > 0 && dl.step.contains(lx, ly) {
                return HoverZone::StepBtn;
            }
            if dl.fwd10.contains(lx, ly) {
                return HoverZone::Fwd10Btn;
            }
            if dl.stop.contains(lx, ly) {
                return HoverZone::StopBtn;
            }
            if dl.mute.width > 0 && dl.mute.contains(lx, ly) {
                return HoverZone::MuteBtn;
            }
            if dl.vol.width > 0
                && ly >= dl.vol.y - 2 && ly <= dl.vol.y + dl.vol.height + 2
                && lx >= dl.vol.x && lx <= dl.vol.x + dl.vol.width
            {
                return HoverZone::VolSlider;
            }
            return HoverZone::None;
        }

        if !self.ffmpeg_ok {
            let view_h = (win_h - TOPBAR_H - STATUS_H).max(40);
            let cy = TOPBAR_H + view_h / 2 - 68;
            let bx = win_w / 2 - 74;
            let by = cy + 86;
            if lx >= bx && lx <= bx + 148 && ly >= by && ly <= by + 32 {
                return HoverZone::InstallFfmpegBtn;
            }
        }

        if ly >= TOPBAR_H && ly < win_h - STATUS_H {
            return HoverZone::Viewport;
        }
        HoverZone::None
    }
}

fn draw_app(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    app: &VideoApp,
    win_w: i32,
    win_h: i32,
    scale: f32,
    accent: AccentPalette,
) {
    let has_video_canvas = app.meta.is_some() || app.player.shared_frame().is_some();
    canvas.clear(if has_video_canvas {
        adwaita::dark::VIEW_BG_COLOR
    } else {
        accent.bg_deep
    });

    // Theater video frame blit (physical pixels)
    let view_y = TOPBAR_H;
    let view_h = (win_h - TOPBAR_H - STATUS_H).max(40);
    if let Some(frame) = app.player.shared_frame() {
        let (fw, fh) = (frame.width, frame.height);
        let phys_vx = 0i32;
        let phys_vy = scale_i32(view_y, scale);
        let phys_vw = canvas.width;
        let phys_vh = scale_u32(view_h as u32, scale);
        let (ox, oy, _, _) = fit_letterbox(fw, fh, phys_vw, phys_vh);
        canvas.blit_bgra_rect(phys_vx + ox, phys_vy + oy, fw, fh, &frame.bgra);
    }

    let mut sc = ScaledCanvas::new(canvas, scale);
    let osd = osd_palette(accent);

    // Top bar (flat AdwHeaderBar)
    draw_toolbar_background(&mut sc, win_w, TOPBAR_H, accent);
    if let Some(ref m) = app.meta {
        let mid_max = (win_w - 148) - 166;
        if mid_max >= 60 {
            let mid_txt = format!("{}  ·  {}×{}  ·  {:.0} FPS  ·  {}", m.title, m.width, m.height, m.fps, m.vcodec);
            let mt = sc.truncate_text(fonts, &mid_txt, 11.5, mid_max);
            sc.draw_text(fonts, &mt, 166, 27, 11.5, accent.text_primary);
        }
    }

    let press_dy = (app.springs.get(SP_DOCK_PRESS).clamp(0.0, 1.0) * 1.5).round() as i32;
    let press_r = |r: Rect, z: HoverZone| if app.pressed == z { Rect::new(r.x, r.y + press_dy, r.width, r.height) } else { r };
    let sp_lbl = format!("{:.2}x", app.speed_x100 as f32 / 100.0).replace(".00x", ".0x");
    for button in VideoApp::toolbar_buttons(win_w, &sp_lbl) {
        let hov = app.hover == button.action;
        let bounds = press_r(button.bounds, button.action);
        let selected = match button.action {
            HoverZone::SpeedBtn => app.speed_x100 != 100,
            HoverZone::LoopBtn => app.looping,
            HoverZone::InfoBtn => app.show_info,
            _ => false,
        };
        let symbol = match button.action {
            HoverZone::OpenBtn => Some(Symbol::Folder),
            HoverZone::PrevBtn => Some(Symbol::PrevTrack),
            HoverZone::NextBtn => Some(Symbol::NextTrack),
            HoverZone::LoopBtn => Some(Symbol::Repeat),
            HoverZone::InfoBtn => Some(Symbol::Info),
            _ => None,
        };
        match button.action {
            HoverZone::PrevBtn => {
                draw_linked_btn(&mut sc, fonts, bounds, (adwaita::RADIUS_SM, 0), "", hov, selected, accent);
                let fg = if selected { accent.on_primary } else if hov { accent.text_primary } else { accent.text_secondary };
                draw_symbol_state(&mut sc, Symbol::PrevTrack, selected, bounds.x + bounds.width / 2, bounds.y + bounds.height / 2, 16, fg);
            }
            HoverZone::NextBtn => {
                draw_linked_btn(&mut sc, fonts, bounds, (0, adwaita::RADIUS_SM), "", hov, selected, accent);
                let fg = if selected { accent.on_primary } else if hov { accent.text_primary } else { accent.text_secondary };
                draw_symbol_state(&mut sc, Symbol::NextTrack, selected, bounds.x + bounds.width / 2, bounds.y + bounds.height / 2, 16, fg);
            }
            HoverZone::SpeedBtn => {
                draw_flat_btn(&mut sc, fonts, bounds.x, bounds.y, bounds.width, bounds.height, button.label, hov, selected, accent);
            }
            _ => {
                if let Some(sym) = symbol {
                    let lbl = if button.action == HoverZone::LoopBtn || button.action == HoverZone::InfoBtn {
                        ""
                    } else {
                        button.label
                    };
                    draw_icon_btn(&mut sc, fonts, bounds, lbl, sym, hov, selected, accent);
                } else {
                    draw_flat_btn(&mut sc, fonts, bounds.x, bounds.y, bounds.width, bounds.height, button.label, hov, selected, accent);
                }
            }
        }
    }

    // Missing FFmpeg or Empty Welcome Card (Adwaita 12px bordered surface)
    if !app.ffmpeg_ok {
        let cw = 390.min((win_w - 24).max(240));
        let cx = win_w / 2 - cw / 2;
        let cy = view_y + view_h / 2 - 68;
        draw_card(&mut sc, Rect::new(cx, cy, cw, 136), accent);
        draw_icon_badge(
            &mut sc,
            Rect::new(cx + 20, cy + 16, 32, 32),
            Symbol::Alert,
            true,
            accent.tertiary_bg,
            accent.tertiary_fg,
            18,
        );
        let title = sc.truncate_text_bold(fonts, "FFmpeg Runtime Needed for Video", 15.0, (cw - 78).max(80));
        sc.draw_text_bold(fonts, &title, cx + 62, cy + 37, 15.0, accent.text_primary);
        let sub = sc.truncate_text(
            fonts,
            "Click below to install FFmpeg for MP4, MKV, WebM, AVI & MOV playback",
            11.0,
            (cw - 44).max(80),
        );
        sc.draw_text(fonts, &sub, cx + 22, cy + 66, 11.0, accent.text_secondary);
        let lbl = if app.installing_ffmpeg { "Installing..." } else { "Install FFmpeg" };
        draw_primary_btn(&mut sc, fonts, win_w / 2 - 74, cy + 86, 148, 32, lbl, app.hover == HoverZone::InstallFfmpegBtn, accent);
    } else if app.meta.is_none() {
        let cw = 350.min((win_w - 24).max(220));
        let cx = win_w / 2 - cw / 2;
        let cy = view_y + view_h / 2 - 54;
        draw_card(&mut sc, Rect::new(cx, cy, cw, 108), accent);
        draw_icon_badge(&mut sc, Rect::new(cx + 26, cy + 14, 44, 44), Symbol::Play, true, accent.soft_bg, accent.soft_fg, 22);
        let title = sc.truncate_text_bold(fonts, "RustX Video Player", 16.0, (cw - 98).max(80));
        sc.draw_text_bold(fonts, &title, cx + 84, cy + 40, 16.0, accent.text_primary);
        let sub = sc.truncate_text(
            fonts,
            "Click Open to play MP4, MKV, WebM, AVI, MOV & more",
            11.5,
            (cw - 44).max(80),
        );
        sc.draw_text(fonts, &sub, cx + 24, cy + 74, 11.5, accent.text_secondary);
    }

    let info_t = app.springs.get(SP_INFO_POP).clamp(0.0, 1.0);
    if info_t > 0.01 {
        if let Some(ref m) = app.meta {
            let (iw, ih) = (256, 142);
            let ix = win_w - iw - 14;
            let iy = view_y + 12 - ((1.0 - info_t) * 8.0).round() as i32;
            sc.fill_rounded_rect(ix + 1, iy + 3, iw, ih, adwaita::RADIUS_MD, 0x000000, (70.0 * info_t).round() as u8);
            sc.fill_rounded_rect(ix, iy, iw, ih, adwaita::RADIUS_MD, adwaita::dark::POPOVER_BG_COLOR, (232.0 * info_t).round() as u8);
            sc.stroke_rounded_rect(ix, iy, iw, ih, adwaita::RADIUS_MD, 0xFFFFFF, (34.0 * info_t).round() as u8);
            let raw_pill = format!("{} / {}", m.vcodec, if m.has_audio { &m.acodec } else { "muted" });
            let pill_txt = sc.truncate_text_bold(fonts, &raw_pill, 11.0, iw - 48);
            let pill_w = (sc.measure_text_bold(fonts, &pill_txt, 11.0) + 20).clamp(64, iw - 28);
            draw_pill(&mut sc, fonts, ix + 14, iy + 12, pill_w, 22, &pill_txt, true, false, osd);
            let rows = [
                ("Resolution", format!("{} × {}", m.width, m.height)),
                ("Frame Rate", format!("{:.2} FPS", m.fps)),
                ("Bitrate", format!("{} kbps", m.bitrate_kbps)),
            ];
            for (r, (k, v)) in rows.iter().enumerate() {
                let ry = iy + 58 + (r as i32) * 26;
                sc.draw_text(fonts, k, ix + 14, ry, 11.0, osd.text_secondary);
                let vw = sc.measure_text_bold(fonts, v, 11.0);
                sc.draw_text_bold(fonts, v, ix + iw - 14 - vw, ry, 11.0, osd.text_primary);
            }
        }
    }

    // Floating Showtime/Totem Dark Translucent OSD Control Dock
    let dl = dock_layout(win_w, win_h);
    let st = app.player.state();
    let trough_col = state_layer(adwaita::dark::WINDOW_BG_COLOR, 0xFFFFFF, 26);
    sc.fill_rounded_rect(dl.dock.x, dl.dock.y + 3, dl.dock.width, dl.dock.height, adwaita::RADIUS_LG, 0x000000, 82);
    sc.fill_rounded_rect(dl.dock.x, dl.dock.y, dl.dock.width, dl.dock.height, adwaita::RADIUS_LG, adwaita::dark::POPOVER_BG_COLOR, 212);
    sc.stroke_rounded_rect(dl.dock.x, dl.dock.y, dl.dock.width, dl.dock.height, adwaita::RADIUS_LG, 0xFFFFFF, 34);

    let pos_s = app.player.position_secs();
    let dur_s = app.player.duration_secs();
    sc.draw_text(fonts, &fmt_duration(pos_s), dl.dock.x + 14, dl.dock.y + 18, 11.0, osd.text_secondary);
    let seek_frac = if dur_s > 0.1 { (pos_s / dur_s) as f32 } else { 0.0 };
    draw_scale_slider(
        &mut sc,
        dl.seek.x,
        dl.seek.y + dl.seek.height / 2,
        dl.seek.width,
        seek_frac,
        app.springs.get_or(SP_SEEK_THUMB, THUMB_REST),
        trough_col,
        osd,
    );
    sc.draw_text(fonts, &fmt_duration(dur_s), dl.seek.x + dl.seek.width + 10, dl.dock.y + 18, 11.0, osd.text_muted);

    let play_lbl = match st {
        VideoState::Playing => "Pause",
        VideoState::Paused | VideoState::Stopped => "Play",
    };
    let r_b10 = press_r(dl.back10, HoverZone::Back10Btn);
    let play_pad = (app.springs.get(SP_PLAY_FEEDBACK).clamp(0.0, 1.0) * 2.0).round() as i32;
    let base_play = press_r(dl.play, HoverZone::PlayBtn);
    let r_play = Rect::new(base_play.x - play_pad, base_play.y, base_play.width + play_pad * 2, base_play.height);
    let r_step = press_r(dl.step, HoverZone::StepBtn);
    let r_f10 = press_r(dl.fwd10, HoverZone::Fwd10Btn);
    let r_stop = press_r(dl.stop, HoverZone::StopBtn);

    draw_btn(&mut sc, fonts, r_b10.x, r_b10.y, r_b10.width, r_b10.height, "-10s", app.hover == HoverZone::Back10Btn, false, osd);
    let play_bg = if app.hover == HoverZone::PlayBtn { osd.hover } else { osd.primary };
    sc.fill_rounded_rect(r_play.x, r_play.y, r_play.width, r_play.height, 14, play_bg, 255);
    sc.draw_top_specular(r_play.x, r_play.y, r_play.width, 14, 0xFFFFFF, 28);
    draw_icon_label(&mut sc, fonts, r_play, play_lbl, if st == VideoState::Playing { Symbol::Pause } else { Symbol::Play }, st == VideoState::Playing, osd.on_primary);
    if r_step.width > 0 {
        draw_btn(&mut sc, fonts, r_step.x, r_step.y, r_step.width, r_step.height, "Step", app.hover == HoverZone::StepBtn, false, osd);
    }
    draw_btn(&mut sc, fonts, r_f10.x, r_f10.y, r_f10.width, r_f10.height, "+10s", app.hover == HoverZone::Fwd10Btn, false, osd);
    draw_icon_btn(&mut sc, fonts, r_stop, "", Symbol::Stop, app.hover == HoverZone::StopBtn, false, osd);

    if dl.mute.width > 0 {
        draw_icon_btn(&mut sc, fonts, dl.mute, "", if app.muted { Symbol::VolumeMute } else { Symbol::Volume }, app.hover == HoverZone::MuteBtn, app.muted, osd);
    }
    if dl.vol.width > 0 {
        draw_scale_slider(
            &mut sc,
            dl.vol.x,
            dl.vol.y + dl.vol.height / 2,
            dl.vol.width,
            app.volume as f32 / 100.0,
            app.springs.get_or(SP_VOL_THUMB, THUMB_REST),
            trough_col,
            osd,
        );
    }

    let err = app.player.error();
    let left = app
        .status_msg
        .as_deref()
        .or(err.as_deref())
        .unwrap_or(match st {
            VideoState::Playing => "Playing",
            VideoState::Paused => "Paused",
            VideoState::Stopped => "Ready",
        });
    let right = format!("Vol {}%  ·  Speed {}", app.volume, sp_lbl);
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

    if let Some(ref menu) = app.ctx_menu {
        menu.draw(&mut sc, fonts, accent);
    }
    if let Some(ref dlg) = app.dialog {
        dlg.draw(&mut sc, fonts, win_w, win_h, accent);
    }
}

fn main() {
    let initial = std::env::args().nth(1).map(PathBuf::from).filter(|p| p.is_file());

    let mut win = match AppWindow::new("RustX Video", "rustx-video", 940, 620) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };
    let mut canvas = win.init_canvas();
    let mut fonts = FontCache::new();
    let pipe = SelfPipe::new().expect("SelfPipe init failed");
    let (ff_tx, ff_rx) = mpsc::channel::<Result<(), String>>();

    let mut app = VideoApp {
        ffmpeg_ok: has_ffmpeg(),
        installing_ffmpeg: false,
        siblings: Vec::new(),
        sib_idx: 0,
        current_path: None,
        meta: None,
        player: VideoPlayer::new(85, false),
        probe: LatestWorker::new(pipe.clone(), |path: PathBuf| probe_video(&path)),
        volume: 85,
        muted: false,
        looping: false,
        speed_x100: 100,
        show_info: false,
        dragging_seek: false,
        dragging_vol: false,
        status_msg: None,
        hover: HoverZone::None,
        pressed: HoverZone::None,
        ctx_menu: None,
        dialog: None,
        springs: SpringPool::with_reduced_motion(load_reduced_motion()),
    };
    app.springs.snap(SP_SEEK_THUMB, THUMB_REST);
    app.springs.snap(SP_VOL_THUMB, THUMB_REST);
    app.springs.snap(SP_STATUS_FADE, 1.0);

    if let Some(p) = initial {
        app.open_video(p, &win);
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
                WindowEvent::Resized => {
                    if let Some(ref m) = app.meta {
                        let (lw, lh) = win.logical_size(&canvas);
                        let bw = scale_u32(lw.max(64) as u32, win.win_scale);
                        let bh = scale_u32((lh - TOPBAR_H - STATUS_H).max(64) as u32, win.win_scale);
                        app.player.update_target_fit(m.width, m.height, bw, bh);
                    }
                    continue;
                }
                WindowEvent::SettingsChanged => {
                    app.springs.set_reduced_motion(load_reduced_motion());
                    frame.invalidate();
                    continue;
                }
                WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                    should_exit = true;
                    break;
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
                        frame.invalidate();
                    }
                }
                Event::MotionNotify(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);
                    if let Some(ref mut dlg) = app.dialog {
                        if dlg.handle_motion(lx, ly, lw, lh) {
                            frame.invalidate();
                        }
                        continue;
                    }
                    if let Some(ref mut menu) = app.ctx_menu {
                        if menu.set_hover(lx, ly) {
                            frame.invalidate();
                        }
                        continue;
                    }
                    let dl = dock_layout(lw, lh);
                    if app.dragging_seek {
                        let frac = slider_frac(lx, dl.seek) as f64;
                        let ms = (frac * app.player.duration_secs() * 1000.0).round() as u64;
                        app.player.seek_ms(ms);
                        frame.invalidate();
                        continue;
                    }
                    if app.dragging_vol {
                        let frac = slider_frac(lx, dl.vol);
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
                        win.set_cursor(match nh {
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

                    if let Some(ref mut dlg) = app.dialog {
                        if e.detail == 4 || e.detail == 5 {
                            if dlg.handle_wheel(if e.detail == 4 { -1 } else { 1 }, lh) {
                                frame.invalidate();
                            }
                        } else if e.detail == 1 {
                            match dlg.handle_click(lx, ly, lw, lh) {
                                FileDialogOutcome::None => frame.invalidate(),
                                FileDialogOutcome::Cancelled => {
                                    app.dialog = None;
                                    frame.invalidate();
                                }
                                FileDialogOutcome::Confirmed(path) => {
                                    app.dialog = None;
                                    app.open_video(path, &win);
                                    frame.invalidate();
                                }
                            }
                        }
                        continue;
                    }

                    if e.detail == 4 || e.detail == 5 {
                        let delta: i32 = if e.detail == 4 { 5 } else { -5 };
                        app.volume = (app.volume as i32 + delta).clamp(0, 100) as u8;
                        app.player.set_volume(app.volume);
                        frame.invalidate();
                        continue;
                    }

                    if let Some(menu) = app.ctx_menu.take() {
                        if let Some(act) = menu.hit(lx, ly) {
                            match act {
                                1 => app.play_pause((lw, lh), win.win_scale, &pipe),
                                2 => {
                                    app.speed_x100 = next_speed_x100(app.speed_x100);
                                    app.player.set_speed_x100(app.speed_x100);
                                }
                                3 => {
                                    app.looping = !app.looping;
                                    app.player.set_looping(app.looping);
                                }
                                4 => app.toggle_info(),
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

                    if e.detail == 3 && ly >= TOPBAR_H && ly < lh - STATUS_H - DOCK_H - DOCK_MARGIN_BOTTOM {
                        app.ctx_menu = Some(ContextMenu::open(
                            vec![
                                ("Play / Pause".into(), 1, app.meta.is_some()),
                                ("Cycle Speed".into(), 2, true),
                                ("Toggle Loop".into(), 3, true),
                                ("Toggle Media Info".into(), 4, true),
                            ],
                            lx,
                            ly,
                            lw,
                            lh,
                        ));
                        frame.invalidate();
                        continue;
                    }

                    if e.detail == 1 {
                        let hit = app.hit_test(lx, ly, lw, lh);
                        if matches!(
                            hit,
                            HoverZone::OpenBtn
                                | HoverZone::PrevBtn
                                | HoverZone::NextBtn
                                | HoverZone::SpeedBtn
                                | HoverZone::LoopBtn
                                | HoverZone::InfoBtn
                        ) {
                            app.pressed = hit;
                            app.springs.snap(SP_DOCK_PRESS, 1.0);
                            app.springs.set_target(SP_DOCK_PRESS, 0.0, PRESS);
                        }
                        match hit {
                            HoverZone::OpenBtn => {
                                let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/tmp"));
                                app.dialog = Some(FileDialog::open(
                                    FileDialogMode::OpenFile,
                                    "Open Video File",
                                    &home,
                                    "",
                                    &["mp4", "mkv", "webm", "avi", "mov", "m4v", "ts", "ogv", "flv"],
                                ));
                            }
                            HoverZone::PrevBtn if !app.siblings.is_empty() => {
                                let prev = if app.sib_idx == 0 { app.siblings.len() - 1 } else { app.sib_idx - 1 };
                                app.open_video(app.siblings[prev].clone(), &win);
                            }
                            HoverZone::NextBtn if !app.siblings.is_empty() => {
                                let next = (app.sib_idx + 1) % app.siblings.len();
                                app.open_video(app.siblings[next].clone(), &win);
                            }
                            HoverZone::SpeedBtn => {
                                app.speed_x100 = next_speed_x100(app.speed_x100);
                                app.player.set_speed_x100(app.speed_x100);
                            }
                            HoverZone::LoopBtn => {
                                app.looping = !app.looping;
                                app.player.set_looping(app.looping);
                            }
                            HoverZone::InfoBtn => app.toggle_info(),
                            HoverZone::InstallFfmpegBtn if !app.installing_ffmpeg => {
                                app.installing_ffmpeg = true;
                                app.set_status("Installing FFmpeg...");
                                let tx2 = ff_tx.clone();
                                let p2 = pipe.clone();
                                std::thread::spawn(move || {
                                    let res = spawn_pkg_install(&["ffmpeg"], &["ffmpeg"], &["ffmpeg"], &["ffmpeg"])
                                        .join()
                                        .unwrap_or_else(|_| Err("Installer error".into()));
                                    let _ = tx2.send(res);
                                    p2.wake();
                                });
                            }
                            HoverZone::Viewport => app.play_pause((lw, lh), win.win_scale, &pipe),
                            HoverZone::PlayBtn => {
                                app.pressed = HoverZone::PlayBtn;
                                app.springs.snap(SP_DOCK_PRESS, 1.0);
                                app.springs.set_target(SP_DOCK_PRESS, 0.0, PRESS);
                                app.play_pause((lw, lh), win.win_scale, &pipe);
                            }
                            HoverZone::StepBtn => {
                                app.pressed = HoverZone::StepBtn;
                                app.springs.snap(SP_DOCK_PRESS, 1.0);
                                app.springs.set_target(SP_DOCK_PRESS, 0.0, PRESS);
                                app.player.step_frame();
                            }
                            HoverZone::Back10Btn => {
                                app.pressed = HoverZone::Back10Btn;
                                app.springs.snap(SP_DOCK_PRESS, 1.0);
                                app.springs.set_target(SP_DOCK_PRESS, 0.0, PRESS);
                                let cur = app.player.position_secs();
                                app.player.seek_ms(((cur - 10.0).max(0.0) * 1000.0).round() as u64);
                            }
                            HoverZone::Fwd10Btn => {
                                app.pressed = HoverZone::Fwd10Btn;
                                app.springs.snap(SP_DOCK_PRESS, 1.0);
                                app.springs.set_target(SP_DOCK_PRESS, 0.0, PRESS);
                                let cur = app.player.position_secs();
                                let dur = app.player.duration_secs();
                                app.player.seek_ms(((cur + 10.0).min(dur) * 1000.0).round() as u64);
                            }
                            HoverZone::StopBtn => {
                                app.pressed = HoverZone::StopBtn;
                                app.springs.snap(SP_DOCK_PRESS, 1.0);
                                app.springs.set_target(SP_DOCK_PRESS, 0.0, PRESS);
                                app.probe.cancel();
                                app.player.stop();
                                app.status_msg = None;
                                app.springs.snap(SP_STATUS_FADE, 0.0);
                                app.springs.set_target(SP_STATUS_FADE, 1.0, SETTLE);
                            }
                            HoverZone::MuteBtn => {
                                app.muted = !app.muted;
                                app.player.set_muted(app.muted);
                            }
                            HoverZone::SeekSlider => {
                                let dl = dock_layout(lw, lh);
                                app.dragging_seek = true;
                                app.springs.set_target(SP_SEEK_THUMB, THUMB_DRAG, BOUNCY);
                                let frac = slider_frac(lx, dl.seek) as f64;
                                let ms = (frac * app.player.duration_secs() * 1000.0).round() as u64;
                                app.player.seek_ms(ms);
                            }
                            HoverZone::VolSlider => {
                                let dl = dock_layout(lw, lh);
                                app.dragging_vol = true;
                                app.springs.set_target(SP_VOL_THUMB, THUMB_DRAG, BOUNCY);
                                let frac = slider_frac(lx, dl.vol);
                                app.volume = (frac * 100.0).round() as u8;
                                app.player.set_volume(app.volume);
                            }
                            _ => {}
                        }
                        frame.invalidate();
                    }
                }
                Event::KeyPress(e) => {
                    let shift = e.state.contains(KeyButMask::SHIFT);
                    let (sym, ch) = win.keymap.keycode_to_key(e.detail, shift);
                    if let Some(ref mut dlg) = app.dialog {
                        match dlg.handle_key(sym, ch) {
                            FileDialogOutcome::None => {}
                            FileDialogOutcome::Cancelled => app.dialog = None,
                            FileDialogOutcome::Confirmed(path) => {
                                app.dialog = None;
                                app.open_video(path, &win);
                            }
                        }
                        frame.invalidate();
                        continue;
                    }
                    match sym {
                        KEY_SPACE => {
                            app.play_pause(win.logical_size(&canvas), win.win_scale, &pipe);
                            frame.invalidate();
                        }
                        KEY_LEFT => {
                            let cur = app.player.position_secs();
                            app.player.seek_ms(((cur - 5.0).max(0.0) * 1000.0).round() as u64);
                            frame.invalidate();
                        }
                        KEY_RIGHT => {
                            let cur = app.player.position_secs();
                            let dur = app.player.duration_secs();
                            app.player.seek_ms(((cur + 5.0).min(dur) * 1000.0).round() as u64);
                            frame.invalidate();
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        if x11_broken || should_exit { break; }
        if let Some(result) = app.probe.take() {
            match result {
                Ok(meta) => {
                    win.set_title(&format!("{} — RustX Video", meta.title));
                    app.meta = Some(meta);
                    app.play_pause(win.logical_size(&canvas), win.win_scale, &pipe);
                }
                Err(err) => app.set_status(err),
            }
            frame.invalidate();
        }

        while let Ok(res) = ff_rx.try_recv() {
            app.installing_ffmpeg = false;
            app.ffmpeg_ok = has_ffmpeg();
            match res {
                Ok(()) => app.set_status("FFmpeg installed — open any video file"),
                Err(err) => app.set_status(err),
            }
            frame.invalidate();
        }

        if app.player.take_ended() {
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

        let idle_ms = if app.player.state() == VideoState::Playing { 80 } else { -1 };
        let timeout_ms = next_poll_timeout_ms(app.springs.any_active(), idle_ms);
        let Some(pipe_in) = win.wait_for_work(Some(&pipe), timeout_ms) else {
            break;
        };
        if pipe_in {
            frame.invalidate();
        }
        if app.player.state() == VideoState::Playing {
            frame.invalidate();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_cycles_and_siblings_sort() {
        assert_eq!(next_speed_x100(100), 125);
        assert_eq!(next_speed_x100(200), 50);

        let dir = PathBuf::from(format!("/tmp/rustx-vid-sib-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("02.mkv"), b"x").unwrap();
        fs::write(dir.join("01.mp4"), b"x").unwrap();
        fs::write(dir.join("cover.jpg"), b"x").unwrap();

        let v = discover_sibling_videos(&dir.join("02.mkv"));
        assert_eq!(v.len(), 2);
        assert!(v[0].ends_with("01.mp4"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dock_and_toolbar_never_overlap_across_widths() {
        for win_w in [280, 320, 352, 380, 420, 480, 640, 940] {
            let btns = VideoApp::toolbar_buttons(win_w, "1.0x");
            assert!(btns[2].bounds.x + btns[2].bounds.width <= btns[3].bounds.x, "topbar overlap at {win_w}");
            let dl = dock_layout(win_w, 600);
            let mut items = vec![dl.back10, dl.play, dl.fwd10, dl.stop];
            if dl.step.width > 0 { items.push(dl.step); }
            if dl.mute.width > 0 { items.push(dl.mute); }
            if dl.vol.width > 0 { items.push(dl.vol); }
            items.sort_by_key(|r| r.x);
            for pair in items.windows(2) {
                assert!(
                    pair[0].x + pair[0].width <= pair[1].x,
                    "dock overlap at win_w={win_w}: {:?} vs {:?}",
                    pair[0],
                    pair[1]
                );
            }
            let last = items.last().unwrap();
            assert!(last.x + last.width <= dl.dock.x + dl.dock.width, "dock overflow at {win_w}");
        }
    }
}

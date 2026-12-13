use rustx_common::app::{
    draw_btn, draw_pill, draw_primary_btn, draw_slider, draw_status_bar, draw_wavy_slider,
    fmt_duration, wait_x11_or_pipe, AppCursor, AppWindow, ContextMenu, FileDialog, FileDialogMode,
    FileDialogOutcome, SelfPipe, KEY_LEFT, KEY_RIGHT, KEY_SPACE,
};
use rustx_common::gfx::{scale_i32, scale_u32, union_expose_rect, Canvas, FontCache, ScaledCanvas};
use rustx_common::theme::AccentPalette;
use rustx_media::classify::{is_video_ext, spawn_pkg_install};
use rustx_media::video_decode::{
    fit_letterbox, has_ffmpeg, probe_video, VideoMeta, VideoPlayer, VideoState,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

const TOPBAR_H: i32 = 40;
const DOCK_H: i32 = 68;
const STATUS_H: i32 = 24;

const SPEEDS: [u32; 5] = [50, 100, 125, 150, 200];

pub fn next_speed_x100(cur: u32) -> u32 {
    let idx = SPEEDS.iter().position(|&s| s == cur).unwrap_or(1);
    SPEEDS[(idx + 1) % SPEEDS.len()]
}

pub fn discover_sibling_videos(path: &Path) -> Vec<PathBuf> {
    let Some(dir) = path.parent() else {
        return vec![path.to_path_buf()];
    };
    let mut out: Vec<PathBuf> = fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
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
    if out.is_empty() && path.is_file() {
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
    volume: u8,
    muted: bool,
    looping: bool,
    speed_x100: u32,
    show_info: bool,
    dragging_seek: bool,
    dragging_vol: bool,
    status_msg: Option<String>,
    hover: HoverZone,
    ctx_menu: Option<ContextMenu>,
    dialog: Option<FileDialog>,
}

impl VideoApp {
    fn open_video(
        &mut self,
        path: PathBuf,
        win_w: i32,
        win_h: i32,
        scale: f32,
        pipe: &SelfPipe,
        win: &AppWindow,
    ) {
        self.siblings = discover_sibling_videos(&path);
        self.sib_idx = self.siblings.iter().position(|p| p == &path).unwrap_or(0);
        self.current_path = Some(path.clone());
        match probe_video(&path) {
            Ok(meta) => {
                win.set_title(&format!("{} — RustX Video", meta.title));
                let box_w = scale_u32(win_w.max(64) as u32, scale);
                let box_h = scale_u32((win_h - TOPBAR_H - DOCK_H - STATUS_H).max(64) as u32, scale);
                self.meta = Some(meta.clone());
                self.status_msg = None;
                let p = pipe.clone();
                self.player.set_looping(self.looping);
                self.player.set_speed_x100(self.speed_x100);
                self.player.play(path, meta, box_w, box_h, move || p.wake());
            }
            Err(err) => {
                self.player.stop();
                self.meta = None;
                self.status_msg = Some(err);
            }
        }
    }

    fn hit_test(&self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> HoverZone {
        if ly < TOPBAR_H {
            if lx >= 10 && lx <= 66 && ly >= 7 && ly <= 33 {
                return HoverZone::OpenBtn;
            }
            if lx >= 72 && lx <= 118 && ly >= 7 && ly <= 33 {
                return HoverZone::PrevBtn;
            }
            if lx >= 124 && lx <= 170 && ly >= 7 && ly <= 33 {
                return HoverZone::NextBtn;
            }
            if lx >= win_w - 196 && lx <= win_w - 140 && ly >= 7 && ly <= 33 {
                return HoverZone::SpeedBtn;
            }
            if lx >= win_w - 134 && lx <= win_w - 82 && ly >= 7 && ly <= 33 {
                return HoverZone::LoopBtn;
            }
            if lx >= win_w - 76 && lx <= win_w - 12 && ly >= 7 && ly <= 33 {
                return HoverZone::InfoBtn;
            }
            return HoverZone::None;
        }

        let dock_y = win_h - STATUS_H - DOCK_H;
        if ly >= dock_y && ly < win_h - STATUS_H {
            if ly >= dock_y + 4 && ly <= dock_y + 26 && lx >= 64 && lx <= win_w - 64 {
                return HoverZone::SeekSlider;
            }
            let by = dock_y + 32;
            if ly >= by && ly <= by + 28 {
                if lx >= 14 && lx <= 60 {
                    return HoverZone::Back10Btn;
                }
                if lx >= 66 && lx <= 138 {
                    return HoverZone::PlayBtn;
                }
                if lx >= 144 && lx <= 192 {
                    return HoverZone::StepBtn;
                }
                if lx >= 198 && lx <= 244 {
                    return HoverZone::Fwd10Btn;
                }
                if lx >= 250 && lx <= 298 {
                    return HoverZone::StopBtn;
                }
                let vol_w = 110;
                let vol_x = win_w - 16 - vol_w;
                let mute_x = vol_x - 56;
                if lx >= mute_x && lx <= mute_x + 50 {
                    return HoverZone::MuteBtn;
                }
                if lx >= vol_x - 8 && lx <= vol_x + vol_w + 8 {
                    return HoverZone::VolSlider;
                }
            }
            return HoverZone::None;
        }

        if !self.ffmpeg_ok {
            let bx = win_w / 2 - 74;
            let by = TOPBAR_H + (win_h - TOPBAR_H - DOCK_H - STATUS_H) / 2 + 18;
            if lx >= bx && lx <= bx + 148 && ly >= by && ly <= by + 32 {
                return HoverZone::InstallFfmpegBtn;
            }
        }

        if ly >= TOPBAR_H && ly < dock_y {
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
    canvas.clear(accent.bg_deep);

    // Theater video frame blit (physical pixels)
    let view_y = TOPBAR_H;
    let view_h = (win_h - TOPBAR_H - DOCK_H - STATUS_H).max(40);
    if let Some((fw, fh, ref bgra)) = app.player.frame_snapshot() {
        let phys_vx = 0i32;
        let phys_vy = scale_i32(view_y, scale);
        let phys_vw = canvas.width;
        let phys_vh = scale_u32(view_h as u32, scale);
        let (ox, oy, _, _) = fit_letterbox(fw, fh, phys_vw, phys_vh);
        canvas.blit_bgra_rect(phys_vx + ox, phys_vy + oy, fw, fh, bgra);
    }

    let mut sc = ScaledCanvas::new(canvas, scale);

    // Top bar (flat M3 header)
    sc.fill_rect(0, 0, win_w, TOPBAR_H, accent.bg_header, 255);
    sc.fill_rect(0, TOPBAR_H - 1, win_w, 1, accent.border_hairline, 255);
    draw_btn(&mut sc, fonts, 10, 7, 56, 26, "Open", app.hover == HoverZone::OpenBtn, false, accent);
    draw_btn(&mut sc, fonts, 72, 7, 46, 26, "Prev", app.hover == HoverZone::PrevBtn, false, accent);
    draw_btn(&mut sc, fonts, 124, 7, 46, 26, "Next", app.hover == HoverZone::NextBtn, false, accent);

    if let Some(ref m) = app.meta {
        let mid_txt = format!("{}  ·  {}×{}  ·  {:.0} FPS  ·  {}", m.title, m.width, m.height, m.fps, m.vcodec);
        let mt = sc.truncate_text(fonts, &mid_txt, 11.5, (win_w - 390).max(80));
        sc.draw_text(fonts, &mt, 184, 24, 11.5, accent.text_primary);
    }

    let sp_lbl = format!("{:.2}x", app.speed_x100 as f32 / 100.0).replace(".00x", ".0x");
    draw_btn(&mut sc, fonts, win_w - 196, 7, 56, 26, &sp_lbl, app.hover == HoverZone::SpeedBtn, app.speed_x100 != 100, accent);
    draw_btn(&mut sc, fonts, win_w - 134, 7, 52, 26, "Loop", app.hover == HoverZone::LoopBtn, app.looping, accent);
    draw_btn(&mut sc, fonts, win_w - 76, 7, 64, 26, "Info", app.hover == HoverZone::InfoBtn, app.show_info, accent);

    // Missing FFmpeg or Empty Welcome Card (M3 22px flat tonal surface)
    if !app.ffmpeg_ok {
        let cx = win_w / 2 - 195;
        let cy = view_y + view_h / 2 - 68;
        sc.fill_rounded_rect(cx, cy, 390, 136, 22, accent.surface_elevated, 255);
        sc.stroke_rounded_rect(cx, cy, 390, 136, 22, accent.border_subtle, 220);
        sc.draw_text_bold(fonts, "FFmpeg Runtime Needed for Video", cx + 62, cy + 36, 15.0, accent.text_primary);
        sc.draw_text(
            fonts,
            "Click below to install FFmpeg for MP4, MKV, WebM, AVI & MOV playback",
            cx + 22,
            cy + 62,
            11.0,
            accent.text_secondary,
        );
        let lbl = if app.installing_ffmpeg { "Installing..." } else { "Install FFmpeg" };
        draw_primary_btn(&mut sc, fonts, win_w / 2 - 74, cy + 86, 148, 32, lbl, app.hover == HoverZone::InstallFfmpegBtn, accent);
    } else if app.meta.is_none() {
        let cx = win_w / 2 - 175;
        let cy = view_y + view_h / 2 - 54;
        sc.fill_rounded_rect(cx, cy, 350, 108, 22, accent.surface_elevated, 255);
        sc.stroke_rounded_rect(cx, cy, 350, 108, 22, accent.border_hairline, 210);
        sc.draw_text_bold(fonts, "RustX Video Player", cx + 98, cy + 40, 16.0, accent.text_primary);
        sc.draw_text(
            fonts,
            "Click Open to play MP4, MKV, WebM, AVI, MOV & more",
            cx + 34,
            cy + 68,
            11.5,
            accent.text_secondary,
        );
    }

    if app.show_info {
        if let Some(ref m) = app.meta {
            let (iw, ih) = (256, 142);
            let (ix, iy) = (win_w - iw - 14, view_y + 12);
            sc.fill_rounded_rect(ix, iy, iw, ih, 20, accent.bg_sidebar, 244);
            sc.stroke_rounded_rect(ix, iy, iw, ih, 20, accent.border_subtle, 225);
            draw_pill(&mut sc, fonts, ix + 14, iy + 12, 110, 22, &format!("{} / {}", m.vcodec, if m.has_audio { &m.acodec } else { "muted" }), true, false, accent);
            let rows = [
                ("Resolution", format!("{} × {}", m.width, m.height)),
                ("Frame Rate", format!("{:.2} FPS", m.fps)),
                ("Bitrate", format!("{} kbps", m.bitrate_kbps)),
            ];
            for (r, (k, v)) in rows.iter().enumerate() {
                let ry = iy + 58 + (r as i32) * 26;
                sc.draw_text(fonts, k, ix + 14, ry, 11.0, accent.text_secondary);
                let vw = sc.measure_text_bold(fonts, v, 11.0);
                sc.draw_text_bold(fonts, v, ix + iw - 14 - vw, ry, 11.0, accent.text_primary);
            }
        }
    }

    // Bottom Transport Dock
    let dock_y = win_h - STATUS_H - DOCK_H;
    sc.fill_rect(0, dock_y, win_w, DOCK_H, accent.bg_header, 255);
    sc.fill_rect(0, dock_y, win_w, 1, accent.border_hairline, 255);

    let pos_s = app.player.position_secs();
    let dur_s = app.player.duration_secs();
    sc.draw_text(fonts, &fmt_duration(pos_s), 14, dock_y + 18, 11.0, accent.text_secondary);
    let seek_frac = if dur_s > 0.1 { (pos_s / dur_s) as f32 } else { 0.0 };
    let st = app.player.state();
    let wave_phase = if st == VideoState::Playing { (pos_s as f32) * 3.0 } else { 0.0 };
    draw_wavy_slider(
        &mut sc,
        64,
        dock_y + 14,
        (win_w - 134).max(60),
        seek_frac,
        app.hover == HoverZone::SeekSlider,
        wave_phase,
        accent,
    );
    sc.draw_text(fonts, &fmt_duration(dur_s), win_w - 58, dock_y + 18, 11.0, accent.text_muted);

    let by = dock_y + 32;
    let play_lbl = match st {
        VideoState::Playing => "Pause",
        VideoState::Paused => "Play",
        VideoState::Stopped => "Play",
    };
    draw_btn(&mut sc, fonts, 14, by, 46, 28, "-10s", app.hover == HoverZone::Back10Btn, false, accent);
    let play_rad = if st == VideoState::Playing { 10 } else { 14 };
    let play_bg = if app.hover == HoverZone::PlayBtn { accent.hover } else { accent.primary };
    sc.fill_rounded_rect(66, by, 72, 28, play_rad, play_bg, 255);
    let ptw = sc.measure_text_bold(fonts, play_lbl, 11.5);
    sc.draw_text_bold(fonts, play_lbl, 66 + (72 - ptw) / 2, by + 18, 11.5, accent.on_primary);
    draw_btn(&mut sc, fonts, 144, by, 48, 28, "Step", app.hover == HoverZone::StepBtn, false, accent);
    draw_btn(&mut sc, fonts, 198, by, 46, 28, "+10s", app.hover == HoverZone::Fwd10Btn, false, accent);
    draw_btn(&mut sc, fonts, 250, by, 48, 28, "Stop", app.hover == HoverZone::StopBtn, false, accent);

    let vol_w = 110;
    let vol_x = win_w - 16 - vol_w;
    let mute_x = vol_x - 56;
    draw_btn(&mut sc, fonts, mute_x, by + 2, 50, 24, if app.muted { "Muted" } else { "Audio" }, app.hover == HoverZone::MuteBtn, app.muted, accent);
    draw_slider(&mut sc, vol_x, by + 14, vol_w, app.volume as f32 / 100.0, app.hover == HoverZone::VolSlider, accent);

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
    draw_status_bar(&mut sc, fonts, win_w, win_h, STATUS_H, left, &right, accent);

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
        volume: 85,
        muted: false,
        looping: false,
        speed_x100: 100,
        show_info: false,
        dragging_seek: false,
        dragging_vol: false,
        status_msg: None,
        hover: HoverZone::None,
        ctx_menu: None,
        dialog: None,
    };

    if let Some(p) = initial {
        let (lw, lh) = win.logical_size(&canvas);
        app.open_video(p, lw, lh, win.win_scale, &pipe, &win);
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
                        if let Some(ref m) = app.meta {
                            let (lw, lh) = win.logical_size(&canvas);
                            let bw = scale_u32(lw.max(64) as u32, win.win_scale);
                            let bh = scale_u32((lh - TOPBAR_H - DOCK_H - STATUS_H).max(64) as u32, win.win_scale);
                            app.player.update_target_fit(m.width, m.height, bw, bh);
                        }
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
                    if let Some(ref mut dlg) = app.dialog {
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
                    if app.dragging_seek {
                        let frac = ((lx - 64) as f64 / (lw - 134).max(60) as f64).clamp(0.0, 1.0);
                        let ms = (frac * app.player.duration_secs() * 1000.0).round() as u64;
                        app.player.seek_ms(ms);
                        dirty = true;
                        continue;
                    }
                    if app.dragging_vol {
                        let vol_w = 110;
                        let vol_x = lw - 16 - vol_w;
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

                    if let Some(ref mut dlg) = app.dialog {
                        if e.detail == 4 || e.detail == 5 {
                            if dlg.handle_wheel(if e.detail == 4 { -1 } else { 1 }, lh) {
                                dirty = true;
                            }
                        } else if e.detail == 1 {
                            match dlg.handle_click(lx, ly, lw, lh) {
                                FileDialogOutcome::None => dirty = true,
                                FileDialogOutcome::Cancelled => {
                                    app.dialog = None;
                                    dirty = true;
                                }
                                FileDialogOutcome::Confirmed(path) => {
                                    app.dialog = None;
                                    app.open_video(path, lw, lh, win.win_scale, &pipe, &win);
                                    dirty = true;
                                }
                            }
                        }
                        continue;
                    }

                    if e.detail == 4 || e.detail == 5 {
                        let delta: i32 = if e.detail == 4 { 5 } else { -5 };
                        app.volume = (app.volume as i32 + delta).clamp(0, 100) as u8;
                        app.player.set_volume(app.volume);
                        dirty = true;
                        continue;
                    }

                    if let Some(menu) = app.ctx_menu.take() {
                        if let Some(act) = menu.hit(lx, ly) {
                            match act {
                                1 => app.player.toggle_pause(),
                                2 => {
                                    app.speed_x100 = next_speed_x100(app.speed_x100);
                                    app.player.set_speed_x100(app.speed_x100);
                                }
                                3 => {
                                    app.looping = !app.looping;
                                    app.player.set_looping(app.looping);
                                }
                                4 => app.show_info = !app.show_info,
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

                    if e.detail == 3 && ly >= TOPBAR_H && ly < lh - STATUS_H - DOCK_H {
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
                        dirty = true;
                        continue;
                    }

                    if e.detail == 1 {
                        let hit = app.hit_test(lx, ly, lw, lh);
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
                                app.open_video(app.siblings[prev].clone(), lw, lh, win.win_scale, &pipe, &win);
                            }
                            HoverZone::NextBtn if !app.siblings.is_empty() => {
                                let next = (app.sib_idx + 1) % app.siblings.len();
                                app.open_video(app.siblings[next].clone(), lw, lh, win.win_scale, &pipe, &win);
                            }
                            HoverZone::SpeedBtn => {
                                app.speed_x100 = next_speed_x100(app.speed_x100);
                                app.player.set_speed_x100(app.speed_x100);
                            }
                            HoverZone::LoopBtn => {
                                app.looping = !app.looping;
                                app.player.set_looping(app.looping);
                            }
                            HoverZone::InfoBtn => app.show_info = !app.show_info,
                            HoverZone::InstallFfmpegBtn if !app.installing_ffmpeg => {
                                app.installing_ffmpeg = true;
                                app.status_msg = Some("Installing FFmpeg...".into());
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
                            HoverZone::Viewport if app.meta.is_some() => match app.player.state() {
                                VideoState::Playing | VideoState::Paused => app.player.toggle_pause(),
                                VideoState::Stopped => {
                                    if let Some(p) = app.current_path.clone() {
                                        app.open_video(p, lw, lh, win.win_scale, &pipe, &win);
                                    }
                                }
                            },
                            HoverZone::PlayBtn if app.meta.is_some() => match app.player.state() {
                                VideoState::Playing | VideoState::Paused => app.player.toggle_pause(),
                                VideoState::Stopped => {
                                    if let Some(p) = app.current_path.clone() {
                                        app.open_video(p, lw, lh, win.win_scale, &pipe, &win);
                                    }
                                }
                            },
                            HoverZone::StepBtn => app.player.step_frame(),
                            HoverZone::Back10Btn => {
                                let cur = app.player.position_secs();
                                app.player.seek_ms(((cur - 10.0).max(0.0) * 1000.0).round() as u64);
                            }
                            HoverZone::Fwd10Btn => {
                                let cur = app.player.position_secs();
                                let dur = app.player.duration_secs();
                                app.player.seek_ms(((cur + 10.0).min(dur) * 1000.0).round() as u64);
                            }
                            HoverZone::StopBtn => app.player.stop(),
                            HoverZone::MuteBtn => {
                                app.muted = !app.muted;
                                app.player.set_muted(app.muted);
                            }
                            HoverZone::SeekSlider => {
                                app.dragging_seek = true;
                                let frac = ((lx - 64) as f64 / (lw - 134).max(60) as f64).clamp(0.0, 1.0);
                                let ms = (frac * app.player.duration_secs() * 1000.0).round() as u64;
                                app.player.seek_ms(ms);
                            }
                            HoverZone::VolSlider => {
                                app.dragging_vol = true;
                                let vol_w = 110;
                                let vol_x = lw - 16 - vol_w;
                                let frac = ((lx - vol_x) as f32 / vol_w as f32).clamp(0.0, 1.0);
                                app.volume = (frac * 100.0).round() as u8;
                                app.player.set_volume(app.volume);
                            }
                            _ => {}
                        }
                        dirty = true;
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
                                let (lw, lh) = win.logical_size(&canvas);
                                app.open_video(path, lw, lh, win.win_scale, &pipe, &win);
                            }
                        }
                        dirty = true;
                        continue;
                    }
                    match sym {
                        KEY_SPACE => {
                            app.player.toggle_pause();
                            dirty = true;
                        }
                        KEY_LEFT => {
                            let cur = app.player.position_secs();
                            app.player.seek_ms(((cur - 5.0).max(0.0) * 1000.0).round() as u64);
                            dirty = true;
                        }
                        KEY_RIGHT => {
                            let cur = app.player.position_secs();
                            let dur = app.player.duration_secs();
                            app.player.seek_ms(((cur + 5.0).min(dur) * 1000.0).round() as u64);
                            dirty = true;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        while let Ok(res) = ff_rx.try_recv() {
            app.installing_ffmpeg = false;
            app.ffmpeg_ok = has_ffmpeg();
            match res {
                Ok(()) => app.status_msg = Some("FFmpeg installed — open any video file".into()),
                Err(err) => app.status_msg = Some(err),
            }
            dirty = true;
        }

        if app.player.take_ended() {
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

        let timeout_ms = if app.player.state() == VideoState::Playing { 80 } else { -1 };
        let (_, pipe_in, x_err) = wait_x11_or_pipe(win.x11_fd, pipe.fd(), timeout_ms);
        if pipe_in {
            pipe.drain();
            dirty = true;
        }
        if app.player.state() == VideoState::Playing {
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
}

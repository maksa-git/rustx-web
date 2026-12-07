use crate::turbo::TurboJpegCompressor;
use anyhow::{anyhow, Result};
use bytes::Bytes;
use std::os::raw::c_int;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tracing::{info, warn};
use x11rb::connection::Connection;
use x11rb::protocol::damage::{ConnectionExt as DamageExt, Damage, ReportLevel};
use x11rb::protocol::randr::{ConnectionExt as RandrExt, NotifyMask};
use x11rb::protocol::shm::{ConnectionExt as ShmExt, Seg};
use x11rb::protocol::xfixes::ConnectionExt as XFixesExt;
use x11rb::protocol::xproto::{ConnectionExt as XProtoExt, ImageFormat};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

struct ShmContext {
    seg: Seg,
    addr: *mut u8,
    size: usize,
}

unsafe impl Send for ShmContext {}
unsafe impl Sync for ShmContext {}

impl Drop for ShmContext {
    fn drop(&mut self) {
        if !self.addr.is_null() {
            unsafe {
                libc::shmdt(self.addr as *const libc::c_void);
            }
        }
    }
}

pub struct ScreenCapture {
    conn: Mutex<RustConnection>,
    root: u32,
    pub width: u16,
    pub height: u16,
    shm: Option<ShmContext>,
    damage: Option<Damage>,
    compressor: Mutex<TurboJpegCompressor>,
    screen_changed: AtomicBool,
}

impl ScreenCapture {
    pub fn new(display_name: &str) -> Result<Self> {
        let (conn, screen_num) = x11rb::connect(Some(display_name))
            .map_err(|e| anyhow!("Failed to connect to display {}: {}", display_name, e))?;

        let setup = conn.setup();
        let screen = &setup.roots[screen_num];
        let root = screen.root;
        let width = screen.width_in_pixels;
        let height = screen.height_in_pixels;

        let compressor = TurboJpegCompressor::new(width, height)?;
        let shm = Self::try_init_shm(&conn, width, height);
        let _ = conn.xfixes_query_version(4, 0);
        let _ = conn.randr_select_input(root, NotifyMask::SCREEN_CHANGE);
        let _ = conn.flush();
        let damage = Self::try_init_damage(&conn, root);

        info!(
            "Connected to X11 '{}' ({}x{}) - SHM: {}, XDamage: {}",
            display_name,
            width,
            height,
            if shm.is_some() { "ON" } else { "OFF" },
            if damage.is_some() { "ON" } else { "OFF" }
        );

        Ok(Self {
            conn: Mutex::new(conn),
            root,
            width,
            height,
            shm,
            damage,
            compressor: Mutex::new(compressor),
            screen_changed: AtomicBool::new(false),
        })
    }

    fn try_init_shm(conn: &RustConnection, width: u16, height: u16) -> Option<ShmContext> {
        let ver = conn.shm_query_version().ok()?.reply().ok()?;
        info!("X11 MIT-SHM Version: {}.{}", ver.major_version, ver.minor_version);

        let size = (width as usize) * (height as usize) * 4;
        let shmid = unsafe {
            libc::shmget(
                libc::IPC_PRIVATE,
                size,
                libc::IPC_CREAT | 0o600,
            )
        };
        if shmid < 0 {
            warn!("shmget failed, falling back to X11 GetImage");
            return None;
        }

        let addr = unsafe { libc::shmat(shmid, std::ptr::null(), 0) };
        unsafe { libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut()) };

        if addr == (-1isize) as *mut libc::c_void {
            warn!("shmat failed, falling back to X11 GetImage");
            return None;
        }

        let seg = conn.generate_id().ok()?;
        if conn.shm_attach(seg, shmid as u32, false).is_err() {
            unsafe { libc::shmdt(addr) };
            return None;
        }
        let _ = conn.flush();

        Some(ShmContext {
            seg,
            addr: addr as *mut u8,
            size,
        })
    }

    fn try_init_damage(conn: &RustConnection, root: u32) -> Option<Damage> {
        conn.damage_query_version(1, 1).ok()?.reply().ok()?;
        let dmg = conn.generate_id().ok()?;
        conn.damage_create(dmg, root, ReportLevel::RAW_RECTANGLES).ok()?;
        let _ = conn.flush();
        Some(dmg)
    }

    /// Drains all pending XDamage events and returns the unioned dirty rectangle (aligned to 16px MCU).
    /// Returns Ok(None) if nothing on screen changed since the last check (0 bytes copied!).
    pub fn poll_damage(&self) -> Result<Option<(u16, u16, u16, u16)>> {
        let Some(dmg) = self.damage else {
            return Ok(Some((0, 0, self.width, self.height)));
        };

        let conn = self.conn.lock().unwrap();
        let mut min_x = u16::MAX;
        let mut min_y = u16::MAX;
        let mut max_x = 0u16;
        let mut max_y = 0u16;
        let mut any = false;

        while let Some(ev) = conn.poll_for_event()? {
            match ev {
                Event::DamageNotify(d) => {
                    let x0 = d.area.x.max(0) as u16;
                    let y0 = d.area.y.max(0) as u16;
                    let x1 = x0.saturating_add(d.area.width).min(self.width);
                    let y1 = y0.saturating_add(d.area.height).min(self.height);
                    if x1 > x0 && y1 > y0 {
                        min_x = min_x.min(x0);
                        min_y = min_y.min(y0);
                        max_x = max_x.max(x1);
                        max_y = max_y.max(y1);
                        any = true;
                    }
                }
                Event::RandrScreenChangeNotify(_) => {
                    self.screen_changed.store(true, Ordering::Relaxed);
                }
                _ => {}
            }
        }

        if !any {
            return Ok(None);
        }

        let _ = conn.damage_subtract(dmg, 0u32, 0u32);
        let _ = conn.flush();

        // Align to 16px JPEG MCU grid for zero edge artifacts & faster SIMD encoding
        let ax0 = min_x & !15;
        let ay0 = min_y & !15;
        let ax1 = ((max_x + 15) & !15).min(self.width);
        let ay1 = ((max_y + 15) & !15).min(self.height);

        let w = ax1.saturating_sub(ax0);
        let h = ay1.saturating_sub(ay0);
        if w == 0 || h == 0 {
            return Ok(None);
        }
        Ok(Some((ax0, ay0, w, h)))
    }

    /// Re-initializes SHM and compressor when XRandR screen geometry changes live.
    pub fn check_screen_resize(&mut self, force_poll: bool) -> Result<Option<(u16, u16)>> {
        if !self.screen_changed.swap(false, Ordering::Relaxed) && !force_poll {
            return Ok(None);
        }

        let (new_w, new_h, old_seg) = {
            let conn = self.conn.lock().unwrap();
            let geom = conn.get_geometry(self.root)?.reply()?;
            let w = geom.width.max(320);
            let h = geom.height.max(240);
            if w == self.width && h == self.height {
                return Ok(None);
            }
            let seg = self.shm.as_ref().map(|s| s.seg);
            (w, h, seg)
        };

        {
            let conn = self.conn.lock().unwrap();
            if let Some(seg) = old_seg {
                let _ = conn.shm_detach(seg);
                let _ = conn.flush();
            }
        }
        self.shm = None;

        let new_shm = {
            let conn = self.conn.lock().unwrap();
            Self::try_init_shm(&conn, new_w, new_h)
        };
        let new_comp = TurboJpegCompressor::new(new_w, new_h)?;

        self.shm = new_shm;
        *self.compressor.lock().unwrap() = new_comp;
        self.width = new_w;
        self.height = new_h;
        info!("Screen capture dynamically resized to {}x{}", new_w, new_h);
        Ok(Some((new_w, new_h)))
    }

    /// Captures and TurboJPEG-compresses ONLY the requested rectangle (x, y, w, h).
    pub fn capture_rect(&self, x: u16, y: u16, w: u16, h: u16, quality: u8, subsamp: c_int) -> Result<Bytes> {
        let conn = self.conn.lock().unwrap();
        let rect_bytes = (w as usize) * (h as usize) * 4;

        let (raw_slice, fallback_data) = if let Some(ref shm) = self.shm {
            let cookie = conn.shm_get_image(
                self.root,
                x as i16,
                y as i16,
                w,
                h,
                !0,
                ImageFormat::Z_PIXMAP.into(),
                shm.seg,
                0,
            )?;
            let _ = cookie.reply()?;
            let slice = unsafe { std::slice::from_raw_parts(shm.addr, rect_bytes.min(shm.size)) };
            (slice, None)
        } else {
            let cookie = conn.get_image(
                ImageFormat::Z_PIXMAP,
                self.root,
                x as i16,
                y as i16,
                w,
                h,
                !0,
            )?;
            let reply = cookie.reply()?;
            let data = reply.data;
            (unsafe { &*(&data[..] as *const [u8]) }, Some(data))
        };

        let mut compressor = self.compressor.lock().unwrap();
        let jpeg_packet = compressor.compress_rect_bgrx(
            raw_slice,
            (w as usize) * 4,
            x,
            y,
            w,
            h,
            quality,
            subsamp,
        )?;
        drop(fallback_data);
        Ok(jpeg_packet)
    }

    pub fn capture_full(&self, quality: u8, subsamp: c_int) -> Result<Bytes> {
        self.capture_rect(0, 0, self.width, self.height, quality, subsamp)
    }

    /// Poll X11 XFixes cursor shape & map to CSS cursor string (returns Some only on change)
    pub fn poll_cursor_css(&self, last_serial: &mut u32) -> Option<&'static str> {
        let conn = self.conn.lock().unwrap();
        let reply = conn.xfixes_get_cursor_image_and_name().ok()?.reply().ok()?;
        if reply.cursor_serial == *last_serial {
            return None;
        }
        *last_serial = reply.cursor_serial;
        let name = String::from_utf8_lossy(&reply.name).to_lowercase();
        Some(map_x11_cursor_to_css(&name))
    }
}

fn map_x11_cursor_to_css(name: &str) -> &'static str {
    match name {
        "hand" | "hand1" | "hand2" | "pointer" | "pointing_hand" | "pointing-hand" | "openhand"
        | "link" | "9d800788f1b08800ae810202380a0822" | "e29285e634086352946a0e7090d73106" => "pointer",
        "xterm" | "text" | "ibeam" | "vertical-text" => "text",
        "sb_h_double_arrow" | "ew-resize" | "e-resize" | "w-resize" | "left_side" | "right_side"
        | "col-resize" | "size_hor" | "h_double_arrow" => "ew-resize",
        "sb_v_double_arrow" | "ns-resize" | "n-resize" | "s-resize" | "top_side" | "bottom_side"
        | "row-resize" | "size_ver" | "v_double_arrow" => "ns-resize",
        "top_left_corner" | "bottom_right_corner" | "nwse-resize" | "nw-resize" | "se-resize"
        | "size_fdiag" | "bd_double_arrow" => "nwse-resize",
        "top_right_corner" | "bottom_left_corner" | "nesw-resize" | "ne-resize" | "sw-resize"
        | "size_bdiag" | "fd_double_arrow" => "nesw-resize",
        "fleur" | "move" | "all-scroll" | "size_all" => "move",
        "grab" => "grab",
        "grabbing" | "closedhand" | "dnd-move" => "grabbing",
        "watch" | "wait" => "wait",
        "left_ptr_watch" | "progress" | "half-busy" => "progress",
        "crosshair" | "cross" | "tcross" | "plus" => "crosshair",
        "not-allowed" | "crossed_circle" | "no-drop" | "forbidden" => "not-allowed",
        "copy" | "dnd-copy" => "copy",
        "help" | "question_arrow" => "help",
        _ => "default",
    }
}

/// Switches X11 display mode live via XRandR using CVT reduced-blanking 60 Hz modelines.
pub fn apply_xrandr_resize(display: &str, req_w: u16, req_h: u16) -> Result<()> {
    let w = (req_w.clamp(800, 3840) & !1) as u32;
    let h = (req_h.clamp(600, 2160) & !1) as u32;

    let query = Command::new("xrandr")
        .env("DISPLAY", display)
        .arg("-q")
        .output()?;
    if !query.status.success() {
        return Err(anyhow!("xrandr -q failed"));
    }

    let stdout = String::from_utf8_lossy(&query.stdout);
    let mut output_name: Option<String> = None;
    let mut exact_mode: Option<String> = None;
    let wanted_std = format!("{}x{}", w, h);
    let wanted_custom = format!("rustx_{}x{}", w, h);

    for line in stdout.lines() {
        if let Some((name, rest)) = line.split_once(" connected") {
            let trimmed = name.trim();
            if output_name.is_none() || rest.contains("primary") {
                output_name = Some(trimmed.to_string());
            }
        } else if line.starts_with("   ") {
            let mode = line.split_whitespace().next().unwrap_or("");
            if mode == wanted_std || mode == wanted_custom {
                exact_mode = Some(mode.to_string());
            }
        }
    }

    let out = output_name.unwrap_or_else(|| "default".to_string());
    let mode_to_set = if let Some(m) = exact_mode {
        m
    } else {
        // Compute clean CVT-RB 60 Hz modeline
        let h_blank = 160u32;
        let h_total = w + h_blank;
        let h_sync_start = w + 48;
        let h_sync_end = h_sync_start + 32;
        let v_blank = ((h as f64) * 0.032).round().max(18.0) as u32;
        let v_total = h + v_blank;
        let v_sync_start = h + 3;
        let v_sync_end = v_sync_start + 6;
        let pclk_mhz = (h_total as f64) * (v_total as f64) * 60.0 / 1_000_000.0;

        let newmode = Command::new("xrandr")
            .env("DISPLAY", display)
            .args([
                "--newmode",
                &wanted_custom,
                &format!("{:.2}", pclk_mhz),
                &w.to_string(),
                &h_sync_start.to_string(),
                &h_sync_end.to_string(),
                &h_total.to_string(),
                &h.to_string(),
                &v_sync_start.to_string(),
                &v_sync_end.to_string(),
                &v_total.to_string(),
                "+hsync",
                "-vsync",
            ])
            .output()?;
        if !newmode.status.success() {
            let err = String::from_utf8_lossy(&newmode.stderr);
            if !err.contains("already exists") {
                return Err(anyhow!("xrandr --newmode failed: {}", err.trim()));
            }
        }
        let addmode = Command::new("xrandr")
            .env("DISPLAY", display)
            .args(["--addmode", &out, &wanted_custom])
            .output()?;
        if !addmode.status.success() {
            let err = String::from_utf8_lossy(&addmode.stderr);
            return Err(anyhow!("xrandr --addmode failed: {}", err.trim()));
        }
        wanted_custom
    };

    let set = Command::new("xrandr")
        .env("DISPLAY", display)
        .args(["--output", &out, "--mode", &mode_to_set])
        .output()?;
    if !set.status.success() {
        let err = String::from_utf8_lossy(&set.stderr);
        return Err(anyhow!("xrandr --output {} --mode {} failed: {}", out, mode_to_set, err.trim()));
    }
    Ok(())
}

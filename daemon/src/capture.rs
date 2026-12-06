use crate::turbo::TurboJpegCompressor;
use anyhow::{anyhow, Result};
use bytes::Bytes;
use std::sync::Mutex;
use tracing::{info, warn};
use x11rb::connection::Connection;
use x11rb::protocol::shm::{ConnectionExt as ShmExt, Seg};
use x11rb::protocol::xfixes::ConnectionExt as XFixesExt;
use x11rb::protocol::xproto::{ConnectionExt as XProtoExt, ImageFormat};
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
    compressor: Mutex<TurboJpegCompressor>,
    prev_frame: Mutex<Vec<u8>>,
    idle_count: Mutex<u32>,
    cached_jpeg: Mutex<Option<Bytes>>,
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

        let compressor = TurboJpegCompressor::new()?;
        let shm = Self::try_init_shm(&conn, width, height);
        let _ = conn.xfixes_query_version(4, 0);

        let frame_size = (width as usize) * (height as usize) * 4;

        info!(
            "Connected to X11 '{}' ({}x{}) - SHM Zero-Copy: {}",
            display_name,
            width,
            height,
            if shm.is_some() { "ENABLED" } else { "DISABLED (Fallback to GetImage)" }
        );

        Ok(Self {
            conn: Mutex::new(conn),
            root,
            width,
            height,
            shm,
            compressor: Mutex::new(compressor),
            prev_frame: Mutex::new(vec![0u8; frame_size]),
            idle_count: Mutex::new(0),
            cached_jpeg: Mutex::new(None),
        })
    }

    fn try_init_shm(conn: &RustConnection, width: u16, height: u16) -> Option<ShmContext> {
        let version = conn.shm_query_version().ok()?.reply().ok()?;
        info!("X11 MIT-SHM Version: {}.{}", version.major_version, version.minor_version);

        let size = (width as usize) * (height as usize) * 4;
        let shmid = unsafe { libc::shmget(libc::IPC_PRIVATE, size, libc::IPC_CREAT | 0o777) };
        if shmid < 0 {
            warn!("Failed to allocate shared memory via shmget");
            return None;
        }

        let addr = unsafe { libc::shmat(shmid, std::ptr::null(), 0) as *mut u8 };
        if addr as isize == -1 {
            warn!("Failed to attach shared memory via shmat");
            unsafe { libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut()); }
            return None;
        }

        // Mark for deletion upon detach
        unsafe { libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut()); }

        let seg = match conn.generate_id() {
            Ok(id) => id,
            Err(_) => {
                unsafe { libc::shmdt(addr as *const libc::c_void); }
                return None;
            }
        };

        if conn.shm_attach(seg, shmid as u32, false).is_err() {
            warn!("X server rejected shm_attach");
            unsafe { libc::shmdt(addr as *const libc::c_void); }
            return None;
        }

        Some(ShmContext { seg, addr, size })
    }

    /// Captures the screen. Returns `Ok(Some(Bytes))` if dirty or keepalive,
    /// or `Ok(None)` if identical to previous frame (saves CPU & bandwidth).
    pub fn capture_jpeg(&self, quality: u8) -> Result<Option<Bytes>> {
        let conn = self.conn.lock().unwrap();

        // 1. Fetch raw BGRX frame buffer
        let (raw_slice, fallback_data) = if let Some(ref shm) = self.shm {
            let cookie = conn.shm_get_image(
                self.root,
                0,
                0,
                self.width,
                self.height,
                !0,
                ImageFormat::Z_PIXMAP.into(),
                shm.seg,
                0,
            )?;
            let _ = cookie.reply()?;
            let slice = unsafe { std::slice::from_raw_parts(shm.addr, shm.size) };
            (slice, None)
        } else {
            let cookie = conn.get_image(
                ImageFormat::Z_PIXMAP,
                self.root,
                0,
                0,
                self.width,
                self.height,
                !0,
            )?;
            let reply = cookie.reply()?;
            let data = reply.data;
            (unsafe { &*(&data[..] as *const [u8]) }, Some(data))
        };

        // 2. High-speed dirty check using libc::memcmp (early-exits on 1st modified byte)
        let mut prev = self.prev_frame.lock().unwrap();
        let mut idle = self.idle_count.lock().unwrap();
        let mut cached = self.cached_jpeg.lock().unwrap();

        let is_dirty = if prev.len() == raw_slice.len() {
            unsafe {
                libc::memcmp(
                    raw_slice.as_ptr() as *const libc::c_void,
                    prev.as_ptr() as *const libc::c_void,
                    raw_slice.len(),
                ) != 0
            }
        } else {
            true
        };

        if !is_dirty {
            *idle += 1;
            // Send keepalive frame periodically (~500ms) so client clock/status stays alive
            if *idle >= 30 {
                *idle = 0;
                if let Some(ref jpeg) = *cached {
                    return Ok(Some(jpeg.clone()));
                }
            } else {
                // Buffer is unchanged: completely skip TurboJPEG compression!
                return Ok(None);
            }
        }

        // Screen changed: reset idle counter, update previous frame buffer
        *idle = 0;
        prev.copy_from_slice(raw_slice);
        drop(fallback_data); // free if used fallback

        // 3. Compress using zero-allocation TurboJPEG
        let mut compressor = self.compressor.lock().unwrap();
        let jpeg_bytes = compressor.compress_bgrx(raw_slice, self.width, self.height, quality)?;

        *cached = Some(jpeg_bytes.clone());
        Ok(Some(jpeg_bytes))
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
        // Clickable / pointer (including legacy X11/GTK/Firefox cursor hashes)
        "hand" | "hand1" | "hand2" | "pointer" | "pointing_hand" | "pointing-hand" | "openhand"
        | "link" | "9d800788f1b08800ae810202380a0822" | "e29285e634086352946a0e7090d73106" => "pointer",
        // Text selection
        "xterm" | "text" | "ibeam" | "vertical-text" => "text",
        // Horizontal resize
        "sb_h_double_arrow" | "ew-resize" | "e-resize" | "w-resize" | "left_side" | "right_side"
        | "col-resize" | "size_hor" | "h_double_arrow" => "ew-resize",
        // Vertical resize
        "sb_v_double_arrow" | "ns-resize" | "n-resize" | "s-resize" | "top_side" | "bottom_side"
        | "row-resize" | "size_ver" | "v_double_arrow" => "ns-resize",
        // Diagonal NW-SE resize
        "top_left_corner" | "bottom_right_corner" | "nwse-resize" | "nw-resize" | "se-resize"
        | "size_fdiag" | "bd_double_arrow" => "nwse-resize",
        // Diagonal NE-SW resize
        "top_right_corner" | "bottom_left_corner" | "nesw-resize" | "ne-resize" | "sw-resize"
        | "size_bdiag" | "fd_double_arrow" => "nesw-resize",
        // Move / drag
        "fleur" | "move" | "all-scroll" | "size_all" => "move",
        "grab" => "grab",
        "grabbing" | "closedhand" | "dnd-move" => "grabbing",
        // Busy / wait / crosshair / forbidden
        "watch" | "wait" => "wait",
        "left_ptr_watch" | "progress" | "half-busy" => "progress",
        "crosshair" | "cross" | "tcross" | "plus" => "crosshair",
        "not-allowed" | "crossed_circle" | "no-drop" | "forbidden" => "not-allowed",
        "copy" | "dnd-copy" => "copy",
        "help" | "question_arrow" => "help",
        _ => "default",
    }
}

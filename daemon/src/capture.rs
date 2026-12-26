use anyhow::{anyhow, Result};
use std::os::unix::io::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tracing::{info, warn};
use x11rb::connection::Connection;
use x11rb::protocol::damage::{ConnectionExt as DamageExt, Damage, ReportLevel};
use x11rb::protocol::randr::{ConnectionExt as RandrExt, NotifyMask};
use x11rb::protocol::shm::{ConnectionExt as ShmExt, Seg};
use x11rb::protocol::xfixes::{ConnectionExt as XFixesExt, CursorNotifyMask};
use x11rb::protocol::xproto::{ConnectionExt as XProtoExt, ImageFormat};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

const MAX_DIRTY_RECTS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirtyRect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

impl DirtyRect {
    #[inline]
    pub fn area(self) -> u32 {
        (self.w as u32) * (self.h as u32)
    }

    #[inline]
    pub fn union(self, other: Self) -> Self {
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = self.x.saturating_add(self.w).max(other.x.saturating_add(other.w));
        let y1 = self.y.saturating_add(self.h).max(other.y.saturating_add(other.h));
        Self {
            x: x0,
            y: y0,
            w: x1.saturating_sub(x0),
            h: y1.saturating_sub(y0),
        }
    }

    #[inline]
    pub fn intersects_expanded(self, other: Self, pad: u16) -> bool {
        let ax0 = self.x.saturating_sub(pad);
        let ay0 = self.y.saturating_sub(pad);
        let ax1 = self.x.saturating_add(self.w).saturating_add(pad);
        let ay1 = self.y.saturating_add(self.h).saturating_add(pad);

        let bx0 = other.x;
        let by0 = other.y;
        let bx1 = other.x.saturating_add(other.w);
        let by1 = other.y.saturating_add(other.h);

        ax0 < bx1 && ax1 > bx0 && ay0 < by1 && ay1 > by0
    }

    #[inline]
    pub fn clamp(self, max_w: u16, max_h: u16) -> Option<Self> {
        let x0 = self.x.min(max_w);
        let y0 = self.y.min(max_h);
        let x1 = self.x.saturating_add(self.w).min(max_w);
        let y1 = self.y.saturating_add(self.h).min(max_h);
        let w = x1.saturating_sub(x0);
        let h = y1.saturating_sub(y0);
        if w == 0 || h == 0 {
            None
        } else {
            Some(Self { x: x0, y: y0, w, h })
        }
    }
}

/// Aligns raw XDamage boxes to 16 px JPEG MCUs and merges nearby rects into `<= 8` disjoint/compact regions.
pub fn merge_dirty_rects(raw: &[(u16, u16, u16, u16)], sw: u16, sh: u16) -> Vec<DirtyRect> {
    if sw == 0 || sh == 0 || raw.is_empty() {
        return Vec::new();
    }

    let mut rects: Vec<DirtyRect> = Vec::with_capacity(raw.len().min(32));
    for &(rx, ry, rw, rh) in raw {
        if rw == 0 || rh == 0 {
            continue;
        }
        let x0 = rx.min(sw);
        let y0 = ry.min(sh);
        let x1 = rx.saturating_add(rw).min(sw);
        let y1 = ry.saturating_add(rh).min(sh);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let ax0 = x0 & !15;
        let ay0 = y0 & !15;
        let ax1 = x1.saturating_add(15) & !15;
        let ay1 = y1.saturating_add(15) & !15;
        let ax1 = ax1.min(sw);
        let ay1 = ay1.min(sh);
        let w = ax1.saturating_sub(ax0);
        let h = ay1.saturating_sub(ay0);
        if w > 0 && h > 0 {
            rects.push(DirtyRect { x: ax0, y: ay0, w, h });
        }
    }

    if rects.is_empty() {
        return rects;
    }

    // Greedily merge overlapping / nearby rects (< 32 px gap) or low-waste unions (< 25% overhead)
    loop {
        let mut merged_any = false;
        'outer: for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                let a = rects[i];
                let b = rects[j];
                let u = a.union(b);
                let sum_area = (a.area() as u64).saturating_add(b.area() as u64);
                let waste = (u.area() as u64).saturating_sub(sum_area);
                if a.intersects_expanded(b, 32) || waste.saturating_mul(4) < sum_area {
                    rects[i] = u;
                    rects.swap_remove(j);
                    merged_any = true;
                    break 'outer;
                }
            }
        }
        if !merged_any {
            break;
        }
    }

    // Cap to MAX_DIRTY_RECTS by merging the pair with minimum wasted extra pixels
    while rects.len() > MAX_DIRTY_RECTS {
        let mut best_i = 0usize;
        let mut best_j = 1usize;
        let mut best_waste = u64::MAX;
        for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                let a = rects[i];
                let b = rects[j];
                let u = a.union(b);
                let sum_area = a.area() as u64 + b.area() as u64;
                let waste = (u.area() as u64).saturating_sub(sum_area);
                if waste < best_waste {
                    best_waste = waste;
                    best_i = i;
                    best_j = j;
                }
            }
        }
        rects[best_i] = rects[best_i].union(rects[best_j]);
        rects.swap_remove(best_j);
    }

    let total_pixels = (sw as u64) * (sh as u64);
    let covered: u64 = rects.iter().map(|r| r.area() as u64).sum();
    if covered * 100 > total_pixels * 65 {
        return vec![DirtyRect {
            x: 0,
            y: 0,
            w: sw,
            h: sh,
        }];
    }

    rects.sort_unstable_by_key(|r| (r.y, r.x));
    rects
}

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
    x11_fd: i32,
    root: u32,
    pub width: u16,
    pub height: u16,
    shm: Option<ShmContext>,
    damage: Option<Damage>,
    screen_changed: AtomicBool,
    cursor_dirty: AtomicBool,
}

impl ScreenCapture {
    pub fn new(display_name: &str) -> Result<Self> {
        let (conn, screen_num) = x11rb::connect(Some(display_name))
            .map_err(|e| anyhow!("Failed to connect to display {}: {}", display_name, e))?;

        let x11_fd = conn.stream().as_raw_fd();
        let setup = conn.setup();
        let screen = &setup.roots[screen_num];
        let root = screen.root;
        let width = screen.width_in_pixels;
        let height = screen.height_in_pixels;

        let shm = None; // Lazily attached when first browser viewer connects
        let _ = conn.xfixes_query_version(4, 0);
        let _ = conn.xfixes_select_cursor_input(root, CursorNotifyMask::DISPLAY_CURSOR);
        let _ = conn.randr_select_input(root, NotifyMask::SCREEN_CHANGE);
        let _ = conn.flush();
        let damage = Self::try_init_damage(&conn, root);

        info!(
            "Connected to X11 '{}' ({}x{}) - SHM: {}, XDamage: {}, XFixesCursorEvents: ON",
            display_name,
            width,
            height,
            if shm.is_some() { "ON" } else { "OFF" },
            if damage.is_some() { "ON" } else { "OFF" }
        );

        Ok(Self {
            conn: Mutex::new(conn),
            x11_fd,
            root,
            width,
            height,
            shm,
            damage,
            screen_changed: AtomicBool::new(false),
            cursor_dirty: AtomicBool::new(true),
        })
    }

    fn checked_shm_size(width: u16, height: u16) -> Option<usize> {
        if width == 0 || height == 0 {
            return None;
        }
        const MAX_SHM_PIXELS: usize = 64 * 1024 * 1024;
        let pixels = (width as usize).checked_mul(height as usize)?;
        if pixels > MAX_SHM_PIXELS {
            return None;
        }
        pixels.checked_mul(4)
    }

    fn try_init_shm(conn: &RustConnection, width: u16, height: u16) -> Option<ShmContext> {
        let ver = conn.shm_query_version().ok()?.reply().ok()?;
        info!("X11 MIT-SHM Version: {}.{}", ver.major_version, ver.minor_version);

        let size = Self::checked_shm_size(width, height)?;
        let shmid = unsafe { libc::shmget(libc::IPC_PRIVATE, size, libc::IPC_CREAT | 0o600) };
        if shmid < 0 {
            warn!("shmget failed, falling back to X11 GetImage");
            return None;
        }

        let addr = unsafe { libc::shmat(shmid, std::ptr::null(), 0) };
        if addr == (-1isize) as *mut libc::c_void {
            warn!("shmat failed, falling back to X11 GetImage");
            unsafe { libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut()) };
            return None;
        }

        let seg = match conn.generate_id() {
            Ok(id) => id,
            Err(_) => {
                unsafe {
                    libc::shmdt(addr);
                    libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
                }
                return None;
            }
        };

        let attached = conn
            .shm_attach(seg, shmid as u32, false)
            .ok()
            .and_then(|cookie| cookie.check().ok())
            .is_some();
        // Mark for removal only after the X server processes shm_attach (or for cleanup on failure).
        unsafe { libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut()) };
        if !attached {
            warn!("shm_attach failed, falling back to X11 GetImage");
            unsafe { libc::shmdt(addr) };
            return None;
        }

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

    /// Blocks until X11 socket events arrive, wake_rd_fd is signaled, or timeout_ms expires.
    pub fn wait_for_x11_or_wake(&self, wake_rd_fd: i32, timeout_ms: i32) {
        let mut fds = [
            libc::pollfd {
                fd: self.x11_fd,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: wake_rd_fd,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let nfds = if wake_rd_fd >= 0 { 2 } else { 1 };
        unsafe {
            libc::poll(fds.as_mut_ptr(), nfds, timeout_ms);
        }
    }

    /// Drains all pending X11 events (Damage, RandR resize, XFixes cursor) and returns clustered dirty rects.
    pub fn poll_damage_rects(&self) -> Result<Vec<DirtyRect>> {
        let Some(dmg) = self.damage else {
            return Ok(vec![DirtyRect {
                x: 0,
                y: 0,
                w: self.width,
                h: self.height,
            }]);
        };

        let conn = self.conn.lock().unwrap();
        let mut raw = Vec::with_capacity(16);

        while let Some(ev) = conn.poll_for_event()? {
            match ev {
                Event::DamageNotify(d) => {
                    if let Some(rect) =
                        clip_damage_area(d.area.x, d.area.y, d.area.width, d.area.height)
                    {
                        raw.push(rect);
                    }
                }
                Event::RandrScreenChangeNotify(_) => {
                    self.screen_changed.store(true, Ordering::Relaxed);
                }
                Event::XfixesCursorNotify(_) => {
                    self.cursor_dirty.store(true, Ordering::Relaxed);
                }
                _ => {}
            }
        }

        if raw.is_empty() {
            return Ok(Vec::new());
        }

        let _ = conn.damage_subtract(dmg, 0u32, 0u32);
        let _ = conn.flush();

        Ok(merge_dirty_rects(&raw, self.width, self.height))
    }

    /// Releases the X11 MIT-SHM segment when no browser clients are connected.
    pub fn release_shm(&mut self) {
        if let Some(shm) = self.shm.take() {
            let conn = self.conn.lock().unwrap();
            let _ = conn.shm_detach(shm.seg);
            let _ = conn.flush();
        }
    }

    /// Ensures the X11 MIT-SHM segment is attached for active capture.
    pub fn ensure_shm(&mut self) {
        if self.shm.is_none() {
            let conn = self.conn.lock().unwrap();
            self.shm = Self::try_init_shm(&conn, self.width, self.height);
        }
    }

    /// Re-initializes MIT-SHM context when XRandR screen geometry changes live.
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

        let new_shm = if old_seg.is_some() {
            let conn = self.conn.lock().unwrap();
            Self::try_init_shm(&conn, new_w, new_h)
        } else {
            None
        };

        self.shm = new_shm;
        self.width = new_w;
        self.height = new_h;
        self.cursor_dirty.store(true, Ordering::Relaxed);
        info!("Screen capture dynamically resized to {}x{}", new_w, new_h);
        Ok(Some((new_w, new_h)))
    }

    /// Grabs a sub-rectangle directly in MIT-SHM (zero copy) and invokes closure `f` with the immutable BGRX slice.
    pub fn with_rect_bgrx<F, R>(&self, rect: DirtyRect, f: F) -> Result<R>
    where
        F: FnOnce(&[u8]) -> Result<R>,
    {
        let conn = self.conn.lock().unwrap();
        let rect_bytes = Self::checked_shm_size(rect.w, rect.h)
            .ok_or_else(|| anyhow!("Capture rect {}x{} invalid or oversized", rect.w, rect.h))?;

        if let Some(ref shm) = self.shm {
            let cookie = conn.shm_get_image(
                self.root,
                rect.x as i16,
                rect.y as i16,
                rect.w,
                rect.h,
                !0,
                ImageFormat::Z_PIXMAP.into(),
                shm.seg,
                0,
            )?;
            let _ = cookie.reply()?;
            let slice = unsafe { std::slice::from_raw_parts(shm.addr, rect_bytes.min(shm.size)) };
            f(slice)
        } else {
            let cookie = conn.get_image(
                ImageFormat::Z_PIXMAP,
                self.root,
                rect.x as i16,
                rect.y as i16,
                rect.w,
                rect.h,
                !0,
            )?;
            let reply = cookie.reply()?;
            f(&reply.data)
        }
    }

    /// Grabs a sub-rectangle into `dst` (used when batching multiple disjoint dirty rects per frame).
    pub fn grab_rect_bgrx(&self, rect: DirtyRect, dst: &mut Vec<u8>) -> Result<()> {
        self.with_rect_bgrx(rect, |slice| {
            dst.clear();
            dst.extend_from_slice(slice);
            Ok(())
        })
    }

    /// Reads cursor shape from X11 only when an XFixes CursorNotify event signaled a cursor change.
    pub fn poll_cursor_css(&self, last_serial: &mut u32) -> Option<&'static str> {
        if !self.cursor_dirty.swap(false, Ordering::Relaxed) {
            return None;
        }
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

fn clip_damage_area(x: i16, y: i16, width: u16, height: u16) -> Option<(u16, u16, u16, u16)> {
    let x0 = x as i32;
    let y0 = y as i32;
    let x1 = x0 + width as i32;
    let y1 = y0 + height as i32;
    let cx0 = x0.max(0);
    let cy0 = y0.max(0);
    let cw = x1.saturating_sub(cx0);
    let ch = y1.saturating_sub(cy0);
    if cw > 0 && ch > 0 {
        Some((
            cx0.min(u16::MAX as i32) as u16,
            cy0.min(u16::MAX as i32) as u16,
            cw.min(u16::MAX as i32) as u16,
            ch.min(u16::MAX as i32) as u16,
        ))
    } else {
        None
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
    rustx_common::xrandr::apply_mode(Some(display), req_w as u32, req_h as u32)
        .map_err(|e| anyhow!(e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disjoint_top_and_bottom_rects_stay_separate() {
        let raw = [(1200, 4, 80, 22), (1120, 1360, 120, 48)];
        let merged = merge_dirty_rects(&raw, 2560, 1440);
        assert_eq!(merged.len(), 2);
        assert!(merged[0].y < merged[1].y);
    }

    #[test]
    fn nearby_rects_merge_into_single_union() {
        let raw = [(100, 100, 30, 30), (140, 105, 40, 35)];
        let merged = merge_dirty_rects(&raw, 1920, 1080);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].x, 96);
        assert_eq!(merged[0].y, 96);
    }

    #[test]
    fn many_rects_cap_cleanly_at_eight() {
        let mut raw = Vec::new();
        for i in 0..14u16 {
            raw.push((i * 170, (i % 3) * 420, 40, 40));
        }
        let merged = merge_dirty_rects(&raw, 2560, 1440);
        assert!(!merged.is_empty() && merged.len() <= MAX_DIRTY_RECTS);
        for &(rx, ry, rw, rh) in &raw {
            assert!(merged.iter().any(|m| {
                m.x <= rx
                    && m.y <= ry
                    && m.x + m.w >= rx + rw
                    && m.y + m.h >= ry + rh
            }));
        }
    }

    #[test]
    fn negative_damage_origin_clips_width_and_height() {
        assert_eq!(clip_damage_area(-10, -5, 30, 20), Some((0, 0, 20, 15)));
        assert_eq!(clip_damage_area(-30, 0, 20, 20), None);
        assert_eq!(clip_damage_area(10, -20, 50, 20), None);
        assert_eq!(clip_damage_area(10, 20, 30, 40), Some((10, 20, 30, 40)));
    }

    #[test]
    fn checked_shm_size_rejects_zero_and_oversized_dimensions() {
        assert_eq!(ScreenCapture::checked_shm_size(0, 100), None);
        assert_eq!(ScreenCapture::checked_shm_size(100, 0), None);
        assert_eq!(ScreenCapture::checked_shm_size(u16::MAX, u16::MAX), None);
        assert_eq!(
            ScreenCapture::checked_shm_size(1920, 1080),
            Some(1920 * 1080 * 4)
        );
    }

    #[test]
    fn large_rect_merge_does_not_overflow_u32_waste() {
        // Two large distant rects whose union waste * 4 exceeds u32::MAX.
        let raw = [(0, 0, 100, 100), (u16::MAX - 100, u16::MAX - 100, 100, 100)];
        let merged = merge_dirty_rects(&raw, u16::MAX, u16::MAX);
        assert_eq!(merged.len(), 2);
    }
}

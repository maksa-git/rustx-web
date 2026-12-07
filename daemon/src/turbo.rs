use anyhow::{anyhow, Result};
use bytes::{BufMut, Bytes, BytesMut};
use std::os::raw::{c_int, c_uchar, c_ulong, c_void};

pub const TJPF_BGRX: c_int = 3;
pub const TJSAMP_444: c_int = 0;
pub const TJSAMP_420: c_int = 2;
pub const TJFLAG_FASTDCT: c_int = 2048;
pub const TJFLAG_NOREALLOC: c_int = 1024;

extern "C" {
    fn tjInitCompress() -> *mut c_void;
    fn tjBufSize(width: c_int, height: c_int, jpegSubsamp: c_int) -> c_ulong;
    fn tjCompress2(
        handle: *mut c_void,
        src_buf: *const c_uchar,
        width: c_int,
        pitch: c_int,
        height: c_int,
        pixel_format: c_int,
        jpeg_buf: *mut *mut c_uchar,
        jpeg_size: *mut c_ulong,
        jpeg_subsamp: c_int,
        jpeg_qual: c_int,
        flags: c_int,
    ) -> c_int;
    fn tjDestroy(handle: *mut c_void) -> c_int;
}

pub struct TurboJpegCompressor {
    handle: *mut c_void,
    buffer: Vec<u8>,
}

unsafe impl Send for TurboJpegCompressor {}

impl TurboJpegCompressor {
    pub fn new(width: u16, height: u16) -> Result<Self> {
        let handle = unsafe { tjInitCompress() };
        if handle.is_null() {
            return Err(anyhow!("Failed to initialize TurboJPEG compressor"));
        }
        let max_size = unsafe { tjBufSize(width as c_int, height as c_int, TJSAMP_444) } as usize;
        let buffer = vec![0u8; max_size.max(256 * 1024)];
        Ok(Self { handle, buffer })
    }

    /// Zero-copy sub-rectangle compression directly from a tightly packed or strided BGRX buffer.
    /// Prepends an 8-byte big-endian header: [x: u16, y: u16, w: u16, h: u16] + JPEG bytes.
    #[allow(clippy::too_many_arguments)]
    pub fn compress_rect_bgrx(
        &mut self,
        src: &[u8],
        src_pitch_bytes: usize,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        quality: u8,
        subsamp: c_int,
    ) -> Result<Bytes> {
        let needed_size = unsafe { tjBufSize(w as c_int, h as c_int, subsamp) } as usize;
        if self.buffer.len() < needed_size {
            self.buffer.resize(needed_size, 0);
        }

        let mut jpeg_buf: *mut c_uchar = self.buffer.as_mut_ptr();
        let mut jpeg_size: c_ulong = self.buffer.len() as c_ulong;

        let ret = unsafe {
            tjCompress2(
                self.handle,
                src.as_ptr(),
                w as c_int,
                src_pitch_bytes as c_int,
                h as c_int,
                TJPF_BGRX,
                &mut jpeg_buf,
                &mut jpeg_size,
                subsamp,
                quality as c_int,
                TJFLAG_FASTDCT | TJFLAG_NOREALLOC,
            )
        };

        if ret != 0 {
            return Err(anyhow!("TurboJPEG compression failed (code {})", ret));
        }

        let total = 8 + jpeg_size as usize;
        let mut out = BytesMut::with_capacity(total);
        out.put_u16(x);
        out.put_u16(y);
        out.put_u16(w);
        out.put_u16(h);
        out.extend_from_slice(&self.buffer[..jpeg_size as usize]);
        Ok(out.freeze())
    }
}

impl Drop for TurboJpegCompressor {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                tjDestroy(self.handle);
            }
        }
    }
}

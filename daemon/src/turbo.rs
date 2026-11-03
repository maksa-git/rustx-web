use anyhow::{anyhow, Result};
use bytes::Bytes;
use std::os::raw::{c_int, c_uchar, c_ulong, c_void};

pub const TJPF_BGRX: c_int = 3;
pub const TJSAMP_420: c_int = 2; // 4:2:0 chroma subsampling (sweet spot: sharp text, low bandwidth)
pub const TJFLAG_FASTDCT: c_int = 2048; // Fast integer DCT (compatible with all CPUs, zero AVX2 requirement)
pub const TJFLAG_NOREALLOC: c_int = 1024; // Zero-allocation in-place compression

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
    pub fn new() -> Result<Self> {
        let handle = unsafe { tjInitCompress() };
        if handle.is_null() {
            return Err(anyhow!("Failed to initialize TurboJPEG compressor"));
        }
        // Pre-allocate buffer for up to 1080p to eliminate per-frame heap allocations
        let max_size = unsafe { tjBufSize(1920, 1080, TJSAMP_420) } as usize;
        let buffer = vec![0u8; max_size.max(1024 * 1024)];
        Ok(Self { handle, buffer })
    }

    pub fn compress_bgrx(
        &mut self,
        src: &[u8],
        width: u16,
        height: u16,
        quality: u8,
    ) -> Result<Bytes> {
        let needed_size = unsafe { tjBufSize(width as c_int, height as c_int, TJSAMP_420) } as usize;
        if self.buffer.len() < needed_size {
            self.buffer.resize(needed_size, 0);
        }

        let mut jpeg_buf: *mut c_uchar = self.buffer.as_mut_ptr();
        let mut jpeg_size: c_ulong = self.buffer.len() as c_ulong;

        let ret = unsafe {
            tjCompress2(
                self.handle,
                src.as_ptr(),
                width as c_int,
                0,
                height as c_int,
                TJPF_BGRX,
                &mut jpeg_buf,
                &mut jpeg_size,
                TJSAMP_420,
                quality as c_int,
                TJFLAG_FASTDCT | TJFLAG_NOREALLOC,
            )
        };

        if ret != 0 {
            return Err(anyhow!("TurboJPEG compression failed (code {})", ret));
        }

        Ok(Bytes::copy_from_slice(&self.buffer[..jpeg_size as usize]))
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

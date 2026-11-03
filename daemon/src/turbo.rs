use anyhow::{anyhow, Result};
use std::os::raw::{c_int, c_uchar, c_ulong, c_void};
use std::ptr;

pub const TJPF_RGB: c_int = 0;
pub const TJPF_BGRX: c_int = 3;
pub const TJSAMP_420: c_int = 2; // 4:2:0 subsampling (efficient & low bandwidth)
pub const TJFLAG_FASTDCT: c_int = 2048; // Fast integer DCT (compatible with all CPUs, no AVX2 requirement)

extern "C" {
    fn tjInitCompress() -> *mut c_void;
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
    fn tjFree(buffer: *mut c_uchar);
    fn tjDestroy(handle: *mut c_void) -> c_int;
}

pub struct TurboJpegCompressor {
    handle: *mut c_void,
}

unsafe impl Send for TurboJpegCompressor {}

impl TurboJpegCompressor {
    pub fn new() -> Result<Self> {
        let handle = unsafe { tjInitCompress() };
        if handle.is_null() {
            return Err(anyhow!("Failed to initialize TurboJPEG compressor"));
        }
        Ok(Self { handle })
    }

    pub fn compress_bgrx(
        &self,
        src: &[u8],
        width: u16,
        height: u16,
        quality: u8,
    ) -> Result<Vec<u8>> {
        self.compress_raw(src, width, height, TJPF_BGRX, 0, quality)
    }

    pub fn compress_rgb(
        &self,
        src: &[u8],
        width: u16,
        height: u16,
        quality: u8,
    ) -> Result<Vec<u8>> {
        self.compress_raw(src, width, height, TJPF_RGB, 0, quality)
    }

    fn compress_raw(
        &self,
        src: &[u8],
        width: u16,
        height: u16,
        pixel_format: c_int,
        pitch: c_int,
        quality: u8,
    ) -> Result<Vec<u8>> {
        let mut jpeg_buf: *mut c_uchar = ptr::null_mut();
        let mut jpeg_size: c_ulong = 0;

        let ret = unsafe {
            tjCompress2(
                self.handle,
                src.as_ptr(),
                width as c_int,
                pitch,
                height as c_int,
                pixel_format,
                &mut jpeg_buf,
                &mut jpeg_size,
                TJSAMP_420,
                quality as c_int,
                TJFLAG_FASTDCT,
            )
        };

        if ret != 0 || jpeg_buf.is_null() {
            return Err(anyhow!("TurboJPEG compression failed"));
        }

        let slice = unsafe { std::slice::from_raw_parts(jpeg_buf, jpeg_size as usize) };
        let result = slice.to_vec();

        unsafe {
            tjFree(jpeg_buf);
        }

        Ok(result)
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

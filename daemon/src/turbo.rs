use anyhow::{anyhow, Result};
use bytes::{BufMut, Bytes, BytesMut};
use std::os::raw::{c_int, c_uchar, c_ulong, c_void};

pub const TJPF_BGRX: c_int = 3;
pub const TJSAMP_444: c_int = 0;
pub const TJSAMP_420: c_int = 2;
pub const TJFLAG_NOREALLOC: c_int = 1024;
pub const TJFLAG_FASTDCT: c_int = 2048;
pub const TJFLAG_ACCURATEDCT: c_int = 4096;

pub const FRAME_MAGIC_HI: u8 = 0xFF;
pub const FRAME_MAGIC_LO: u8 = 0xFE;
pub const FLAG_KEYFRAME: u8 = 1 << 0;
pub const FLAG_MOTION: u8 = 1 << 1;

pub const CODEC_JPEG_420: u8 = 0;
pub const CODEC_JPEG_444: u8 = 1;
pub const CODEC_PNG_LOSSLESS: u8 = 2;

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

    /// Compresses a BGRX sub-rectangle directly into the reusable scratch buffer.
    #[allow(clippy::too_many_arguments)]
    pub fn compress_rect_raw(
        &mut self,
        src: &[u8],
        src_pitch_bytes: usize,
        w: u16,
        h: u16,
        quality: u8,
        subsamp: c_int,
        accurate_dct: bool,
    ) -> Result<&[u8]> {
        let needed_size = unsafe { tjBufSize(w as c_int, h as c_int, subsamp) } as usize;
        if self.buffer.len() < needed_size {
            self.buffer.resize(needed_size, 0);
        }

        let mut jpeg_buf: *mut c_uchar = self.buffer.as_mut_ptr();
        let mut jpeg_size: c_ulong = self.buffer.len() as c_ulong;
        let flags = if accurate_dct {
            TJFLAG_ACCURATEDCT | TJFLAG_NOREALLOC
        } else {
            TJFLAG_FASTDCT | TJFLAG_NOREALLOC
        };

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
                flags,
            )
        };

        if ret != 0 {
            return Err(anyhow!("TurboJPEG compression failed (code {})", ret));
        }

        Ok(&self.buffer[..jpeg_size as usize])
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

/// Encodes a BGRX rect into fast lossless 24-bit RGB PNG (using `Compression::Fast` + `FilterType::Sub`).
pub fn encode_png_bgrx(
    src: &[u8],
    pitch_bytes: usize,
    w: u16,
    h: u16,
    rgb_scratch: &mut Vec<u8>,
) -> Result<Vec<u8>> {
    let uw = w as usize;
    let uh = h as usize;
    let rgb_len = uw * uh * 3;
    rgb_scratch.resize(rgb_len, 0);

    for row in 0..uh {
        let src_off = row * pitch_bytes;
        let dst_off = row * uw * 3;
        if src_off + uw * 4 > src.len() {
            return Err(anyhow!("BGRX slice smaller than requested PNG rect"));
        }
        let srow = &src[src_off..src_off + uw * 4];
        let drow = &mut rgb_scratch[dst_off..dst_off + uw * 3];
        for (px, dst_px) in srow.chunks_exact(4).zip(drow.chunks_exact_mut(3)) {
            dst_px[0] = px[2];
            dst_px[1] = px[1];
            dst_px[2] = px[0];
        }
    }

    let mut out = Vec::with_capacity((rgb_len / 6).max(1024));
    {
        let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        enc.set_filter(png::FilterType::Sub);
        let mut writer = enc.write_header()?;
        writer.write_image_data(&rgb_scratch[..rgb_len])?;
        writer.finish()?;
    }
    Ok(out)
}

#[inline]
pub fn should_use_lossless_png(
    w: u16,
    h: u16,
    preset: u8,
    is_motion: bool,
    lag_penalty: u8,
) -> bool {
    if preset == 2 || lag_penalty > 0 {
        return false;
    }
    let area = (w as u32) * (h as u32);
    let max_area = if preset == 1 {
        240_000
    } else if is_motion {
        48_000
    } else {
        160_000
    };
    area > 0 && area <= max_area
}

/// Splits `[x, y, w, h]` into `<= parts` 16-pixel MCU-aligned horizontal strips covering exact `0..h`.
pub fn split_strips(x: u16, y: u16, w: u16, h: u16, parts: usize) -> Vec<(u16, u16, u16, u16)> {
    if h == 0 || w == 0 {
        return Vec::new();
    }
    let parts = parts.clamp(1, 8);
    if parts == 1 {
        return vec![(x, y, w, h)];
    }
    let strip_h = (((h as usize / parts) + 15) & !15).max(16) as u16;
    let mut out = Vec::with_capacity(parts);
    let mut cur_y = 0u16;
    while cur_y < h {
        let rem = h - cur_y;
        let sh = if cur_y.saturating_add(strip_h) >= h {
            rem
        } else {
            strip_h
        };
        out.push((x, y + cur_y, w, sh));
        cur_y += sh;
    }
    out
}

pub struct RectInput<'a> {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    pub bgrx: &'a [u8],
    pub pitch: usize,
    pub quality: u8,
    pub subsamp: c_int,
    pub accurate_dct: bool,
    pub try_lossless_png: bool,
}

struct EncodeTask<'a> {
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    src: &'a [u8],
    pitch: usize,
    quality: u8,
    subsamp: c_int,
    accurate_dct: bool,
    try_lossless_png: bool,
}

struct EncodedChunk {
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    codec: u8,
    data: Vec<u8>,
}

struct WorkerScratch {
    tj: TurboJpegCompressor,
    rgb: Vec<u8>,
}

pub struct EncoderPool {
    workers: Vec<WorkerScratch>,
}

impl EncoderPool {
    pub fn new(width: u16, height: u16) -> Result<Self> {
        let n = std::thread::available_parallelism()
            .map(|p| p.get())
            .unwrap_or(2)
            .clamp(2, 4);
        let mut workers = Vec::with_capacity(n);
        for _ in 0..n {
            workers.push(WorkerScratch {
                tj: TurboJpegCompressor::new(width, height)?,
                rgb: Vec::with_capacity(256 * 1024),
            });
        }
        Ok(Self { workers })
    }

    pub fn resize_hint(&mut self, width: u16, height: u16) -> Result<()> {
        let n = self.workers.len();
        self.workers.clear();
        for _ in 0..n {
            self.workers.push(WorkerScratch {
                tj: TurboJpegCompressor::new(width, height)?,
                rgb: Vec::with_capacity(256 * 1024),
            });
        }
        Ok(())
    }

    /// Encodes all rects in parallel (splitting large JPEG regions into MCU strips) into one atomic v2 packet.
    pub fn encode_frame(&mut self, frame_id: u32, flags: u8, rects: &[RectInput<'_>]) -> Result<Bytes> {
        let n_workers = self.workers.len().max(1);
        let mut tasks: Vec<EncodeTask<'_>> = Vec::with_capacity(rects.len() * 2);

        for r in rects {
            let area = (r.w as u32) * (r.h as u32);
            if !r.try_lossless_png && r.h >= 384 && area >= 300_000 {
                for (sx, sy, sw, sh) in split_strips(r.x, r.y, r.w, r.h, n_workers) {
                    let row_off = (sy - r.y) as usize * r.pitch;
                    tasks.push(EncodeTask {
                        x: sx,
                        y: sy,
                        w: sw,
                        h: sh,
                        src: &r.bgrx[row_off..],
                        pitch: r.pitch,
                        quality: r.quality,
                        subsamp: r.subsamp,
                        accurate_dct: r.accurate_dct,
                        try_lossless_png: false,
                    });
                }
            } else {
                tasks.push(EncodeTask {
                    x: r.x,
                    y: r.y,
                    w: r.w,
                    h: r.h,
                    src: r.bgrx,
                    pitch: r.pitch,
                    quality: r.quality,
                    subsamp: r.subsamp,
                    accurate_dct: r.accurate_dct,
                    try_lossless_png: r.try_lossless_png,
                });
            }
        }

        let encoded: Vec<EncodedChunk> = if tasks.len() <= 1 {
            let mut out = Vec::with_capacity(tasks.len());
            if let Some(t) = tasks.pop() {
                out.push(run_encode_task(&mut self.workers[0], t)?);
            }
            out
        } else {
            let use_workers = n_workers.min(tasks.len());
            let mut buckets: Vec<Vec<EncodeTask<'_>>> = (0..use_workers).map(|_| Vec::new()).collect();
            for (idx, task) in tasks.into_iter().enumerate() {
                buckets[idx % use_workers].push(task);
            }

            let worker_slice = &mut self.workers[..use_workers];
            let mut bucket_results: Vec<Result<Vec<EncodedChunk>>> = Vec::with_capacity(use_workers);
            std::thread::scope(|scope| {
                let mut handles = Vec::with_capacity(use_workers);
                for (worker, bucket) in worker_slice.iter_mut().zip(buckets.into_iter()) {
                    handles.push(scope.spawn(move || -> Result<Vec<EncodedChunk>> {
                        let mut out = Vec::with_capacity(bucket.len());
                        for t in bucket {
                            out.push(run_encode_task(worker, t)?);
                        }
                        Ok(out)
                    }));
                }
                for h in handles {
                    bucket_results.push(
                        h.join()
                            .map_err(|_| anyhow!("Encoder worker thread panicked"))?,
                    );
                }
                Ok::<(), anyhow::Error>(())
            })?;

            let mut all = Vec::new();
            for res in bucket_results {
                all.extend(res?);
            }
            all.sort_unstable_by_key(|c| (c.y, c.x));
            all
        };

        let chunk_count = encoded.len().min(u8::MAX as usize);
        let payload_bytes: usize = encoded.iter().take(chunk_count).map(|c| 13 + c.data.len()).sum();
        let mut pkt = BytesMut::with_capacity(8 + payload_bytes);
        pkt.put_u8(FRAME_MAGIC_HI);
        pkt.put_u8(FRAME_MAGIC_LO);
        pkt.put_u32(frame_id);
        pkt.put_u8(flags);
        pkt.put_u8(chunk_count as u8);

        for c in encoded.iter().take(chunk_count) {
            pkt.put_u16(c.x);
            pkt.put_u16(c.y);
            pkt.put_u16(c.w);
            pkt.put_u16(c.h);
            pkt.put_u8(c.codec);
            pkt.put_u32(c.data.len() as u32);
            pkt.extend_from_slice(&c.data);
        }

        Ok(pkt.freeze())
    }
}

fn run_encode_task(worker: &mut WorkerScratch, t: EncodeTask<'_>) -> Result<EncodedChunk> {
    if t.try_lossless_png {
        let rgb_len = (t.w as usize) * (t.h as usize) * 3;
        if let Ok(png_bytes) = encode_png_bgrx(t.src, t.pitch, t.w, t.h, &mut worker.rgb) {
            // Fall back to 4:4:4 JPEG only if PNG compresses poorly (photographic/video noise)
            if png_bytes.len() <= rgb_len / 2 {
                return Ok(EncodedChunk {
                    x: t.x,
                    y: t.y,
                    w: t.w,
                    h: t.h,
                    codec: CODEC_PNG_LOSSLESS,
                    data: png_bytes,
                });
            }
        }
        let jpg = worker.tj.compress_rect_raw(
            t.src,
            t.pitch,
            t.w,
            t.h,
            t.quality.max(88),
            TJSAMP_444,
            true,
        )?;
        return Ok(EncodedChunk {
            x: t.x,
            y: t.y,
            w: t.w,
            h: t.h,
            codec: CODEC_JPEG_444,
            data: jpg.to_vec(),
        });
    }

    let codec = if t.subsamp == TJSAMP_444 {
        CODEC_JPEG_444
    } else {
        CODEC_JPEG_420
    };
    let jpg = worker.tj.compress_rect_raw(
        t.src,
        t.pitch,
        t.w,
        t.h,
        t.quality,
        t.subsamp,
        t.accurate_dct,
    )?;
    Ok(EncodedChunk {
        x: t.x,
        y: t.y,
        w: t.w,
        h: t.h,
        codec,
        data: jpg.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_splitting_covers_full_height_without_gaps() {
        let strips = split_strips(16, 32, 1920, 1440, 4);
        assert_eq!(strips.len(), 4);
        let mut expected_y = 32u16;
        let mut total_h = 0u16;
        for &(x, y, w, h) in &strips {
            assert_eq!(x, 16);
            assert_eq!(w, 1920);
            assert_eq!(y, expected_y);
            assert!(h > 0);
            expected_y += h;
            total_h += h;
        }
        assert_eq!(total_h, 1440);
    }

    #[test]
    fn lossless_png_tile_produces_valid_signature() {
        let w = 64u16;
        let h = 48u16;
        let mut bgrx = vec![0u8; (w as usize) * (h as usize) * 4];
        for (i, px) in bgrx.chunks_exact_mut(4).enumerate() {
            px[0] = (i % 64) as u8;
            px[1] = 24;
            px[2] = 48;
            px[3] = 255;
        }
        let mut scratch = Vec::new();
        let png = encode_png_bgrx(&bgrx, (w as usize) * 4, w, h, &mut scratch).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(png.len() < (w as usize * h as usize * 3) / 2);
    }

    #[test]
    fn encoder_pool_emits_v2_header_for_multi_rect() {
        let mut pool = EncoderPool::new(128, 128).unwrap();
        let bgrx_a = vec![16u8; 64 * 64 * 4];
        let bgrx_b = vec![240u8; 48 * 32 * 4];
        let rects = [
            RectInput {
                x: 0,
                y: 0,
                w: 64,
                h: 64,
                bgrx: &bgrx_a,
                pitch: 64 * 4,
                quality: 88,
                subsamp: TJSAMP_444,
                accurate_dct: true,
                try_lossless_png: true,
            },
            RectInput {
                x: 80,
                y: 64,
                w: 48,
                h: 32,
                bgrx: &bgrx_b,
                pitch: 48 * 4,
                quality: 75,
                subsamp: TJSAMP_420,
                accurate_dct: false,
                try_lossless_png: false,
            },
        ];
        let pkt = pool.encode_frame(42, FLAG_KEYFRAME, &rects).unwrap();
        assert_eq!(pkt[0], FRAME_MAGIC_HI);
        assert_eq!(pkt[1], FRAME_MAGIC_LO);
        assert_eq!(u32::from_be_bytes([pkt[2], pkt[3], pkt[4], pkt[5]]), 42);
        assert_eq!(pkt[6], FLAG_KEYFRAME);
        assert_eq!(pkt[7], 2);
    }
}

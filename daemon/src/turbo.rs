use anyhow::{anyhow, Result};
use bytes::{BufMut, Bytes, BytesMut};
use std::os::raw::{c_int, c_uchar, c_ulong, c_void};
use std::sync::mpsc;
use std::thread::JoinHandle;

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

const MAX_RECT_PIXELS: usize = 64 * 1024 * 1024;

fn validate_bgrx_rect(src_len: usize, pitch_bytes: usize, w: u16, h: u16) -> Result<usize> {
    if w == 0 || h == 0 {
        return Err(anyhow!("Invalid frame dimensions {}x{}", w, h));
    }
    let uw = w as usize;
    let uh = h as usize;
    let pixels = uw
        .checked_mul(uh)
        .ok_or_else(|| anyhow!("Frame pixel count overflow ({}x{})", w, h))?;
    if pixels > MAX_RECT_PIXELS {
        return Err(anyhow!(
            "Frame dimensions {}x{} exceed maximum pixel limit",
            w,
            h
        ));
    }
    let row_bytes = uw
        .checked_mul(4)
        .ok_or_else(|| anyhow!("Frame row byte count overflow ({}px)", w))?;
    if pitch_bytes < row_bytes {
        return Err(anyhow!(
            "Source pitch {} smaller than row width {} bytes",
            pitch_bytes,
            row_bytes
        ));
    }
    if pitch_bytes > c_int::MAX as usize {
        return Err(anyhow!("Source pitch {} exceeds c_int::MAX", pitch_bytes));
    }
    let min_len = (uh - 1)
        .checked_mul(pitch_bytes)
        .and_then(|off| off.checked_add(row_bytes))
        .ok_or_else(|| anyhow!("Source buffer size overflow"))?;
    if src_len < min_len {
        return Err(anyhow!(
            "BGRX slice len {} smaller than required {} bytes",
            src_len,
            min_len
        ));
    }
    Ok(pixels)
}

fn checked_tj_buf_size(w: u16, h: u16, subsamp: c_int) -> Result<usize> {
    if w == 0 || h == 0 {
        return Err(anyhow!("Invalid TurboJPEG dimensions {}x{}", w, h));
    }
    let pixels = (w as usize)
        .checked_mul(h as usize)
        .ok_or_else(|| anyhow!("TurboJPEG pixel count overflow ({}x{})", w, h))?;
    if pixels > MAX_RECT_PIXELS {
        return Err(anyhow!(
            "TurboJPEG dimensions {}x{} exceed maximum pixel limit",
            w,
            h
        ));
    }
    let raw = unsafe { tjBufSize(w as c_int, h as c_int, subsamp) };
    if raw == 0 || raw == c_ulong::MAX {
        return Err(anyhow!(
            "tjBufSize rejected dimensions {}x{} (subsamp {})",
            w,
            h,
            subsamp
        ));
    }
    usize::try_from(raw).map_err(|_| anyhow!("tjBufSize result overflows usize"))
}

pub struct TurboJpegCompressor {
    handle: *mut c_void,
    buffer: Vec<u8>,
}

unsafe impl Send for TurboJpegCompressor {}

impl TurboJpegCompressor {
    pub fn new(width: u16, height: u16) -> Result<Self> {
        let max_size = checked_tj_buf_size(width, height, TJSAMP_444)?;
        let handle = unsafe { tjInitCompress() };
        if handle.is_null() {
            return Err(anyhow!("Failed to initialize TurboJPEG compressor"));
        }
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
        validate_bgrx_rect(src.len(), src_pitch_bytes, w, h)?;
        let needed_size = checked_tj_buf_size(w, h, subsamp)?;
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

        let out_len = usize::try_from(jpeg_size)
            .map_err(|_| anyhow!("TurboJPEG output size overflows usize"))?;
        if out_len > self.buffer.len() {
            return Err(anyhow!(
                "TurboJPEG output size {} exceeds buffer {}",
                out_len,
                self.buffer.len()
            ));
        }

        Ok(&self.buffer[..out_len])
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
    let pixels = validate_bgrx_rect(src.len(), pitch_bytes, w, h)?;
    let uw = w as usize;
    let uh = h as usize;
    let rgb_len = pixels
        .checked_mul(3)
        .ok_or_else(|| anyhow!("PNG RGB buffer size overflow"))?;
    rgb_scratch.resize(rgb_len, 0);

    let row_bytes = uw * 4;
    let dst_row_bytes = uw * 3;
    for row in 0..uh {
        let src_off = row * pitch_bytes;
        let dst_off = row * dst_row_bytes;
        let srow = &src[src_off..src_off + row_bytes];
        let drow = &mut rgb_scratch[dst_off..dst_off + dst_row_bytes];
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
    if preset == 2 || lag_penalty > 0 || is_motion {
        return false;
    }
    let area = (w as u32) * (h as u32);
    let max_area = if preset == 1 { 240_000 } else { 160_000 };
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

struct RawTask {
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    src_ptr: *const u8,
    src_len: usize,
    pitch: usize,
    quality: u8,
    subsamp: c_int,
    accurate_dct: bool,
    try_lossless_png: bool,
}

unsafe impl Send for RawTask {}

enum BgMsg {
    Run(Vec<RawTask>),
    Resize(u16, u16),
    Shutdown,
}

struct BgWorker {
    tx: mpsc::SyncSender<BgMsg>,
    rx: mpsc::Receiver<Result<Vec<EncodedChunk>>>,
    handle: Option<JoinHandle<()>>,
}

pub struct EncoderPool {
    main_worker: WorkerScratch,
    bg_workers: Vec<BgWorker>,
    last_workers: usize,
}

impl Drop for EncoderPool {
    fn drop(&mut self) {
        for w in &self.bg_workers {
            let _ = w.tx.send(BgMsg::Shutdown);
        }
        for w in &mut self.bg_workers {
            if let Some(h) = w.handle.take() {
                let _ = h.join();
            }
        }
    }
}

impl EncoderPool {
    pub fn new(width: u16, height: u16) -> Result<Self> {
        let n = std::thread::available_parallelism()
            .map(|p| p.get())
            .unwrap_or(2)
            .clamp(2, 4);
        let main_worker = WorkerScratch {
            tj: TurboJpegCompressor::new(width, height)?,
            rgb: Vec::with_capacity(256 * 1024),
        };
        let mut bg_workers = Vec::with_capacity(n.saturating_sub(1));
        for i in 1..n {
            let (cmd_tx, cmd_rx) = mpsc::sync_channel::<BgMsg>(1);
            let (res_tx, res_rx) = mpsc::sync_channel::<Result<Vec<EncodedChunk>>>(1);
            let handle = std::thread::Builder::new()
                .name(format!("rustx-enc-{}", i))
                .spawn(move || {
                    let mut scratch = match TurboJpegCompressor::new(width, height) {
                        Ok(tj) => {
                            let _ = res_tx.send(Ok(Vec::new()));
                            WorkerScratch {
                                tj,
                                rgb: Vec::with_capacity(256 * 1024),
                            }
                        }
                        Err(e) => {
                            let _ = res_tx.send(Err(e));
                            return;
                        }
                    };
                    while let Ok(msg) = cmd_rx.recv() {
                        match msg {
                            BgMsg::Run(raw_tasks) => {
                                let mut out = Vec::with_capacity(raw_tasks.len());
                                let mut err_res = None;
                                for rt in raw_tasks {
                                    let src = unsafe { std::slice::from_raw_parts(rt.src_ptr, rt.src_len) };
                                    let task = EncodeTask {
                                        x: rt.x,
                                        y: rt.y,
                                        w: rt.w,
                                        h: rt.h,
                                        src,
                                        pitch: rt.pitch,
                                        quality: rt.quality,
                                        subsamp: rt.subsamp,
                                        accurate_dct: rt.accurate_dct,
                                        try_lossless_png: rt.try_lossless_png,
                                    };
                                    match run_encode_task(&mut scratch, task) {
                                        Ok(c) => out.push(c),
                                        Err(e) => {
                                            err_res = Some(Err(e));
                                            break;
                                        }
                                    }
                                }
                                let _ = res_tx.send(err_res.unwrap_or(Ok(out)));
                            }
                            BgMsg::Resize(w, h) => {
                                match TurboJpegCompressor::new(w, h) {
                                    Ok(tj) => {
                                        scratch.tj = tj;
                                        let _ = res_tx.send(Ok(Vec::new()));
                                    }
                                    Err(e) => {
                                        let _ = res_tx.send(Err(e));
                                    }
                                }
                            }
                            BgMsg::Shutdown => break,
                        }
                    }
                })
                .map_err(|e| anyhow!("Failed to spawn encoder worker: {}", e))?;

            bg_workers.push(BgWorker {
                tx: cmd_tx,
                rx: res_rx,
                handle: Some(handle),
            });
        }

        for w in &bg_workers {
            match w.rx.recv() {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => return Err(e),
                Err(_) => return Err(anyhow!("Encoder worker terminated during initialization")),
            }
        }

        Ok(Self {
            main_worker,
            bg_workers,
            last_workers: 1,
        })
    }

    pub fn last_workers_used(&self) -> usize {
        self.last_workers
    }

    pub fn resize_hint(&mut self, width: u16, height: u16) -> Result<()> {
        self.main_worker.tj = TurboJpegCompressor::new(width, height)?;
        for w in &self.bg_workers {
            w.tx
                .send(BgMsg::Resize(width, height))
                .map_err(|_| anyhow!("Encoder worker channel closed on resize"))?;
        }
        for w in &self.bg_workers {
            match w.rx.recv() {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => return Err(e),
                Err(_) => return Err(anyhow!("Encoder worker terminated during resize")),
            }
        }
        Ok(())
    }

    /// Encodes all rects in parallel (using persistent workers & MCU strips) into one atomic v2 packet.
    pub fn encode_frame(&mut self, frame_id: u32, flags: u8, rects: &[RectInput<'_>]) -> Result<Bytes> {
        let n_workers = 1 + self.bg_workers.len();
        let mut tasks: Vec<EncodeTask<'_>> = Vec::with_capacity(rects.len() * 2);

        for r in rects {
            let area = (r.w as u32) * (r.h as u32);
            if !r.try_lossless_png && r.h >= 384 && area >= 360_000 {
                for (sx, sy, sw, sh) in split_strips(r.x, r.y, r.w, r.h, n_workers) {
                    let row_off = ((sy - r.y) as usize)
                        .checked_mul(r.pitch)
                        .filter(|&off| off <= r.bgrx.len())
                        .ok_or_else(|| anyhow!("Strip row offset out of bounds"))?;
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

        let encoded: Vec<EncodedChunk> = if tasks.len() <= 1 || self.bg_workers.is_empty() {
            self.last_workers = 1;
            let mut out = Vec::with_capacity(tasks.len());
            for t in tasks {
                out.push(run_encode_task(&mut self.main_worker, t)?);
            }
            out
        } else {
            let use_workers = n_workers.min(tasks.len());
            self.last_workers = use_workers;
            let mut buckets: Vec<Vec<EncodeTask<'_>>> = (0..use_workers).map(|_| Vec::new()).collect();
            for (idx, task) in tasks.into_iter().enumerate() {
                buckets[idx % use_workers].push(task);
            }

            let mut bucket_iter = buckets.into_iter();
            let main_bucket = bucket_iter.next().unwrap_or_default();

            let mut dispatched = 0usize;
            let mut send_err: Option<anyhow::Error> = None;
            for (w_idx, bucket) in bucket_iter.enumerate() {
                let raw_bucket: Vec<RawTask> = bucket
                    .into_iter()
                    .map(|t| RawTask {
                        x: t.x,
                        y: t.y,
                        w: t.w,
                        h: t.h,
                        src_ptr: t.src.as_ptr(),
                        src_len: t.src.len(),
                        pitch: t.pitch,
                        quality: t.quality,
                        subsamp: t.subsamp,
                        accurate_dct: t.accurate_dct,
                        try_lossless_png: t.try_lossless_png,
                    })
                    .collect();
                if self.bg_workers[w_idx].tx.send(BgMsg::Run(raw_bucket)).is_err() {
                    send_err = Some(anyhow!("Encoder worker {} channel closed", w_idx + 1));
                    break;
                }
                dispatched += 1;
            }

            let main_res = if send_err.is_none() {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<Vec<EncodedChunk>> {
                    let mut out = Vec::with_capacity(main_bucket.len());
                    for t in main_bucket {
                        out.push(run_encode_task(&mut self.main_worker, t)?);
                    }
                    Ok(out)
                }))
            } else {
                Ok(Ok(Vec::new()))
            };

            let mut all = Vec::new();
            let mut first_err = send_err;
            for w_idx in 0..dispatched {
                match self.bg_workers[w_idx].rx.recv() {
                    Ok(Ok(chunks)) => {
                        if first_err.is_none() {
                            all.extend(chunks);
                        }
                    }
                    Ok(Err(e)) => {
                        if first_err.is_none() {
                            first_err = Some(e);
                        }
                    }
                    Err(_) => {
                        if first_err.is_none() {
                            first_err = Some(anyhow!("Encoder worker {} terminated", w_idx + 1));
                        }
                    }
                }
            }

            match main_res {
                Ok(Ok(chunks)) => {
                    if let Some(e) = first_err {
                        return Err(e);
                    }
                    all.extend(chunks);
                }
                Ok(Err(e)) => return Err(first_err.unwrap_or(e)),
                Err(payload) => std::panic::resume_unwind(payload),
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
        let rgb_len = (t.w as usize)
            .checked_mul(t.h as usize)
            .and_then(|p| p.checked_mul(3))
            .ok_or_else(|| anyhow!("PNG RGB buffer size overflow"))?;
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
            t.quality,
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

    #[test]
    fn encoder_pool_persistent_strips_and_resize() {
        let mut pool = EncoderPool::new(1024, 512).unwrap();
        let bgrx = vec![42u8; 1024 * 512 * 4];
        let rects = [RectInput {
            x: 0,
            y: 0,
            w: 1024,
            h: 512,
            bgrx: &bgrx,
            pitch: 1024 * 4,
            quality: 75,
            subsamp: TJSAMP_420,
            accurate_dct: false,
            try_lossless_png: false,
        }];
        let pkt = pool.encode_frame(7, FLAG_MOTION, &rects).unwrap();
        assert_eq!(pkt[0], FRAME_MAGIC_HI);
        assert_eq!(pkt[1], FRAME_MAGIC_LO);
        assert_eq!(pkt[6], FLAG_MOTION);
        assert!(pkt[7] >= 2);
        assert!(pool.last_workers_used() >= 2);
        pool.resize_hint(1280, 720).unwrap();
        let pkt2 = pool.encode_frame(8, 0, &rects).unwrap();
        assert_eq!(u32::from_be_bytes([pkt2[2], pkt2[3], pkt2[4], pkt2[5]]), 8);
    }

    #[test]
    fn lossless_png_disabled_during_motion() {
        assert!(!should_use_lossless_png(200, 200, 0, true, 0));
        assert!(!should_use_lossless_png(200, 200, 1, true, 0));
        assert!(should_use_lossless_png(200, 200, 0, false, 0));
    }

    #[test]
    fn bgrx_rect_validation_rejects_invalid_geometry_and_short_buffers() {
        assert!(validate_bgrx_rect(1024, 64, 0, 16).is_err());
        assert!(validate_bgrx_rect(1024, 64, 16, 0).is_err());
        // Pitch narrower than width * 4
        assert!(validate_bgrx_rect(4096, 60, 16, 16).is_err());
        // Pitch exceeds c_int::MAX
        assert!(validate_bgrx_rect(usize::MAX, (c_int::MAX as usize) + 1, 16, 16).is_err());
        // Last row only needs w * 4 bytes, not full pitch.
        let min_ok = 3 * 128 + 16 * 4;
        assert!(validate_bgrx_rect(min_ok, 128, 16, 4).is_ok());
        assert!(validate_bgrx_rect(min_ok - 1, 128, 16, 4).is_err());
        // Oversized dimensions exceed pixel budget
        assert!(validate_bgrx_rect(usize::MAX, 65535 * 4, 65535, 65535).is_err());
    }

    #[test]
    fn tj_buf_size_validation_rejects_zero_and_oversized_dimensions() {
        assert!(checked_tj_buf_size(0, 64, TJSAMP_444).is_err());
        assert!(checked_tj_buf_size(64, 0, TJSAMP_444).is_err());
        assert!(checked_tj_buf_size(u16::MAX, u16::MAX, TJSAMP_444).is_err());
        assert!(TurboJpegCompressor::new(0, 64).is_err());
        assert!(checked_tj_buf_size(128, 128, TJSAMP_444).unwrap() > 0);
    }
}

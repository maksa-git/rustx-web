use anyhow::{anyhow, Result};
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::broadcast;
use tracing::{info, warn};

pub struct H264EncoderStream {
    running: Arc<AtomicBool>,
}

impl H264EncoderStream {
    pub fn start(
        target_display: String,
        width: u16,
        height: u16,
        fps: u64,
        frame_tx: broadcast::Sender<Arc<Vec<u8>>>,
    ) -> Result<Self> {
        let running = Arc::new(AtomicBool::new(true));
        let running_clone = running.clone();

        std::thread::spawn(move || {
            while running_clone.load(Ordering::Relaxed) {
                info!("Starting H.264 stream for display {}...", target_display);
                if let Err(e) = Self::run_pipeline(&target_display, width, height, fps, &frame_tx, &running_clone) {
                    warn!("H.264 stream ended: {}. Restarting in 1s...", e);
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            }
        });

        Ok(Self { running })
    }

    fn test_vaapi() -> bool {
        let res = Command::new("ffmpeg")
            .env("LIBVA_DRIVER_NAME", "radeonsi")
            .arg("-hide_banner")
            .arg("-loglevel")
            .arg("quiet")
            .arg("-f")
            .arg("lavfi")
            .arg("-i")
            .arg("nullsrc=size=64x64:rate=30")
            .arg("-vaapi_device")
            .arg("/dev/dri/renderD128")
            .arg("-vf")
            .arg("format=nv12,hwupload")
            .arg("-c:v")
            .arg("h264_vaapi")
            .arg("-frames:v")
            .arg("1")
            .arg("-f")
            .arg("null")
            .arg("-")
            .status();

        match res {
            Ok(s) => s.success(),
            Err(_) => false,
        }
    }

    fn run_pipeline(
        display: &str,
        width: u16,
        height: u16,
        fps: u64,
        frame_tx: &broadcast::Sender<Arc<Vec<u8>>>,
        running: &Arc<AtomicBool>,
    ) -> Result<()> {
        let vaapi_working = Self::test_vaapi();
        let mut cmd = Command::new("ffmpeg");

        cmd.env("DISPLAY", display)
            .env("LIBVA_DRIVER_NAME", "radeonsi") // Optimized for AMD Vega
            .env("DRI_PRIME", "1")
            .arg("-hide_banner")
            .arg("-loglevel")
            .arg("error")
            .arg("-f")
            .arg("x11grab")
            .arg("-draw_mouse")
            .arg("1")
            .arg("-video_size")
            .arg(format!("{}x{}", width, height))
            .arg("-framerate")
            .arg(fps.to_string())
            .arg("-i")
            .arg(display); // Use standard :0

        if vaapi_working {
            info!("AMD Vega Hardware VA-API GPU encoding ACTIVE on /dev/dri/renderD128");
            cmd.arg("-vaapi_device")
                .arg("/dev/dri/renderD128")
                .arg("-vf")
                .arg("format=nv12,hwupload")
                .arg("-c:v")
                .arg("h264_vaapi")
                .arg("-profile:v")
                .arg("578") // Constrained Baseline (maximum compatibility with WebCodecs)
                .arg("-b:v")
                .arg("10M")
                .arg("-maxrate")
                .arg("14M")
                .arg("-bufsize")
                .arg("2M")
                .arg("-g")
                .arg(fps.to_string())
                .arg("-bf")
                .arg("0")
                .arg("-aud")
                .arg("1") // Emit Access Unit Delimiters
                .arg("-flags")
                .arg("+low_delay");
        } else {
            warn!("VA-API node not accessible (check LXC /dev/dri permissions). Using CPU ultrafast H.264 encoding");
            cmd.arg("-c:v")
                .arg("libx264")
                .arg("-preset")
                .arg("ultrafast")
                .arg("-tune")
                .arg("zerolatency")
                .arg("-profile:v")
                .arg("baseline")
                .arg("-b:v")
                .arg("8M")
                .arg("-maxrate")
                .arg("12M")
                .arg("-bufsize")
                .arg("1M")
                .arg("-g")
                .arg(fps.to_string())
                .arg("-bf")
                .arg("0")
                .arg("-aud")
                .arg("1");
        }

        cmd.arg("-f").arg("h264").arg("pipe:1");
        cmd.stdout(Stdio::piped()).stderr(Stdio::inherit());

        let mut child: Child = cmd.spawn()?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("Failed to capture ffmpeg stdout"))?;

        let mut buffer = [0u8; 32768];
        let mut accumulator = Vec::with_capacity(262144);

        while running.load(Ordering::Relaxed) {
            let bytes_read = match stdout.read(&mut buffer) {
                Ok(0) => break, // EOF
                Ok(n) => n,
                Err(e) => return Err(anyhow!("Read error: {}", e)),
            };

            accumulator.extend_from_slice(&buffer[..bytes_read]);

            // Split stream on AUD (Access Unit Delimiter: 0x00 0x00 0x00 0x01 0x09 or 0x00 0x00 0x01 0x09)
            while let Some(next_frame_idx) = find_next_aud(&accumulator) {
                let frame = accumulator.drain(..next_frame_idx).collect::<Vec<u8>>();
                if frame.len() > 5 {
                    let is_keyframe = contains_keyframe(&frame);
                    let mut payload = Vec::with_capacity(frame.len() + 1);
                    payload.push(if is_keyframe { 0x01 } else { 0x02 });
                    payload.extend_from_slice(&frame);

                    let _ = frame_tx.send(Arc::new(payload));
                }
            }
        }

        let _ = child.kill();
        let _ = child.wait();
        Ok(())
    }
}

// Find next Access Unit Delimiter past the first 4 bytes
fn find_next_aud(buf: &[u8]) -> Option<usize> {
    if buf.len() < 10 {
        return None;
    }
    for i in 4..(buf.len() - 4) {
        if buf[i] == 0 && buf[i + 1] == 0 {
            if buf[i + 2] == 1 && buf[i + 3] == 9 {
                return Some(i);
            }
            if buf[i + 2] == 0 && buf.len() > i + 4 && buf[i + 3] == 1 && buf[i + 4] == 9 {
                return Some(i);
            }
        }
    }
    None
}

// Checks if access unit contains an IDR slice (type 5) or SPS (type 7)
fn contains_keyframe(frame: &[u8]) -> bool {
    let mut i = 0;
    while i + 4 < frame.len() {
        if frame[i] == 0 && frame[i + 1] == 0 {
            let nal_idx = if frame[i + 2] == 1 {
                i + 3
            } else if frame[i + 2] == 0 && frame[i + 3] == 1 {
                i + 4
            } else {
                0
            };

            if nal_idx > 0 && nal_idx < frame.len() {
                let nal_type = frame[nal_idx] & 0x1f;
                if nal_type == 5 || nal_type == 7 {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

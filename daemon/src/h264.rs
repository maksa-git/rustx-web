use anyhow::{anyhow, Result};
use std::io::Read;
use std::path::Path;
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
                info!("Starting H.264 encoder pipeline on display {}...", target_display);
                match Self::run_pipeline(&target_display, width, height, fps, &frame_tx, &running_clone) {
                    Ok(_) => {}
                    Err(e) => {
                        warn!("Encoder pipeline error: {}. Restarting in 2s...", e);
                        std::thread::sleep(std::time::Duration::from_secs(2));
                    }
                }
            }
        });

        Ok(Self { running })
    }

    fn run_pipeline(
        display: &str,
        width: u16,
        height: u16,
        fps: u64,
        frame_tx: &broadcast::Sender<Arc<Vec<u8>>>,
        running: &Arc<AtomicBool>,
    ) -> Result<()> {
        let has_vaapi = Path::new("/dev/dri/renderD128").exists()
            && std::fs::metadata("/dev/dri/renderD128")
                .map(|m| !m.permissions().readonly())
                .unwrap_or(false);

        let mut cmd = Command::new("ffmpeg");
        cmd.arg("-hide_banner")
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
            .arg(format!("{}.0", display));

        if has_vaapi {
            info!("Enabling VA-API Hardware GPU encoding on /dev/dri/renderD128 (AMD/Intel)");
            cmd.arg("-vaapi_device")
                .arg("/dev/dri/renderD128")
                .arg("-vf")
                .arg("format=nv12,hwupload")
                .arg("-c:v")
                .arg("h264_vaapi")
                .arg("-profile:v")
                .arg("high")
                .arg("-b:v")
                .arg("12M")
                .arg("-maxrate")
                .arg("16M")
                .arg("-bufsize")
                .arg("2M")
                .arg("-g")
                .arg(fps.to_string())
                .arg("-bf")
                .arg("0")
                .arg("-flags")
                .arg("+low_delay")
                .arg("-tune")
                .arg("zerolatency");
        } else {
            info!("VA-API node not accessible. Using CPU ultrafast H.264 encoding");
            cmd.arg("-c:v")
                .arg("libx264")
                .arg("-preset")
                .arg("ultrafast")
                .arg("-tune")
                .arg("zerolatency")
                .arg("-b:v")
                .arg("8M")
                .arg("-maxrate")
                .arg("12M")
                .arg("-bufsize")
                .arg("1M")
                .arg("-g")
                .arg(fps.to_string())
                .arg("-bf")
                .arg("0");
        }

        cmd.arg("-f").arg("h264").arg("pipe:1");
        cmd.stdout(Stdio::piped()).stderr(Stdio::inherit());

        let mut child: Child = cmd.spawn()?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("Failed to capture ffmpeg stdout"))?;

        let mut buffer = [0u8; 65536];
        let mut accumulator = Vec::with_capacity(131072);

        while running.load(Ordering::Relaxed) {
            let bytes_read = match stdout.read(&mut buffer) {
                Ok(0) => break, // EOF
                Ok(n) => n,
                Err(e) => return Err(anyhow!("Read error: {}", e)),
            };

            accumulator.extend_from_slice(&buffer[..bytes_read]);

            // Scan for Annex-B NAL unit boundaries (0x00 0x00 0x00 0x01 or 0x00 0x00 0x01)
            while let Some(pos) = find_nal_end(&accumulator) {
                let frame = accumulator.drain(..pos).collect::<Vec<u8>>();
                if !frame.is_empty() {
                    let is_keyframe = is_idr_frame(&frame);
                    let mut payload = Vec::with_capacity(frame.len() + 1);
                    // 0x01 for Keyframe / SPS / PPS, 0x02 for Delta frame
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

// Find boundary of next NAL unit in stream
fn find_nal_end(buf: &[u8]) -> Option<usize> {
    if buf.len() < 8 {
        return None;
    }
    // Look past the first start code
    for i in 4..(buf.len() - 3) {
        if buf[i] == 0 && buf[i + 1] == 0 {
            if buf[i + 2] == 1 {
                return Some(i);
            }
            if buf[i + 2] == 0 && buf.len() > i + 3 && buf[i + 3] == 1 {
                return Some(i);
            }
        }
    }
    None
}

// Check if NAL unit contains an IDR slice (type 5) or SPS (type 7)
fn is_idr_frame(frame: &[u8]) -> bool {
    let mut i = 0;
    while i + 4 < frame.len() {
        if frame[i] == 0 && frame[i + 1] == 0 && frame[i + 2] == 1 {
            let nal_type = frame[i + 3] & 0x1f;
            if nal_type == 5 || nal_type == 7 || nal_type == 8 {
                return true;
            }
        } else if frame[i] == 0 && frame[i + 1] == 0 && frame[i + 2] == 0 && frame[i + 3] == 1 {
            let nal_type = frame[i + 4] & 0x1f;
            if nal_type == 5 || nal_type == 7 || nal_type == 8 {
                return true;
            }
        }
        i += 1;
    }
    false
}

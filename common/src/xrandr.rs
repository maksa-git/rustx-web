use std::process::Command;

fn xrandr_cmd(display: Option<&str>) -> Command {
    let mut cmd = Command::new("xrandr");
    if let Some(d) = display {
        cmd.env("DISPLAY", d);
    }
    cmd
}

/// Returns true if an XRandR output supports live resizing up to at least 3840x2160.
pub fn has_live_xrandr(display: Option<&str>) -> bool {
    let Ok(out) = xrandr_cmd(display).arg("-q").output() else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut has_virtual_3840 = false;
    let mut non_xvfb_output = false;
    for line in stdout.lines() {
        if let Some((_, rest)) = line.split_once("maximum ") {
            let mut nums = rest
                .split(|c: char| !c.is_ascii_digit())
                .filter(|s| !s.is_empty())
                .filter_map(|s| s.parse::<u32>().ok());
            if let (Some(mw), Some(mh)) = (nums.next(), nums.next()) {
                if mw >= 3840 && mh >= 2160 {
                    has_virtual_3840 = true;
                }
            }
        } else if let Some((out_name, _)) = line.split_once(" connected") {
            if out_name.trim() != "screen" {
                non_xvfb_output = true;
            }
        }
    }
    has_virtual_3840 && non_xvfb_output
}

/// Switches XRandR mode live, creating a CVT-RB modeline when no matching preset exists.
pub fn apply_mode(display: Option<&str>, req_w: u32, req_h: u32) -> Result<(), String> {
    let w = req_w.clamp(800, 3840) & !1;
    let h = req_h.clamp(600, 2160) & !1;

    let query = xrandr_cmd(display)
        .arg("-q")
        .output()
        .map_err(|e| format!("xrandr failed: {}", e))?;
    if !query.status.success() {
        return Err("xrandr query failed".to_string());
    }

    let stdout = String::from_utf8_lossy(&query.stdout);
    let mut output_name: Option<String> = None;
    let mut exact_mode: Option<String> = None;
    let wanted_std = format!("{}x{}", w, h);
    let wanted_custom = format!("rustx_{}x{}", w, h);

    for line in stdout.lines() {
        if let Some((name, rest)) = line.split_once(" connected") {
            if output_name.is_none() || rest.contains("primary") {
                output_name = Some(name.trim().to_string());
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
        let h_total = w + 160;
        let h_sync_start = w + 48;
        let h_sync_end = h_sync_start + 32;
        let v_blank = ((h as f64) * 0.032).round().max(18.0) as u32;
        let v_total = h + v_blank;
        let v_sync_start = h + 3;
        let v_sync_end = v_sync_start + 6;
        let pclk_60 = (h_total as f64) * (v_total as f64) * 60.0 / 1_000_000.0;
        // Keep pixel clock <= 290 MHz so dummy_drv's 300 MHz limit accepts 4K modes.
        let pclk_mhz = if pclk_60 > 290.0 {
            (h_total as f64) * (v_total as f64) * 30.0 / 1_000_000.0
        } else {
            pclk_60
        };

        let newmode = xrandr_cmd(display)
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
            .output()
            .map_err(|e| format!("xrandr newmode failed: {}", e))?;
        if !newmode.status.success() {
            let err = String::from_utf8_lossy(&newmode.stderr);
            if !err.contains("already exists") {
                return Err(format!("xrandr --newmode failed: {}", err.trim()));
            }
        }
        let addmode = xrandr_cmd(display)
            .args(["--addmode", &out, &wanted_custom])
            .output()
            .map_err(|e| format!("xrandr addmode failed: {}", e))?;
        if !addmode.status.success() {
            let err = String::from_utf8_lossy(&addmode.stderr);
            return Err(format!("xrandr --addmode failed: {}", err.trim()));
        }
        wanted_custom
    };

    let set = xrandr_cmd(display)
        .args(["--output", &out, "--mode", &mode_to_set])
        .output()
        .map_err(|e| format!("xrandr set failed: {}", e))?;
    if !set.status.success() {
        let err = String::from_utf8_lossy(&set.stderr);
        return Err(format!("xrandr --output {} --mode {} failed: {}", out, mode_to_set, err.trim()));
    }
    Ok(())
}

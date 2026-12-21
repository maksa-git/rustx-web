use std::process::Command;

fn xrandr_cmd(display: Option<&str>) -> Command {
    let mut cmd = Command::new("xrandr");
    cmd.env("LC_ALL", "C");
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

/// Computes CVT-RB timing parameters `(h_sync_start, h_sync_end, h_total, v_sync_start, v_sync_end, v_total, pclk_mhz)`
/// capped at 290 MHz so Xorg `dummy_drv` accepts high-res modes cleanly.
pub fn cvt_rb_timings(w: u32, h: u32) -> (u32, u32, u32, u32, u32, u32, f64) {
    let h_total = w + 160;
    let h_sync_start = w + 48;
    let h_sync_end = h_sync_start + 32;
    let v_blank = ((h as f64) * 0.032).round().max(18.0) as u32;
    let v_total = h + v_blank;
    let v_sync_start = h + 3;
    let v_sync_end = v_sync_start + 6;
    let pclk_60 = (h_total as f64) * (v_total as f64) * 60.0 / 1_000_000.0;
    let pclk_mhz = if pclk_60 > 290.0 {
        (h_total as f64) * (v_total as f64) * 30.0 / 1_000_000.0
    } else {
        pclk_60
    };
    (
        h_sync_start,
        h_sync_end,
        h_total,
        v_sync_start,
        v_sync_end,
        v_total,
        pclk_mhz,
    )
}

// A mode listed under a secondary or disconnected output need not be usable
// on the primary output.
fn output_mode<'a>(
    query: &'a str,
    standard: &str,
    custom: &str,
) -> Option<(&'a str, Option<&'a str>)> {
    let mut selected = None;
    let mut active = false;
    for line in query.lines() {
        if line.starts_with(char::is_whitespace) {
            if active {
                if let Some(mode) = line.split_whitespace().next() {
                    if mode == standard || mode == custom {
                        if let Some((_, exact)) = &mut selected {
                            *exact = Some(mode);
                        }
                    }
                }
            }
            continue;
        }
        let mut words = line.split_whitespace();
        let name = words.next();
        active = words.next() == Some("connected")
            && (selected.is_none() || words.next() == Some("primary"));
        if active {
            selected = Some((name?, None));
        }
    }
    selected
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
    let wanted_std = format!("{}x{}", w, h);
    let wanted_custom = format!("rustx_{}x{}", w, h);

    let (out, exact_mode) =
        output_mode(&stdout, &wanted_std, &wanted_custom).ok_or("No connected XRandR output")?;
    let mode_to_set = if let Some(m) = exact_mode {
        m
    } else {
        let (h_sync_start, h_sync_end, h_total, v_sync_start, v_sync_end, v_total, pclk_mhz) =
            cvt_rb_timings(w, h);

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
            .args(["--addmode", out, &wanted_custom])
            .output()
            .map_err(|e| format!("xrandr addmode failed: {}", e))?;
        if !addmode.status.success() {
            let err = String::from_utf8_lossy(&addmode.stderr);
            return Err(format!("xrandr --addmode failed: {}", err.trim()));
        }
        &wanted_custom
    };

    let set = xrandr_cmd(display)
        .args(["--output", out, "--mode", mode_to_set])
        .output()
        .map_err(|e| format!("xrandr set failed: {}", e))?;
    if !set.status.success() {
        let err = String::from_utf8_lossy(&set.stderr);
        return Err(format!(
            "xrandr --output {} --mode {} failed: {}",
            out,
            mode_to_set,
            err.trim()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_belong_to_the_selected_output() {
        let query = "HDMI connected\n   800x600 60\nDP connected primary\n   rustx_1024x768 60\nVGA disconnected\n   800x600 60";
        assert_eq!(
            output_mode(query, "800x600", "rustx_800x600"),
            Some(("DP", None))
        );
        assert_eq!(
            output_mode(query, "1024x768", "rustx_1024x768"),
            Some(("DP", Some("rustx_1024x768")))
        );
        assert_eq!(
            output_mode("DP disconnected", "800x600", "rustx_800x600"),
            None
        );
    }

    #[test]
    fn cvt_rb_modelines_valid_and_within_dummy_cap() {
        let (hss, hse, ht, vss, vse, vt, clk) = cvt_rb_timings(1920, 1080);
        assert!(hss > 1920 && hse > hss && ht > hse);
        assert!(vss > 1080 && vse > vss && vt > vse);
        assert!(clk > 120.0 && clk < 160.0);

        let (qhss, _, qht, _, _, qvt, qclk) = cvt_rb_timings(2560, 1440);
        assert_eq!(qhss, 2608);
        assert_eq!(qht, 2720);
        assert!(qvt > 1440 && qclk <= 290.0);

        let (_, _, _, _, _, _, clk_4k) = cvt_rb_timings(3840, 2160);
        assert!(clk_4k <= 290.0);
    }
}

use rustx_common::{
    app::fmt_bytes,
    gfx::{FontCache, ScaledCanvas},
    theme::{adwaita, AccentPalette},
    ui::Rect,
};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

pub type History = VecDeque<(Instant, [f32; 2])>;

pub fn sample(history: &mut History, now: Instant, values: [f32; 2]) {
    history.push_back((now, values));
    // Allow twice the fastest automatic rate, including manual refreshes.
    while history.len() > 241
        || history
            .front()
            .is_some_and(|(time, _)| now.duration_since(*time) > Duration::from_secs(60))
    {
        history.pop_front();
    }
}

pub fn value(v: f32, percent: bool) -> String {
    if percent {
        format!("{v:.1}%")
    } else {
        format!("{}/s", fmt_bytes(v as u64))
    }
}

fn scale(history: &History, percent: bool) -> f32 {
    if percent {
        return 100.0;
    }
    let peak = history
        .iter()
        .flat_map(|(_, values)| *values)
        .fold(1024.0, f32::max);
    let unit = 1024_f32.powi((peak.log(1024.0).floor() as i32).min(4));
    let normalized = peak / unit;
    let decade = 10_f32.powf(normalized.log10().floor());
    [1., 2., 5., 10.]
        .into_iter()
        .find(|step| step * decade >= normalized)
        .unwrap_or(10.)
        * decade
        * unit
}

pub fn draw(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    rect: Rect,
    history: &History,
    labels: &[&str],
    colors: [u32; 2],
    smooth_last: Option<[f32; 2]>,
    pointer: Option<(i32, i32)>,
    a: AccentPalette,
) {
    let percent = labels.len() == 1;
    let max = scale(history, percent);
    let Rect {
        x,
        y,
        width,
        height,
    } = rect;
    if width < 4 || height < 4 {
        return;
    }
    let main_chart = pointer.is_some();
    let rad = if main_chart { adwaita::RADIUS_SM } else { adwaita::RADIUS_XS };
    let shade = if a.is_light() { 0x000000 } else { 0xFFFFFF };
    sc.fill_rounded_rect(x, y, width, height, rad, rustx_common::theme::state_layer(a.bg_base, shade, if a.is_light() { 4 } else { 7 }), 255);
    if main_chart {
        for quarter in 1..4 {
            sc.fill_rect(
                x + 1,
                y + (height - 1) * quarter / 4,
                (width - 2).max(0),
                1,
                shade,
                18,
            );
        }
        let top = if percent {
            "100%".into()
        } else {
            value(max, false)
        };
        let tw = sc.measure_text(fonts, &top, 10.0);
        sc.draw_text(fonts, &top, x + width - tw, y - 5, 10.0, a.text_secondary);
        let mut lx = x;
        for (&label, color) in labels.iter().zip(colors) {
            sc.fill_circle(lx + 4, y + height + 12, 3.0, color, 255);
            sc.draw_text(
                fonts,
                label,
                lx + 12,
                y + height + 16,
                10.0,
                a.text_secondary,
            );
            lx += sc.measure_text(fonts, label, 10.0) + 24;
        }
    }
    let Some(&(now, _)) = history.back() else {
        return;
    };
    let last_idx = history.len() - 1;
    let offset = |time| now.duration_since(time).as_secs_f32();
    let px =
        |time| x + 1 + ((1.0 - (offset(time) / 60.0).min(1.0)) * (width - 3).max(1) as f32).round() as i32;
    let series_points: Vec<Vec<_>> = (0..labels.len())
        .map(|series| {
            history
                .iter()
                .enumerate()
                .map(|(idx, (time, values))| {
                    let v = if idx == last_idx {
                        smooth_last.map_or(values[series], |s| s[series])
                    } else {
                        values[series]
                    };
                    (
                        px(*time),
                        y + 1
                            + ((1.0 - (v / max).clamp(0.0, 1.0)) * (height - 3).max(1) as f32)
                                as i32,
                    )
                })
                .collect()
        })
        .collect();
    let baseline = y + height - 2;
    for (points, (color, alpha)) in series_points
        .iter()
        .zip([(colors[0], 34), (colors[1], 22)])
    {
        for pair in points.windows(2) {
            let [(x0, y0), (x1, y1)] = [pair[0], pair[1]];
            for column in x0..x1 {
                let fraction = (column - x0) as f32 / (x1 - x0) as f32;
                let top = y0 + ((y1 - y0) as f32 * fraction).round() as i32;
                if baseline > top {
                    sc.fill_rect(column, top, 1, baseline - top, color, alpha);
                }
            }
        }
        if let Some(&(last_x, last_y)) = points.last() {
            if baseline > last_y {
                sc.fill_rect(last_x, last_y, 1, baseline - last_y, color, alpha);
            }
        }
    }
    for (points, color) in series_points.iter().zip(colors) {
        if let Some(&(first_x, first_y)) = points.first() {
            sc.fill_circle(first_x, first_y, 1.0, color, 255);
        }
        for pair in points.windows(2) {
            let [(x0, y0), (x1, y1)] = [pair[0], pair[1]];
            sc.draw_line(x0, y0, x1, y1, color, 255);
        }
    }
    if let Some((mx, my)) = pointer.filter(|&(mx, my)| rect.contains(mx, my)) {
        if let Some((time, values)) = history
            .iter()
            .min_by_key(|(time, _)| (px(*time) - mx).abs())
        {
            let sx = px(*time);
            sc.fill_rect(sx, y + 1, 1, (height - 2).max(0), a.text_secondary, 130);
            let mut readings = labels
                .iter()
                .zip(values)
                .map(|(label, v)| {
                    let reading = if percent {
                        format!("{v:.2}%")
                    } else {
                        value(*v, false)
                    };
                    format!("{label} {reading}")
                })
                .collect::<Vec<_>>();
            readings[0].push_str(&format!("  ·  -{:.1}s", offset(*time)));
            for text in &mut readings {
                *text = sc.truncate_text(fonts, text, 10.0, (width - 14).max(0));
            }
            let tw = readings
                .iter()
                .map(|text| sc.measure_text(fonts, text, 10.0))
                .max()
                .unwrap_or(0)
                + 14;
            let th = readings.len() as i32 * 13 + 6;
            let tx = (sx + 8).clamp(x + 2, (x + width - tw - 2).max(x + 2));
            let ty = (my - th - 4).clamp(y + 2, (y + height - th - 2).max(y + 2));
            sc.fill_rounded_rect(tx, ty, tw, th, adwaita::RADIUS_XS, a.surface_elevated, 245);
            sc.stroke_rounded_rect(tx, ty, tw, th, adwaita::RADIUS_XS, a.border_subtle, 210);
            for (i, text) in readings.iter().enumerate() {
                sc.draw_text(
                    fonts,
                    text,
                    tx + 7,
                    ty + 13 + i as i32 * 13,
                    10.0,
                    a.text_primary,
                );
            }
        }
    }
}

#[test]
fn history_uses_elapsed_time_instead_of_sample_count() {
    let start = Instant::now();
    let mut history = History::new();
    for half_second in 0..=130 {
        sample(
            &mut history,
            start + Duration::from_millis(half_second * 500),
            [14., 0.],
        );
    }
    assert_eq!(history.len(), 121);
    assert_eq!(history.front().unwrap().0, start + Duration::from_secs(5));
    assert_eq!(history.back().unwrap().0, start + Duration::from_secs(65));
    for _ in 0..1000 {
        sample(&mut history, start + Duration::from_secs(65), [0., 0.]);
    }
    assert_eq!(history.len(), 241);
}

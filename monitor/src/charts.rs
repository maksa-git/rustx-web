use rustx_common::{
    app::fmt_bytes,
    gfx::{FontCache, ScaledCanvas},
    theme::AccentPalette,
    ui::Rect,
};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

pub type History = VecDeque<(Instant, [f32; 2])>;

pub fn sample(history: &mut History, now: Instant, values: [f32; 2]) {
    history.push_back((now, values));
    history.retain(|(time, _)| now.duration_since(*time) <= Duration::from_secs(60));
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
    sc.fill_rounded_rect(x, y, width, height, 6, a.surface, 255);
    if pointer.is_some() {
        for quarter in 0..=4 {
            sc.fill_rect(
                x,
                y + (height - 1) * quarter / 4,
                width,
                1,
                a.border_hairline,
                115,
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
        for (&label, color) in labels.iter().zip([a.primary, a.tertiary]) {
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
    let offset = |time| now.duration_since(time).as_secs_f32();
    let px =
        |time| x + ((1.0 - (offset(time) / 60.0).min(1.0)) * (width - 1) as f32).round() as i32;
    for (series, color) in [a.primary, a.tertiary]
        .into_iter()
        .take(labels.len())
        .enumerate()
    {
        let mut points = history.iter().map(|(time, values)| {
            (
                px(*time),
                y + ((1.0 - (values[series] / max).clamp(0.0, 1.0)) * (height - 1) as f32) as i32,
            )
        });
        if let Some(mut previous) = points.next() {
            sc.fill_circle(previous.0, previous.1, 1.0, color, 255);
            for point in points {
                sc.draw_line(previous.0, previous.1, point.0, point.1, color, 255);
                previous = point;
            }
        }
    }
    if let Some((mx, my)) = pointer.filter(|&(mx, my)| rect.contains(mx, my)) {
        if let Some((time, values)) = history
            .iter()
            .min_by_key(|(time, _)| (px(*time) - mx).abs())
        {
            let sx = px(*time);
            sc.fill_rect(sx, y, 1, height, a.text_secondary, 150);
            let mut readings = labels
                .iter()
                .zip(values)
                .map(|(label, v)| {
                    let reading = if percent {
                        format!("{v:.2}%")
                    } else {
                        format!("{v:.1} B/s")
                    };
                    format!("{label} {reading}")
                })
                .collect::<Vec<_>>();
            readings[0].push_str(&format!("  ·  -{:.1}s", offset(*time)));
            for text in &mut readings {
                *text = sc.truncate_text(fonts, text, 10.0, (width - 12).max(0));
            }
            let tw = readings
                .iter()
                .map(|text| sc.measure_text(fonts, text, 10.0))
                .max()
                .unwrap_or(0)
                + 12;
            let th = readings.len() as i32 * 13 + 4;
            let tx = (sx + 7).clamp(x, (x + width - tw).max(x));
            let ty = (my - th - 4).clamp(y, (y + height - th).max(y));
            sc.fill_rounded_rect(tx, ty, tw, th, 7, a.surface_elevated, 255);
            for (i, text) in readings.iter().enumerate() {
                sc.draw_text(
                    fonts,
                    text,
                    tx + 6,
                    ty + 12 + i as i32 * 13,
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
}

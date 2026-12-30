use crate::{
    sysstat::{MountInfo, SysMonitorState},
};
use rustx_common::{
    app::{fmt_bytes, fmt_duration},
    gfx::{FontCache, ScaledCanvas},
    icons::{draw_icon_badge, draw_symbol_state, Symbol},
    theme::{adwaita, AccentPalette},
    ui::{draw_boxed_row, draw_card, draw_progress_bar, draw_vscrollbar, Rect},
};

pub fn mount_rows(body: Rect) -> usize {
    ((body.height - 16) / 68).max(0) as usize
}

pub fn summary_rows(body: Rect) -> usize {
    ((body.height - 16) / 38).max(0) as usize
}

pub fn capacity(sc: &mut ScaledCanvas, rect: Rect, fraction: f32, a: AccentPalette) {
    let mut bar_accent = a;
    if fraction > 0.9 {
        bar_accent.primary = if a.is_light() { a.danger_solid } else { a.danger };
    }
    draw_progress_bar(sc, rect.x, rect.y + rect.height / 2, rect.width, fraction, bar_accent);
}

pub fn mount_card(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    mount: &MountInfo,
    r: Rect,
    a: AccentPalette,
) {
    draw_card(sc, r, a);
    let used = mount.total_bytes.saturating_sub(mount.avail_bytes);
    let fraction = if mount.total_bytes > 0 {
        used as f32 / mount.total_bytes as f32
    } else {
        0.0
    };
    draw_icon_badge(
        sc,
        Rect::new(r.x + 10, r.y + 8, 32, 32),
        Symbol::Disk,
        true,
        if fraction > 0.9 {
            a.danger_bg
        } else {
            a.soft_bg
        },
        if fraction > 0.9 { a.danger } else { a.soft_fg },
        18,
    );
    let right = format!(
        "{} / {} · {:.0}%",
        fmt_bytes(used),
        fmt_bytes(mount.total_bytes),
        fraction * 100.
    );
    let right = sc.truncate_text(fonts, &right, 10.5, (r.width / 2 - 14).max(0));
    let rw = sc.measure_text(fonts, &right, 10.5);
    sc.draw_text(
        fonts,
        &right,
        r.x + r.width - rw - 12,
        r.y + 20,
        10.5,
        a.text_secondary,
    );
    let mountpoint = sc.truncate_text_bold(fonts, &mount.mount, 12., (r.width - rw - 72).max(0));
    sc.draw_text_bold(fonts, &mountpoint, r.x + 50, r.y + 20, 12., a.text_primary);
    let meta = sc.truncate_text(
        fonts,
        &format!("{} · {}", mount.device, mount.fstype),
        10.,
        (r.width - 62).max(0),
    );
    sc.draw_text(fonts, &meta, r.x + 50, r.y + 37, 10., a.text_secondary);
    capacity(
        sc,
        Rect::new(r.x + 12, r.y + 46, r.width - 24, 6),
        fraction,
        a,
    );
}

pub fn storage(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    mounts: &[MountInfo],
    body: Rect,
    scroll: usize,
    a: AccentPalette,
) {
    let visible = mount_rows(body);
    let first = scroll.min(mounts.len().saturating_sub(visible));
    for (i, mount) in mounts.iter().skip(first).take(visible).enumerate() {
        mount_card(
            sc,
            fonts,
            mount,
            Rect::new(body.x + 12, body.y + 8 + i as i32 * 68, body.width - 28, 62),
            a,
        );
    }
    draw_vscrollbar(
        sc,
        body.x + body.width - 10,
        body.y + 8,
        body.height - 16,
        mounts.len() as i32,
        visible as i32,
        first as i32,
        a,
    );
}

pub fn system_rows(st: &SysMonitorState) -> Vec<(&'static str, String)> {
    let s = &st.summary;
    let mut rows = vec![
        ("Hostname", s.hostname.clone()),
        ("Operating System", s.os_name.clone()),
        ("Kernel", s.kernel.clone()),
        ("Architecture", std::env::consts::ARCH.into()),
        ("Processor", s.cpu_model.clone()),
        ("Load Average", s.load_avg.clone()),
    ];
    if st.mem.total_kb > 0 {
        rows.push(("Memory", fmt_bytes(st.mem.total_kb * 1024)));
    }
    if let Some(secs) = s.uptime_secs {
        rows.push(("Uptime", fmt_duration(secs)));
    }
    if let Some(environment) = &s.environment {
        rows.push(("Environment", environment.clone()));
    }
    let mut interfaces: Vec<_> = st.ips.iter().collect();
    interfaces.sort_by_key(|(name, _)| *name);
    for (name, addresses) in interfaces {
        for ip in addresses {
            rows.push((
                if ip.is_ipv4() { "IPv4" } else { "IPv6" },
                format!("{ip} · {name}"),
            ));
        }
    }
    rows.retain(|(_, value)| !value.trim().is_empty());
    rows
}

pub fn system(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    st: &SysMonitorState,
    body: Rect,
    scroll: usize,
    a: AccentPalette,
) {
    let rows = system_rows(st);
    let visible = summary_rows(body).min(rows.len());
    let first = scroll.min(rows.len().saturating_sub(visible));
    let x = body.x + 12;
    let y = body.y + 8;
    let width = body.width - 28;
    if visible == 0 {
        return;
    }
    for (i, (name, value)) in rows.iter().skip(first).take(visible).enumerate() {
        let ty = y + i as i32 * 38;
        draw_boxed_row(
            sc,
            Rect::new(x, ty, width, 38),
            i == 0,
            i + 1 == visible,
            false,
            a,
        );
        let icon = match *name {
            "Hostname" => Symbol::Display,
            "Operating System" => Symbol::Grid,
            "Kernel" => Symbol::Cog,
            "Architecture" | "Processor" => Symbol::Cpu,
            "Memory" => Symbol::Memory,
            "Load Average" => Symbol::Activity,
            "Uptime" => Symbol::Timer,
            "Environment" => Symbol::Box,
            _ => Symbol::Network,
        };
        draw_symbol_state(sc, icon, false, x + 19, ty + 19, 15, a.text_secondary);
        sc.draw_text(fonts, name, x + 34, ty + 24, 12., a.text_secondary);
        let text = sc.truncate_text_bold(fonts, value, 12., (width - 164).max(0));
        let tw = sc.measure_text_bold(fonts, &text, 12.);
        sc.draw_text_bold(
            fonts,
            &text,
            x + width - 12 - tw,
            ty + 24,
            12.,
            a.text_primary,
        );
    }
    sc.stroke_rounded_rect(x, y, width, visible as i32 * 38, adwaita::RADIUS_MD, a.border_hairline, 200);
    draw_vscrollbar(
        sc,
        body.x + body.width - 10,
        y,
        body.height - 16,
        rows.len() as i32,
        visible as i32,
        first as i32,
        a,
    );
}

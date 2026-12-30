use crate::*;
use view::DetailsColumns;

pub(super) fn draw_details_headers(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    cols: &DetailsColumns,
    y: i32,
    color: u32,
) {
    let trash = cols.trash && !cols.compact;
    let fields = [
        ("Name", cols.name, cols.kind),
        (
            if trash { "Original Location" } else { "Type" },
            cols.kind,
            cols.size,
        ),
        ("Size", cols.size, cols.modified),
        (
            if trash { "Deleted" } else { "Modified" },
            cols.modified,
            cols.end,
        ),
    ];
    for &(label, x, end) in &fields[..if cols.compact { 2 } else { 4 }] {
        let label = sc.truncate_text_bold(fonts, label, 10.5, (end - x - 6).max(0));
        sc.draw_text_bold(fonts, &label, x, y, 10.5, color);
    }
}

pub(super) fn draw_details_metadata(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    cols: &DetailsColumns,
    item: &FileItem,
    now: u64,
    y: i32,
    accent: AccentPalette,
) {
    let label = sc.truncate_text(
        fonts,
        item.type_label(),
        10.5,
        (cols.size.min(cols.end) - cols.kind - 8).max(0),
    );
    sc.draw_text(fonts, &label, cols.kind, y, 10.5, accent.text_secondary);
    if !cols.compact {
        let size = if item.is_dir {
            "—".into()
        } else {
            fmt_bytes(item.size)
        };
        sc.draw_text(fonts, &size, cols.size, y, 10.5, accent.text_secondary);
        let age = format_rel_age(item.modified_secs, now);
        let age = sc.truncate_text(fonts, &age, 10.5, (cols.end - cols.modified).max(0));
        sc.draw_text(fonts, &age, cols.modified, y, 10.5, accent.text_secondary);
    }
}

pub(crate) fn draw_app(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    thumbs: &mut thumbs::Thumbnails,
    app: &mut FilesApp,
    win_w: i32,
    win_h: i32,
    scale: f32,
    accent: AccentPalette,
) {
    canvas.clear(accent.bg_deep);
    let mut sc = ScaledCanvas::new(canvas, scale);
    let shade = if accent.is_light() { 0x000000 } else { 0xFFFFFF };
    let pill_surface = state_layer(accent.bg_deep, shade, if accent.is_light() { 6 } else { 9 });

    // Seamless content headerbar (same #1d1d20 surface as file view — no divider line or gradient!)
    extras::draw_tabs(&mut sc, fonts, app, win_w, accent);
    for (i, &(icon, _)) in NAV.iter().enumerate() {
        let x = nav_x(i);
        let ins = app.press_inset(HoverZone::NavBtn(i));
        let hov = app.hover == HoverZone::NavBtn(i);
        if hov {
            sc.fill_rounded_rect(
                x + ins,
                TAB_H + 8 + ins,
                30 - ins * 2,
                26 - ins * 2,
                adwaita::RADIUS_SM,
                pill_surface,
                255,
            );
        }
        let fg = if hov { accent.text_primary } else { accent.text_secondary };
        draw_symbol(&mut sc, icon, x + 15, TAB_H + 21, 16, fg);
    }

    let (filter_x, filter_w) = filter_rect(win_w, app.in_trash);
    if filter_w >= 28 {
        let filt_t = app.springs.get(S_FILTER_FOCUS).clamp(0.0, 1.0);
        sc.fill_rounded_rect(filter_x, TAB_H + 8, filter_w, 26, adwaita::RADIUS_SM, pill_surface, 255);
        if filt_t > 0.02 {
            let a = (filt_t * 165.0).round() as u8;
            sc.stroke_rounded_rect(
                filter_x,
                TAB_H + 8,
                filter_w,
                26,
                adwaita::RADIUS_SM,
                accent.primary,
                a,
            );
        }
        draw_symbol(
            &mut sc,
            Symbol::Search,
            filter_x + 15,
            TAB_H + 21,
            15,
            accent.text_secondary,
        );
        if filter_w >= 48 {
            let (query, query_color) = if app.filter.is_empty() && !app.filter_focused {
                ("Search files…".into(), accent.text_secondary)
            } else {
                (
                    format!(
                        "{}{}",
                        app.filter,
                        if app.filter_focused { "|" } else { "" }
                    ),
                    accent.text_primary,
                )
            };
            let query = sc.truncate_text(fonts, &query, 11.5, filter_w - 39);
            sc.draw_text(fonts, &query, filter_x + 28, TAB_H + 25, 11.5, query_color);
        }
    }

    let tool_defs = if app.in_trash {
        [
            ("Restore", !app.selected.is_empty()),
            ("Delete", false),
            ("Empty", !app.trash_entries.is_empty()),
            (app.sort_key.label(), false),
        ]
    } else {
        [("+ Folder", false), ("", false), ("", false), ("", false)]
    };
    for ((i, bounds), (lbl, act)) in toolbar_actions(win_w, app.in_trash).zip(tool_defs) {
        let ins = app.press_inset(HoverZone::ToolBtn(i));
        let Rect {
            x: tx,
            y,
            width: w,
            height: h,
        } = bounds;
        let b = Rect::new(tx + ins, y + ins, (w - ins * 2).max(12), (h - ins * 2).max(12));
        let hot = app.hover == HoverZone::ToolBtn(i);
        if !app.in_trash && i == 1 {
            let fg = draw_tonal_segment(&mut sc, b, (adwaita::RADIUS_SM, adwaita::RADIUS_SM), hot, false, accent);
            icons::draw_control(&mut sc, icons::Control::Overflow, tx + w / 2, y + h / 2, fg);
        } else if i < 2 {
            draw_btn(&mut sc, fonts, b.x, b.y, b.width, b.height, lbl, hot, act, accent);
        } else {
            let radii = if i == 2 { (adwaita::RADIUS_SM, 0) } else { (0, adwaita::RADIUS_SM) };
            let fg = draw_tonal_segment(&mut sc, b, radii, hot, act, accent);
            if i == 3 {
                sc.fill_rect(tx, y + 4, 1, h - 8, accent.border_hairline, 255);
            }
            if i == 2 {
                draw_symbol(&mut sc, Symbol::Delete, tx + w / 2, TAB_H + 21, 16, fg);
            } else {
                if app.sort_asc {
                    draw_symbol(&mut sc, Symbol::Up, tx + 13, TAB_H + 21, 14, fg);
                } else {
                    icons::draw_control(&mut sc, icons::Control::Down, tx + 13, TAB_H + 21, fg);
                }
                sc.draw_text(fonts, lbl, tx + 23, TAB_H + 25, 10.5, fg);
            }
        }
    }

    // Full-height GNOME 47/48 Nautilus sidebar (#2e2e32) with integrated headerbar
    sc.fill_rect(0, 0, SIDEBAR_W, win_h, accent.bg_sidebar, 255);
    sc.fill_rect(SIDEBAR_W, 0, 1, win_h, 0x000000, if accent.is_light() { 40 } else { 115 });
    // Integrated sidebar headerbar: search left, bold "Files" center, hamburger menu right
    let sb_search_hov = app.hover == HoverZone::FilterInput && app.last_ptr.1 < TAB_H && app.last_ptr.0 < 42;
    let sb_menu_hov = app.hover == HoverZone::ToolBtn(1) && app.last_ptr.1 < TAB_H && app.last_ptr.0 < SIDEBAR_W;
    if sb_search_hov {
        sc.fill_rounded_rect(8, 4, 28, 26, adwaita::RADIUS_SM, state_layer(accent.bg_sidebar, shade, 10), 255);
    }
    if sb_menu_hov {
        sc.fill_rounded_rect(SIDEBAR_W - 36, 4, 28, 26, adwaita::RADIUS_SM, state_layer(accent.bg_sidebar, shade, 10), 255);
    }
    draw_symbol(&mut sc, Symbol::Search, 22, 17, 15, accent.text_primary);
    let sb_title = "Files";
    let sb_tw = sc.measure_text_bold(fonts, sb_title, 13.5);
    sc.draw_text_bold(fonts, sb_title, (SIDEBAR_W - sb_tw) / 2, 22, 13.5, accent.text_primary);
    icons::draw_control(&mut sc, icons::Control::Menu, SIDEBAR_W - 22, 17, accent.text_primary);

    let body_y = TOOLBAR_H;
    let places = app.sidebar_range(win_h);
    let vis_places = places.len();
    let place_hov_cur = app.springs.get(S_PLACE_HOV_CUR).clamp(0.0, 1.0);
    let place_hov_prev = app.springs.get(S_PLACE_HOV_PREV).clamp(0.0, 1.0);
    let sb_sel_bg = state_layer(accent.bg_sidebar, shade, 11);
    for (slot, i) in places.enumerate() {
        let (lbl, path) = &app.places[i];
        let py = body_y + PATHBAR_H + 10 + (slot as i32) * 30;
        let act = !app.in_trash && app.cur_dir == *path;
        let zone = HoverZone::Place(i);
        let hov_t = if app.hover_cur_place == Some(zone) {
            place_hov_cur
        } else if app.hover_prev_place == Some(zone) {
            place_hov_prev
        } else {
            0.0
        };
        if act {
            sc.fill_rounded_rect(10, py, SIDEBAR_W - 20, 26, adwaita::RADIUS_SM, sb_sel_bg, 255);
        } else if hov_t > 0.02 {
            let bg = state_layer(accent.bg_sidebar, shade, (hov_t * 6.0).round() as u32);
            sc.fill_rounded_rect(10, py, SIDEBAR_W - 20, 26, adwaita::RADIUS_SM, bg, 255);
        }
        let fg = accent.text_primary;
        if i == 0 && lbl == "Home" {
            icons::draw_control(&mut sc, icons::Control::Home, 28, py + 13, fg);
        } else if app.pins.contains(path) {
            icons::draw_control(&mut sc, icons::Control::Pin, 28, py + 13, fg);
        } else {
            draw_symbol(&mut sc, Symbol::Folder, 28, py + 13, 18, fg);
        }
        let disp = sc.truncate_text(fonts, lbl, 11.5, SIDEBAR_W - 62);
        sc.draw_text_w(fonts, &disp, 44, py + 17, 11.5, fg, act);
    }

    // Horizontal section divider before Trash & after Trash (authentic Nautilus rule)
    let trash_y = body_y + PATHBAR_H + 10 + (vis_places as i32) * 30;
    sc.fill_rect(12, trash_y - 2, SIDEBAR_W - 24, 1, shade, 20);
    {
        let ty = trash_y;
        let act = app.in_trash;
        let hov_t = if app.hover_cur_place == Some(HoverZone::TrashPlace) {
            place_hov_cur
        } else if app.hover_prev_place == Some(HoverZone::TrashPlace) {
            place_hov_prev
        } else {
            0.0
        };
        if act {
            sc.fill_rounded_rect(10, ty, SIDEBAR_W - 20, 26, adwaita::RADIUS_SM, sb_sel_bg, 255);
        } else if hov_t > 0.02 {
            let bg = state_layer(accent.bg_sidebar, shade, (hov_t * 6.0).round() as u32);
            sc.fill_rounded_rect(10, ty, SIDEBAR_W - 20, 26, adwaita::RADIUS_SM, bg, 255);
        }
        let t_lbl = if app.trash_items_count > 0 {
            format!("Trash ({})", app.trash_items_count)
        } else {
            "Trash".to_string()
        };
        let fg = accent.text_primary;
        draw_symbol(&mut sc, Symbol::Delete, 28, ty + 13, 18, fg);
        sc.draw_text_w(fonts, &t_lbl, 44, ty + 17, 11.5, fg, act);
    }

    if let Some((avail, total)) = app.disk_free {
        let dy = win_h - STATUS_H - 44;
        if dy >= trash_y + 32 {
            sc.fill_rounded_rect(10, dy, SIDEBAR_W - 20, 36, adwaita::RADIUS_MD, state_layer(accent.bg_sidebar, shade, 6), 255);
            let used = total.saturating_sub(avail);
            let frac = if total > 0 {
                (used as f32 / total as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            sc.draw_text(
                fonts,
                &format!("{} free", fmt_bytes(avail)),
                18,
                dy + 15,
                10.5,
                accent.text_secondary,
            );
            draw_progress_bar(&mut sc, 18, dy + 25, SIDEBAR_W - 36, frac, accent);
        }
    }

    // Seamless wide #36363a pill pathbar (no bottom border line!)
    if app.in_trash {
        sc.fill_rounded_rect(
            SIDEBAR_W + 10,
            TOOLBAR_H + 5,
            62,
            24,
            adwaita::RADIUS_SM,
            pill_surface,
            255,
        );
        sc.draw_text_bold(
            fonts,
            "Trash",
            SIDEBAR_W + 22,
            TOOLBAR_H + 21,
            11.5,
            accent.text_primary,
        );
        let cnt = format!(
            "{} item{}",
            app.trash_entries.len(),
            if app.trash_entries.len() == 1 {
                ""
            } else {
                "s"
            }
        );
        sc.draw_text(
            fonts,
            &cnt,
            SIDEBAR_W + 84,
            TOOLBAR_H + 21,
            11.5,
            accent.text_secondary,
        );
    } else if let Some(ref edit) = app.path_edit {
        draw_input(
            &mut sc,
            fonts,
            SIDEBAR_W + 10,
            TOOLBAR_H + 4,
            (app.pathbar_end(win_w) - SIDEBAR_W - 10).max(1),
            26,
            edit,
            "/path...",
            true,
            accent,
        );
    } else {
        let pb_pill_w = (app.pathbar_end(win_w) - SIDEBAR_W - 10).max(40);
        sc.fill_rounded_rect(
            SIDEBAR_W + 10,
            TOOLBAR_H + 4,
            pb_pill_w,
            26,
            adwaita::RADIUS_SM,
            pill_surface,
            255,
        );
        icons::draw_control(&mut sc, icons::Control::Home, SIDEBAR_W + 23, TOOLBAR_H + 17, accent.text_primary);
        icons::draw_control(&mut sc, icons::Control::Overflow, SIDEBAR_W + pb_pill_w - 4, TOOLBAR_H + 17, accent.text_secondary);
        for (i, lbl, path, rect) in app.crumb_rects(win_w) {
            let (px, bw) = (rect.x, rect.width);
            let act = path == app.cur_dir;
            let hov = app.hover == HoverZone::PathSeg(i);
            if hov && !act {
                sc.fill_rounded_rect(px, TOOLBAR_H + 6, bw, 22, adwaita::RADIUS_XS, state_layer(pill_surface, shade, 10), 255);
            }
            let txt = sc.truncate_text(fonts, &lbl, 11.5, bw - 8);
            sc.draw_text_w(
                fonts,
                &txt,
                px + 4,
                TOOLBAR_H + 21,
                11.5,
                if act {
                    accent.text_primary
                } else {
                    accent.text_secondary
                },
                act,
            );
        }
    }
    for (_, label, rect) in extras::selection_actions(app, win_w) {
        draw_btn(
            &mut sc,
            fonts,
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            label,
            false,
            false,
            accent,
        );
    }

    // Neutral AdwViewSwitcher (Details / Medium / Large — grey active pill, NO blue fill!)
    let vs_x = win_w - 112;
    let vs_track = state_layer(accent.bg_deep, shade, 8);
    let vs_active = state_layer(accent.bg_deep, shade, 16);
    sc.fill_rounded_rect(vs_x, TOOLBAR_H + 5, 102, 24, adwaita::RADIUS_SM, vs_track, 255);
    let view_ind_x = app
        .springs
        .get_or(S_VIEW_IND_X, vs_x as f32)
        .round()
        .clamp(vs_x as f32, (vs_x + 68) as f32) as i32;
    sc.fill_rounded_rect(view_ind_x + 1, TOOLBAR_H + 6, 32, 22, adwaita::RADIUS_SM - 2, vs_active, 255);
    for (i, (icon, mode)) in [
        (icons::Control::Details, ViewMode::Details),
        (icons::Control::Medium, ViewMode::Medium),
        (icons::Control::Large, ViewMode::Large),
    ]
    .into_iter()
    .enumerate()
    {
        let x = vs_x + i as i32 * 34;
        let active = app.view == mode;
        let hov = app.hover == HoverZone::View(i);
        let ins = app.press_inset(HoverZone::View(i));
        if !active && hov {
            sc.fill_rounded_rect(x + 1 + ins, TOOLBAR_H + 6 + ins, 32 - ins * 2, 22 - ins * 2, adwaita::RADIUS_SM - 2, state_layer(vs_track, shade, 8), 255);
        }
        let fg = if active || hov {
            accent.text_primary
        } else {
            accent.text_secondary
        };
        icons::draw_control(&mut sc, icon, x + 17, TOOLBAR_H + 17, fg);
    }

    // Seamless borderless content pane (NO heavy outer card border — matches Ref 3!)
    let (pane_left, pane_right) = extras::active_bounds(app, win_w);
    let (pb_x, pb_w) = (pane_left + 3, pane_right - pane_left - 6);
    let hy = TOOLBAR_H + PATHBAR_H;
    let cols = DetailsColumns::new(pane_left, pane_right, app.in_trash);
    let (col_name_x, col_kind_x, col_size_x, col_mod_x) =
        (cols.name, cols.kind, cols.size, cols.modified);
    if app.view == ViewMode::Details {
        sc.fill_rect(pb_x + 8, hy + HEADER_H - 1, (pb_w - 16).max(0), 1, shade, 18);
        draw_details_headers(&mut sc, fonts, &cols, hy + 17, accent.text_secondary);
    }

    // Rows
    let list_y = hy + HEADER_H;
    let vis = app.visible_rows(win_w, win_h);
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    if app.filtered_indices.is_empty() {
        let (sym, empty_msg, empty_hint) = if app.in_trash {
            (Symbol::Delete, "Trash is empty", "Deleted items will appear here")
        } else {
            (Symbol::Folder, "Folder is empty", "Use + Folder or paste files here")
        };
        let cx = pane_left + pb_w / 2;
        let cy = list_y + ((win_h - STATUS_H - list_y) / 2).min(140);
        draw_icon_badge(
            &mut sc,
            Rect::new(cx - 22, cy - 48, 44, 44),
            sym,
            false,
            accent.surface_elevated,
            accent.text_muted,
            22,
        );
        let empty_w = sc.measure_text_bold(fonts, empty_msg, 14.0);
        sc.draw_text_bold(
            fonts,
            empty_msg,
            cx - empty_w / 2,
            cy + 18,
            14.0,
            accent.text_primary,
        );
        let hw = sc.measure_text(fonts, empty_hint, 11.5);
        sc.draw_text(
            fonts,
            empty_hint,
            cx - hw / 2,
            cy + 36,
            11.5,
            accent.text_secondary,
        );
    }

    let view_dy = app.view_dy();
    let row_hov_cur = app.springs.get(S_ROW_HOV_CUR).clamp(0.0, 1.0);
    let row_hov_prev = app.springs.get(S_ROW_HOV_PREV).clamp(0.0, 1.0);
    let row_sel_bg = state_layer(accent.input_bg, accent.text_primary, 12);
    for r in 0..vis {
        let Some(&idx) = app.filtered_indices.get(app.scroll + r) else {
            break;
        };
        let item = &app.items[idx];
        let row_idx = app.scroll + r;
        let sel = app.selected.contains(&row_idx);
        let hov_t = if app.hover_cur_row == Some(row_idx) {
            row_hov_cur
        } else if app.hover_prev_row == Some(row_idx) {
            row_hov_prev
        } else {
            0.0
        };
        if let Some((cw, ch)) = app.view.cell() {
            let cols = app.columns(win_w);
            let cw = cw.min((pane_right - pane_left - 20).max(1));
            let x = pane_left + 10 + (r % cols) as i32 * cw;
            let y = list_y + (r / cols) as i32 * ch + view_dy;
            if sel {
                sc.fill_rounded_rect(x + 3, y + 3, cw - 6, ch - 6, adwaita::RADIUS_MD, row_sel_bg, 255);
            } else if hov_t > 0.02 {
                let bg = state_layer(accent.input_bg, accent.text_primary, (hov_t * 6.0).round() as u32);
                sc.fill_rounded_rect(x + 3, y + 3, cw - 6, ch - 6, adwaita::RADIUS_MD, bg, 255);
            }
            let size = (if app.view == ViewMode::Medium { 64 } else { 96 }).min(cw);
            let icon_x = x + (cw - size) / 2;
            if !thumbs.draw(&mut sc, item, icon_x, y + 9, size, accent.surface_elevated) {
                icons::draw_file_icon_sized(&mut sc, item, icon_x, y + 9, size, accent);
            }
            let name = sc.truncate_text(fonts, &item.name, 11.5, cw - 18);
            sc.draw_text(
                fonts,
                &name,
                x + 9,
                y + ch - 16,
                11.5,
                accent.text_primary,
            );
            continue;
        }
        let ry = list_y + (r as i32) * ROW_H + view_dy;
        if sel {
            sc.fill_rounded_rect(
                pane_left + 6,
                ry + 1,
                pb_w - 20,
                ROW_H - 2,
                adwaita::RADIUS_SM,
                row_sel_bg,
                255,
            );
        } else if hov_t > 0.02 {
            let bg = state_layer(accent.input_bg, accent.text_primary, (hov_t * 6.0).round() as u32);
            sc.fill_rounded_rect(
                pane_left + 6,
                ry + 1,
                pb_w - 20,
                ROW_H - 2,
                adwaita::RADIUS_SM,
                bg,
                255,
            );
        }
        // Subtle 1px Nautilus row hairline divider
        sc.fill_rect(pane_left + 12, ry + ROW_H - 1, (pb_w - 32).max(0), 1, accent.border_hairline, 110);

        let name_w = (col_kind_x - col_name_x - 10).max(0);
        let disp_name = sc.truncate_text_w(fonts, &item.name, 12.0, name_w, item.is_dir);
        sc.draw_text_w(
            fonts,
            &disp_name,
            col_name_x,
            ry + 19,
            12.0,
            if sel {
                accent.text_primary
            } else if item.is_hidden
                || app
                    .clip
                    .as_ref()
                    .is_some_and(|c| c.cut && c.paths.contains(&item.path))
            {
                accent.text_secondary
            } else {
                accent.text_primary
            },
            item.is_dir,
        );
        if app.in_trash && !cols.compact {
            if let Some(te) = app.trash_entries.get(idx) {
                let orig = te
                    .orig_path
                    .parent()
                    .unwrap_or(Path::new("/"))
                    .to_string_lossy()
                    .into_owned();
                let orig_disp =
                    sc.truncate_text(fonts, &orig, 10.5, (col_size_x - col_kind_x - 10).max(0));
                sc.draw_text(
                    fonts,
                    &orig_disp,
                    col_kind_x,
                    ry + 19,
                    10.5,
                    accent.text_secondary,
                );
                let sz = if item.is_dir {
                    "—".to_string()
                } else {
                    fmt_bytes(item.size)
                };
                sc.draw_text(fonts, &sz, col_size_x, ry + 19, 10.5, accent.text_secondary);
                let del_fmt = te.deleted_at.replace('T', " ");
                let del_short = sc.truncate_text(
                    fonts,
                    if del_fmt.is_empty() { "—" } else { &del_fmt },
                    10.0,
                    (cols.end - col_mod_x).max(0),
                );
                sc.draw_text(
                    fonts,
                    &del_short,
                    col_mod_x,
                    ry + 19,
                    10.0,
                    accent.text_secondary,
                );
            }
        } else {
            draw_details_metadata(&mut sc, fonts, &cols, item, now_secs, ry + 19, accent);
        }
    }

    if app.view == ViewMode::Details {
        draw_vscrollbar(
            &mut sc,
            pane_right - 9,
            list_y + 2,
            (vis as i32) * ROW_H - 4,
            app.filtered_indices.len() as i32,
            vis as i32,
            app.scroll as i32,
            accent,
        );
    }

    extras::draw_other_pane(&mut sc, fonts, thumbs, app, win_w, win_h, accent);
    extras::draw_preview(&mut sc, fonts, thumbs, app, win_w, win_h, accent);

    // Status bar
    let sel_items = app.selected_items();
    let sel_bytes: u64 = sel_items.iter().map(|i| i.size).sum();
    let left = if let Some(ref msg) = app.status_msg {
        msg.clone()
    } else if !sel_items.is_empty() {
        format!(
            "{} items  ·  {} selected ({})",
            app.filtered_indices.len(),
            sel_items.len(),
            fmt_bytes(sel_bytes)
        )
    } else {
        format!("{} items", app.filtered_indices.len())
    };
    let right = if app.in_trash {
        "Trash".to_string()
    } else {
        app.cur_dir.to_string_lossy().into_owned()
    };
    draw_status_bar(
        &mut sc, fonts, win_w, win_h, STATUS_H, &left, &right, accent,
    );

    match app.hover {
        HoverZone::NavBtn(i) => draw_toolbar_tooltip(
            &mut sc,
            fonts,
            nav_x(i),
            TAB_H + 38,
            win_w,
            NAV[i].1,
            accent,
        ),
        HoverZone::ToolBtn(2) => {
            let label = if app.in_trash {
                "Empty Trash"
            } else if app.show_hidden {
                "Hide hidden files"
            } else {
                "Show hidden files"
            };
            draw_toolbar_tooltip(
                &mut sc,
                fonts,
                win_w - 121,
                TAB_H + 38,
                win_w,
                label,
                accent,
            );
        }
        HoverZone::View(i) => draw_toolbar_tooltip(
            &mut sc,
            fonts,
            win_w - 112 + i as i32 * 34,
            TOOLBAR_H + 30,
            win_w,
            ["Details", "Medium icons", "Large icons"][i],
            accent,
        ),
        HoverZone::WindowTool(i) => draw_toolbar_tooltip(
            &mut sc,
            fonts,
            extras::top_buttons(win_w)[i].x,
            TAB_H,
            win_w,
            ["New Tab", "Split View", "Preview"][i],
            accent,
        ),
        _ => {}
    }

    extras::draw_overlays(&mut sc, fonts, app, win_w, win_h, accent);
    let dy = app.menu_dy();
    if let Some(ref mut menu) = app.ctx_menu {
        menu.draw_offset(&mut sc, fonts, accent, dy);
    }

    // AdwAlertDialog 15px surface (Prompt / Delete / Properties modals)
    let modal_dy = app.modal_dy();
    let c_ins = app.press_inset(HoverZone::ModalCancel);
    let o_ins = app.press_inset(HoverZone::ModalOk);
    if let Some((kind, ref txt, _)) = app.prompt {
        let b0 = Rect::centered((win_w, win_h), ACTION_MODAL_SIZE);
        let bounds = Rect::new(b0.x, b0.y + modal_dy, b0.width, b0.height);
        draw_modal_surface(&mut sc, (win_w, win_h), bounds, accent);
        let Rect {
            x: bx,
            y: by,
            width: bw,
            height: bh,
        } = bounds;
        let title = match kind {
            PromptKind::NewFolder => "Create New Folder",
            PromptKind::NewFile => "Create New Text File",
            PromptKind::Rename => "Rename Item",
        };
        sc.draw_text_bold(fonts, title, bx + 18, by + 30, 14.5, accent.text_primary);
        draw_input(
            &mut sc,
            fonts,
            bx + 18,
            by + 54,
            bw - 36,
            32,
            txt,
            "Enter name...",
            true,
            accent,
        );
        let y0 = by + bh - 46;
        draw_btn(
            &mut sc,
            fonts,
            bx + bw - 184 + c_ins,
            y0 + c_ins,
            78 - c_ins * 2,
            30 - c_ins * 2,
            "Cancel",
            app.hover == HoverZone::ModalCancel,
            false,
            accent,
        );
        draw_primary_btn(
            &mut sc,
            fonts,
            bx + bw - 96 + o_ins,
            y0 + o_ins,
            80 - o_ins * 2,
            30 - o_ins * 2,
            "Confirm",
            app.hover == HoverZone::ModalOk,
            accent,
        );
    } else if let Some(ref action) = app.confirm_modal {
        let b0 = Rect::centered((win_w, win_h), ACTION_MODAL_SIZE);
        let bounds = Rect::new(b0.x, b0.y + modal_dy, b0.width, b0.height);
        draw_modal_surface(&mut sc, (win_w, win_h), bounds, accent);
        let Rect {
            x: bx,
            y: by,
            width: bw,
            height: bh,
        } = bounds;
        let (title, msg, ok_lbl) = match action {
            ConfirmAction::DeletePaths(targets) => (
                "Confirm Permanent Delete",
                if targets.len() == 1 {
                    format!(
                        "Delete \"{}\" permanently? (Cannot be undone)",
                        targets[0].name
                    )
                } else {
                    format!("Delete {} selected items permanently?", targets.len())
                },
                "Delete",
            ),
            ConfirmAction::DeleteTrash(entries) => (
                "Delete Permanently from Trash",
                if entries.len() == 1 {
                    format!(
                        "Permanently erase \"{}\" from Trash?",
                        entries[0].trash_name
                    )
                } else {
                    format!("Permanently erase {} items from Trash?", entries.len())
                },
                "Erase",
            ),
            ConfirmAction::EmptyTrash(entries) => (
                "Empty Trash?",
                format!(
                    "Permanently erase all {} item{} in Trash?",
                    entries.len(),
                    if entries.len() == 1 { "" } else { "s" }
                ),
                "Empty",
            ),
        };
        sc.draw_text_bold(fonts, title, bx + 18, by + 32, 14.5, accent.text_primary);
        let msg_disp = sc.truncate_text(fonts, &msg, 12.0, bw - 36);
        sc.draw_text(
            fonts,
            &msg_disp,
            bx + 18,
            by + 68,
            12.0,
            accent.text_secondary,
        );
        let y0 = by + bh - 46;
        draw_btn(
            &mut sc,
            fonts,
            bx + bw - 184 + c_ins,
            y0 + c_ins,
            78 - c_ins * 2,
            30 - c_ins * 2,
            "Cancel",
            app.hover == HoverZone::ModalCancel,
            false,
            accent,
        );
        draw_danger_btn(
            &mut sc,
            fonts,
            bx + bw - 96 + o_ins,
            y0 + o_ins,
            80 - o_ins * 2,
            30 - o_ins * 2,
            ok_lbl,
            app.hover == HoverZone::ModalOk,
        );
    } else if let Some(ref item) = app.props_item {
        let b0 = Rect::centered((win_w, win_h), PROPERTIES_MODAL_SIZE);
        let bounds = Rect::new(b0.x, b0.y + modal_dy, b0.width, b0.height);
        draw_modal_surface(&mut sc, (win_w, win_h), bounds, accent);
        let Rect {
            x: bx,
            y: by,
            width: bw,
            height: bh,
        } = bounds;
        sc.draw_text_bold(
            fonts,
            "Properties",
            bx + 18,
            by + 30,
            14.5,
            accent.text_primary,
        );
        let rows = [
            ("Name", item.name.clone()),
            ("Kind", item.type_label().to_string()),
            ("Path", item.path.to_string_lossy().into_owned()),
            (
                "Size",
                if item.is_dir {
                    "Directory".into()
                } else {
                    fmt_bytes(item.size)
                },
            ),
            (
                "Permissions",
                format!(
                    "{} ({:03o})",
                    format_mode(item.mode, item.is_dir),
                    item.mode
                ),
            ),
            ("Modified", format_rel_age(item.modified_secs, now_secs)),
        ];
        for (i, (k, v)) in rows.iter().enumerate() {
            let ry = by + 58 + (i as i32) * 26;
            sc.draw_text(fonts, k, bx + 18, ry, 11.5, accent.text_secondary);
            let tv = sc.truncate_text(fonts, v, 11.5, bw - 135);
            sc.draw_text_bold(fonts, &tv, bx + 115, ry, 11.5, accent.text_primary);
        }
        let y0 = by + bh - 46;
        draw_primary_btn(
            &mut sc,
            fonts,
            bx + bw - 96 + o_ins,
            y0 + o_ins,
            80 - o_ins * 2,
            30 - o_ins * 2,
            "Close",
            app.hover == HoverZone::ModalOk,
            accent,
        );
    }
}

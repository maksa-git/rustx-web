mod engine;
mod programmer;
mod solvers;
mod ui;
mod units;

use engine::{eval_expr, format_number, AngleMode, CalcEnv, NumFormat};
use programmer::Radix;
use rustx_common::app::{
    wait_x11_or_pipe, AppCursor, AppWindow, SelfPipe, KEY_BACKSPACE, KEY_ESCAPE, KEY_KP_ENTER,
    KEY_RETURN,
};
use rustx_common::gfx::{union_expose_rect, FontCache, ScaledCanvas};
use ui::{draw_calc, hit_test_calc, CalcApp, CalcMode, FinTab, HoverZone, SolverTab, MODES};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

fn active_text_field_mut(app: &mut CalcApp) -> Option<&mut String> {
    match app.mode {
        CalcMode::Scientific if app.expr_focused => Some(&mut app.expr),
        CalcMode::Graphing => match app.graph_focus {
            Some(i) if i < 4 => Some(&mut app.graph_fns[i]),
            Some(10) => Some(&mut app.int_a),
            Some(11) => Some(&mut app.int_b),
            _ => None,
        },
        CalcMode::Converter if app.conv_focused => Some(&mut app.conv_val),
        CalcMode::FinanceDate => app.fin_fields.get_mut(app.fin_focus),
        CalcMode::Solvers => match app.solver_tab {
            SolverTab::Equations => app.eq_coeffs.get_mut(app.solver_focus),
            SolverTab::Matrix => app.mat_vals.get_mut(app.solver_focus),
            SolverTab::Stats => Some(&mut app.stats_input),
        },
        _ => None,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut angle = AngleMode::Deg;
    let mut eval_query: Option<String> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--rad" => angle = AngleMode::Rad,
            "--grad" => angle = AngleMode::Grad,
            "--deg" => angle = AngleMode::Deg,
            "--eval" | "-e" => {
                if let Some(expr) = args.get(i + 1) {
                    eval_query = Some(expr.clone());
                    i += 1;
                } else {
                    eprintln!("--eval requires an expression");
                    std::process::exit(1);
                }
            }
            "-h" | "--help" => {
                println!("Usage: rustx-calc [--deg|--rad|--grad] [--eval EXPR]");
                return;
            }
            s if !s.starts_with('-') => eval_query = Some(s.to_string()),
            _ => {}
        }
        i += 1;
    }

    if let Some(expr) = eval_query {
        let mut env = CalcEnv {
            angle,
            ..Default::default()
        };
        match eval_expr(&expr, &mut env) {
            Ok((v, _)) => {
                println!("{}", format_number(v, NumFormat::Auto));
                return;
            }
            Err(e) => {
                eprintln!("{}", e);
                std::process::exit(1);
            }
        }
    }

    let mut win = match AppWindow::new("RustX Calc", "rustx-calc", 860, 660) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };

    let mut fonts = FontCache::new();
    let mut canvas = win.init_canvas();
    let pipe = SelfPipe::new().expect("self-pipe");
    let mut app = CalcApp::new();

    let mut dirty = true;
    let mut expose_rect: Option<(i32, i32, i32, i32)> = None;
    let mut running = true;

    while running {
        let (lw, lh) = win.logical_size(&canvas);
        if dirty {
            {
                let mut sc = ScaledCanvas::new(&mut canvas, win.win_scale);
                draw_calc(&mut sc, &mut fonts, &app, lw, lh, win.accent);
            }
            win.present(&canvas, true, None);
            dirty = false;
            expose_rect = None;
        } else if expose_rect.is_some() {
            win.present(&canvas, false, expose_rect);
            expose_rect = None;
        }

        let (x_in, _, x_err) = wait_x11_or_pipe(win.x11_fd, pipe.fd(), 150);
        if x_err {
            break;
        }
        if x_in || win.conn.poll_for_event().ok().flatten().is_some() {
            while let Ok(Some(ev)) = win.conn.poll_for_event() {
                match ev {
                    Event::Expose(e) => {
                        expose_rect = union_expose_rect(
                            expose_rect,
                            e.x as i32,
                            e.y as i32,
                            e.width as i32,
                            e.height as i32,
                        );
                    }
                    Event::ConfigureNotify(e) => {
                        let nw = (e.width as u32).max(400);
                        let nh = (e.height as u32).max(320);
                        if canvas.width != nw || canvas.height != nh {
                            canvas.resize(nw, nh);
                            dirty = true;
                        }
                    }
                    Event::PropertyNotify(e) => {
                        if e.window == win.screen.root && win.refresh_scale_and_accent() {
                            dirty = true;
                        }
                    }
                    Event::SelectionRequest(req) => win.handle_selection_request(&req),
                    Event::ClientMessage(cm) => {
                        if win.is_close_msg(&cm) {
                            running = false;
                        }
                    }
                    Event::MotionNotify(e) => {
                        let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                        if app.graph_panning && app.mode == CalcMode::Graphing {
                            let dx = lx - app.graph_last_mouse.0;
                            let dy = ly - app.graph_last_mouse.1;
                            app.graph_last_mouse = (lx, ly);
                            app.graph_cx -= (dx as f64) / app.graph_ppu;
                            app.graph_cy += (dy as f64) / app.graph_ppu;
                            dirty = true;
                            continue;
                        }
                        let next = hit_test_calc(&app, lx, ly, lw, lh);
                        let cur = match next {
                            HoverZone::ExprInput
                            | HoverZone::GraphFnInput(_)
                            | HoverZone::GraphBoundInput(_)
                            | HoverZone::ConvInput
                            | HoverZone::FinField(_)
                            | HoverZone::SolverField(_) => AppCursor::Text,
                            HoverZone::GraphCanvas => AppCursor::Crosshair,
                            HoverZone::None => AppCursor::Default,
                            _ => AppCursor::Pointer,
                        };
                        win.set_cursor(cur);
                        if next == HoverZone::GraphCanvas {
                            app.graph_hover_px = Some((lx, ly));
                            dirty = true;
                        } else if app.graph_hover_px.is_some() {
                            app.graph_hover_px = None;
                            dirty = true;
                        }
                        if next != app.hover {
                            app.hover = next;
                            dirty = true;
                        }
                    }
                    Event::ButtonPress(e) => {
                        let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                        if e.detail == 4 || e.detail == 5 {
                            if app.mode == CalcMode::Graphing && app.hover == HoverZone::GraphCanvas {
                                let factor = if e.detail == 4 { 1.15 } else { 1.0 / 1.15 };
                                app.graph_ppu = (app.graph_ppu * factor).clamp(6.0, 400.0);
                                dirty = true;
                            }
                            continue;
                        }
                        if e.detail == 1 {
                            app.status_msg = None;
                            let hit = hit_test_calc(&app, lx, ly, lw, lh);
                            app.expr_focused = hit == HoverZone::ExprInput || (app.mode == CalcMode::Scientific && matches!(hit, HoverZone::SciKey(_) | HoverZone::MainKey(_)));
                            app.conv_focused = hit == HoverZone::ConvInput;
                            app.graph_focus = match hit {
                                HoverZone::GraphFnInput(i) => {
                                    app.graph_active = i;
                                    Some(i)
                                }
                                HoverZone::GraphBoundInput(b) => Some(b),
                                _ => None,
                            };

                            match hit {
                                HoverZone::ModeTab(idx) => {
                                    if let Some(&(m, _)) = MODES.get(idx) {
                                        app.mode = m;
                                    }
                                }
                                HoverZone::HistoryToggle => app.show_history = !app.show_history,
                                HoverZone::CopyResult => {
                                    let txt = app.copy_text_for_current_mode();
                                    win.copy_to_clipboard(txt.clone());
                                    app.status_msg = Some(format!("Copied {}", txt));
                                }
                                HoverZone::AngleBtn => {
                                    app.env.angle = match app.env.angle {
                                        AngleMode::Deg => AngleMode::Rad,
                                        AngleMode::Rad => AngleMode::Grad,
                                        AngleMode::Grad => AngleMode::Deg,
                                    };
                                    app.preview_eval();
                                }
                                HoverZone::FormatBtn => {
                                    app.env.format = match app.env.format {
                                        NumFormat::Auto => NumFormat::Sci,
                                        NumFormat::Sci => NumFormat::Eng,
                                        NumFormat::Eng => NumFormat::Fix(4),
                                        NumFormat::Fix(_) => NumFormat::Auto,
                                    };
                                    app.preview_eval();
                                }
                                HoverZone::MemBtn(m) => {
                                    let cur: f64 = app.last_result.parse().unwrap_or(0.0);
                                    match m {
                                        0 => app.env.memory = 0.0,
                                        1 => {
                                            app.expr.push_str(&format!("{}", app.env.memory));
                                            app.preview_eval();
                                        }
                                        2 => app.env.memory += cur,
                                        3 => app.env.memory -= cur,
                                        4 => app.env.memory = cur,
                                        _ => {}
                                    }
                                }
                                HoverZone::SciKey(k) => app.press_sci_key(k),
                                HoverZone::MainKey(k) => app.press_main_key(k),
                                HoverZone::HistRow(i) => {
                                    if let Some(h) = app.history.get(i).cloned() {
                                        app.expr = h.expr;
                                        app.preview_eval();
                                    }
                                }
                                HoverZone::ProgWidthBtn => {
                                    app.prog.width = app.prog.width.next();
                                    let v = app.prog.current_u64();
                                    app.prog.set_val(v);
                                }
                                HoverZone::ProgSignBtn => {
                                    app.prog.signed = !app.prog.signed;
                                    let v = app.prog.current_u64();
                                    app.prog.set_val(v);
                                }
                                HoverZone::ProgRadixRow(i) => {
                                    let r = match i {
                                        0 => Radix::Hex,
                                        1 => Radix::Dec,
                                        2 => Radix::Oct,
                                        _ => Radix::Bin,
                                    };
                                    let v = app.prog.current_u64();
                                    app.prog.radix = r;
                                    app.prog.set_val(v);
                                }
                                HoverZone::ProgBit(b) => app.prog.flip_bit(b),
                                HoverZone::ProgKey(k) => app.press_prog_key(k),
                                HoverZone::GraphFnToggle(i) => {
                                    app.graph_enabled[i] = !app.graph_enabled[i];
                                    if app.graph_enabled[i] {
                                        app.graph_active = i;
                                    }
                                }
                                HoverZone::GraphAction(a) => app.graph_analyze(a, lw, lh),
                                HoverZone::GraphCanvas => {
                                    app.graph_panning = true;
                                    app.graph_last_mouse = (lx, ly);
                                    win.set_cursor(AppCursor::Grabbing);
                                }
                                HoverZone::ConvCat(i) => {
                                    app.conv_cat = i;
                                    app.conv_from = 0;
                                    app.conv_to = 1.min(units::CATEGORIES[i].units.len().saturating_sub(1));
                                }
                                HoverZone::ConvSwap => std::mem::swap(&mut app.conv_from, &mut app.conv_to),
                                HoverZone::ConvFromRow(i) => app.conv_from = i,
                                HoverZone::ConvToRow(i) => app.conv_to = i,
                                HoverZone::FinSubTab(i) => {
                                    let t = match i {
                                        0 => FinTab::Loan,
                                        1 => FinTab::Compound,
                                        2 => FinTab::Percent,
                                        _ => FinTab::Date,
                                    };
                                    app.switch_fin_tab(t);
                                }
                                HoverZone::FinField(i) => app.fin_focus = i,
                                HoverZone::SolverSubTab(i) => {
                                    app.solver_tab = match i {
                                        0 => SolverTab::Equations,
                                        1 => SolverTab::Matrix,
                                        _ => SolverTab::Stats,
                                    };
                                    app.solver_focus = 0;
                                }
                                HoverZone::SolverField(i) => app.solver_focus = i,
                                HoverZone::SolverToggle(t) => {
                                    if t == 0 {
                                        app.eq_cubic = !app.eq_cubic;
                                    } else {
                                        app.mat_3x3 = !app.mat_3x3;
                                    }
                                }
                                _ => {}
                            }
                            dirty = true;
                        }
                    }
                    Event::ButtonRelease(e) => {
                        if e.detail == 1 && app.graph_panning {
                            app.graph_panning = false;
                            win.set_cursor(AppCursor::Crosshair);
                            dirty = true;
                        }
                    }
                    Event::KeyPress(e) => {
                        let shift = e.state.contains(KeyButMask::SHIFT);
                        let (sym, ch) = win.keymap.keycode_to_key(e.detail, shift);
                        if app.mode == CalcMode::Programmer {
                            if sym == KEY_BACKSPACE {
                                app.prog.backspace();
                            } else if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                                app.prog.commit_equals();
                            } else if sym == KEY_ESCAPE {
                                app.prog.pending = None;
                                app.prog.set_val(0);
                            } else if let Some(c) = ch {
                                app.prog.push_digit(c);
                            }
                            dirty = true;
                            continue;
                        }
                        if app.mode == CalcMode::Scientific {
                            app.expr_focused = true;
                        }
                        if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                            if app.mode == CalcMode::Scientific {
                                app.commit_eval();
                            }
                        } else if sym == KEY_ESCAPE {
                            if app.mode == CalcMode::Scientific {
                                app.expr.clear();
                                app.preview_eval();
                            }
                        } else if let Some(field) = active_text_field_mut(&mut app) {
                            if sym == KEY_BACKSPACE {
                                field.pop();
                            } else if let Some(c) = ch {
                                if !c.is_control() {
                                    field.push(c);
                                }
                            }
                            if app.mode == CalcMode::Scientific {
                                app.preview_eval();
                            }
                        }
                        dirty = true;
                    }
                    _ => {}
                }
            }
        }
    }
}

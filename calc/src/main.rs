mod engine;
mod ui;

use engine::{eval_expr, format_number, AngleMode, CalcEnv, NumFormat};
use rustx_common::app::{
    wait_x11_or_pipe, AppCursor, AppWindow, SelfPipe, KEY_BACKSPACE, KEY_DELETE, KEY_ESCAPE,
    KEY_KP_ENTER, KEY_RETURN,
};
use rustx_common::gfx::{union_expose_rect, FontCache, ScaledCanvas};
use ui::{draw_calc, hit_test_calc, CalcApp, CalcMode, HoverZone, BASIC_H, BASIC_W, SCI_H, SCI_W};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

fn map_numpad_sym(sym: u32) -> Option<char> {
    match sym {
        0xFFB0..=0xFFB9 => char::from_u32((b'0' as u32) + (sym - 0xFFB0)),
        0xFFAE => Some('.'),
        0xFFAB => Some('+'),
        0xFFAD => Some('-'),
        0xFFAA => Some('*'),
        0xFFAF => Some('/'),
        0xFFBD => Some('='),
        _ => None,
    }
}

fn handle_char_input(app: &mut CalcApp, ch: char) {
    match ch {
        '0'..='9' | '.' => app.push_digit(ch),
        '+' => app.push_binary_op("+"),
        '-' | '−' => app.push_binary_op("-"),
        '*' | '×' => app.push_binary_op("*"),
        '/' | '÷' => app.push_binary_op("/"),
        '^' => app.push_binary_op("^"),
        '%' => app.push_percent(),
        '!' => app.push_power_suffix("!"),
        '(' => app.push_lparen(),
        ')' => app.push_rparen(),
        '=' => app.commit_eval(),
        _ => {}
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

    let mut win = match AppWindow::new("RustX Calc", "rustx-calc", BASIC_W, BASIC_H) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };

    let mut fonts = FontCache::new();
    let mut canvas = win.init_canvas();
    let pipe = SelfPipe::new().expect("self-pipe");
    let mut app = CalcApp::new(angle);

    let mut dirty = true;
    let mut expose_rect: Option<(i32, i32, i32, i32)> = None;
    let mut running = true;

    while running {
        if app.clear_expired_copied() {
            dirty = true;
        }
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
                        let nw = (e.width as u32).max(240);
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
                    Event::SelectionNotify(ev) => {
                        if let Some(txt) = win.take_selection_notify(&ev) {
                            app.paste_text(&txt);
                            dirty = true;
                        }
                    }
                    Event::ClientMessage(cm) => {
                        if win.is_close_msg(&cm) {
                            running = false;
                        }
                    }
                    Event::LeaveNotify(_) => {
                        if app.hover != HoverZone::None || app.pressed.is_some() {
                            app.hover = HoverZone::None;
                            app.pressed = None;
                            win.set_cursor(AppCursor::Default);
                            dirty = true;
                        }
                    }
                    Event::MotionNotify(e) => {
                        let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                        let next = hit_test_calc(&app, lx, ly, lw, lh);
                        let cur = match next {
                            HoverZone::None => AppCursor::Default,
                            _ => AppCursor::Pointer,
                        };
                        win.set_cursor(cur);
                        if next != app.hover {
                            app.hover = next;
                            dirty = true;
                        }
                    }
                    Event::ButtonPress(e) => {
                        let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                        if e.detail == 4 || e.detail == 5 {
                            if app.show_history && !app.history.is_empty() {
                                if e.detail == 4 {
                                    app.hist_scroll = app.hist_scroll.saturating_sub(1);
                                } else {
                                    let max_s = app.history.len().saturating_sub(1);
                                    if app.hist_scroll < max_s {
                                        app.hist_scroll += 1;
                                    }
                                }
                                dirty = true;
                            }
                            continue;
                        }
                        if e.detail == 1 {
                            let hit = hit_test_calc(&app, lx, ly, lw, lh);
                            app.pressed = Some(hit);
                            match hit {
                                HoverZone::ModeTab(m) => {
                                    if app.mode != m {
                                        app.mode = m;
                                        app.show_history = false;
                                        let (tw, th) = match m {
                                            CalcMode::Basic => (BASIC_W, BASIC_H),
                                            CalcMode::Scientific => (SCI_W, SCI_H),
                                        };
                                        win.resize_logical(tw, th);
                                    }
                                }
                                HoverZone::HistoryBtn => {
                                    app.show_history = !app.show_history;
                                    app.hist_scroll = 0;
                                }
                                HoverZone::CopyBtn => {
                                    let txt = app.copy_text();
                                    win.copy_to_clipboard(txt);
                                    app.mark_copied();
                                }
                                HoverZone::AngleBtn => {
                                    app.env.angle = match app.env.angle {
                                        AngleMode::Deg => AngleMode::Rad,
                                        AngleMode::Rad | AngleMode::Grad => AngleMode::Deg,
                                    };
                                    app.update_preview();
                                }
                                HoverZone::SecondBtn => {
                                    app.second_fn = !app.second_fn;
                                }
                                HoverZone::MemBtn(i) => app.press_mem_btn(i),
                                HoverZone::SciKey(i) => app.press_sci_key(i),
                                HoverZone::BasicKey(i) => app.press_basic_key(i),
                                HoverZone::HistRow(i) => app.select_history(i),
                                HoverZone::HistClear => app.clear_history(),
                                HoverZone::HistClose => app.show_history = false,
                                HoverZone::None => {
                                    if app.show_history {
                                        app.show_history = false;
                                    }
                                }
                            }
                            dirty = true;
                        }
                    }
                    Event::ButtonRelease(e) => {
                        if e.detail == 1 && app.pressed.take().is_some() {
                            dirty = true;
                        }
                    }
                    Event::KeyPress(e) => {
                        let shift = e.state.contains(KeyButMask::SHIFT);
                        let ctrl = e.state.contains(KeyButMask::CONTROL);
                        let numlock = e.state.contains(KeyButMask::MOD2);
                        let (sym, ch) = win.keymap.keycode_to_key(e.detail, shift);

                        if ctrl {
                            match ch {
                                Some('c' | 'C') => {
                                    let txt = app.copy_text();
                                    win.copy_to_clipboard(txt);
                                    app.mark_copied();
                                    dirty = true;
                                }
                                Some('v' | 'V') => {
                                    win.request_clipboard();
                                }
                                Some('h' | 'H') => {
                                    app.show_history = !app.show_history;
                                    app.hist_scroll = 0;
                                    dirty = true;
                                }
                                _ => {}
                            }
                            continue;
                        }

                        if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                            app.commit_eval();
                        } else if sym == KEY_BACKSPACE {
                            app.backspace();
                        } else if sym == KEY_ESCAPE || sym == KEY_DELETE {
                            if app.show_history {
                                app.show_history = false;
                            } else {
                                app.clear_all();
                            }
                        } else if let Some(kp) = map_numpad_sym(sym) {
                            handle_char_input(&mut app, kp);
                        } else if numlock {
                            let (sym_s, _) = win.keymap.keycode_to_key(e.detail, true);
                            if let Some(kp) = map_numpad_sym(sym_s) {
                                handle_char_input(&mut app, kp);
                            } else if let Some(c) = ch {
                                handle_char_input(&mut app, c);
                            }
                        } else if let Some(c) = ch {
                            handle_char_input(&mut app, c);
                        }
                        dirty = true;
                    }
                    _ => {}
                }
            }
        }
    }
}

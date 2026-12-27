mod engine;
mod ui;

use engine::{eval_expr, format_number, AngleMode, CalcEnv, NumFormat};
use rustx_common::app::{
    next_poll_timeout_ms, AppCursor, AppFrame, AppWindow, WindowEvent, KEY_BACKSPACE, KEY_DELETE,
    KEY_ESCAPE, KEY_KP_ENTER, KEY_RETURN,
};
use rustx_common::gfx::{FontCache, ScaledCanvas};
use rustx_common::motion::load_reduced_motion;
use ui::{draw_calc, hit_test_calc, CalcApp, CalcMode, HoverZone, BASIC_H, BASIC_W, SCI_H, SCI_W};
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
    let basic_idx = match ch {
        '%' => Some(2),
        '/' | '÷' => Some(3),
        '7' => Some(4),
        '8' => Some(5),
        '9' => Some(6),
        '*' | '×' => Some(7),
        '4' => Some(8),
        '5' => Some(9),
        '6' => Some(10),
        '-' | '−' => Some(11),
        '1' => Some(12),
        '2' => Some(13),
        '3' => Some(14),
        '+' => Some(15),
        '0' => Some(17),
        '.' => Some(18),
        '=' => Some(19),
        _ => None,
    };
    if let Some(i) = basic_idx {
        app.pulse_key_spring(HoverZone::BasicKey(i));
    } else if app.mode == CalcMode::Scientific {
        let sci_idx = match ch {
            '(' => Some(0),
            ')' => Some(1),
            '^' => Some(7),
            '!' => Some(11),
            _ => None,
        };
        if let Some(i) = sci_idx {
            app.pulse_key_spring(HoverZone::SciKey(i));
        }
    }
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
    let mut app = CalcApp::new(angle);

    let mut frame = AppFrame::with_minimum_size(320, 420);

    'app: loop {
        app.sync_targets();
        let was_anim = app.springs.any_active();
        let still_anim = app.springs.tick();
        if was_anim || still_anim {
            frame.invalidate();
        }
        if app.clear_expired_copied() {
            frame.invalidate();
        }
        let (lw, lh) = win.logical_size(&canvas);
        frame.present(&win, &mut canvas, |canvas| {
            let mut sc = ScaledCanvas::new(canvas, win.win_scale);
            draw_calc(&mut sc, &mut fonts, &app, lw, lh, win.accent);
        });

        let timeout = next_poll_timeout_ms(app.springs.any_active(), app.copied_timeout_ms());
        if win.wait_for_work(None, timeout).is_none() {
            break;
        }
        while let Ok(Some(event)) = win.poll_event() {
            match frame.handle_event(&mut win, &mut canvas, &event) {
                WindowEvent::CloseRequested | WindowEvent::Destroyed => break 'app,
                WindowEvent::SettingsChanged => {
                    app.springs.set_reduced_motion(load_reduced_motion());
                    frame.invalidate();
                    continue;
                }
                WindowEvent::Unhandled => {}
                _ => continue,
            }
            let (lw, lh) = win.logical_size(&canvas);
            match event {
                Event::SelectionNotify(ev) => {
                    if let Some(txt) = win.take_selection_notify(&ev) {
                        app.paste_text(&txt);
                        frame.invalidate();
                    }
                }
                Event::LeaveNotify(_) => {
                    if let Some(prev) = app.pressed.take() {
                        app.set_press_spring(prev, false);
                        frame.invalidate();
                    }
                    if app.hover != HoverZone::None {
                        app.hover = HoverZone::None;
                        win.set_cursor(AppCursor::Default);
                        frame.invalidate();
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
                        frame.invalidate();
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
                            frame.invalidate();
                        }
                        continue;
                    }
                    if e.detail == 1 {
                        let hit = hit_test_calc(&app, lx, ly, lw, lh);
                        app.pressed = Some(hit);
                        app.set_press_spring(hit, true);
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
                        frame.invalidate();
                    }
                }
                Event::ButtonRelease(e) => {
                    if e.detail == 1 {
                        if let Some(prev) = app.pressed.take() {
                            app.set_press_spring(prev, false);
                            frame.invalidate();
                        }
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
                                frame.invalidate();
                            }
                            Some('v' | 'V') => {
                                win.request_clipboard();
                            }
                            Some('h' | 'H') => {
                                app.show_history = !app.show_history;
                                app.hist_scroll = 0;
                                frame.invalidate();
                            }
                            _ => {}
                        }
                        continue;
                    }

                    if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                        app.pulse_key_spring(HoverZone::BasicKey(19));
                        app.commit_eval();
                    } else if sym == KEY_BACKSPACE {
                        app.pulse_key_spring(HoverZone::BasicKey(1));
                        app.backspace();
                    } else if sym == KEY_ESCAPE || sym == KEY_DELETE {
                        if app.show_history {
                            app.show_history = false;
                        } else {
                            app.pulse_key_spring(HoverZone::BasicKey(0));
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
                    frame.invalidate();
                }
                _ => {}
            }
        }
    }
}

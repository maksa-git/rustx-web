use std::os::unix::io::AsRawFd;
use std::sync::{mpsc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;
use tracing::{info, warn};
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::{ConnectionExt as XFixesExt, SelectionEventMask};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

const MAX_CLIPBOARD_BYTES: usize = 256 * 1024;

pub struct ClipboardManager {
    tx: Mutex<mpsc::Sender<String>>,
    wake_wr: i32,
}

impl ClipboardManager {
    pub fn start(display_num: String, cursor_tx: broadcast::Sender<String>) -> Self {
        let (tx, rx) = mpsc::channel::<String>();
        let mut fds = [0i32; 2];
        unsafe {
            if libc::pipe(fds.as_mut_ptr()) == 0 {
                for fd in fds {
                    let fl = libc::fcntl(fd, libc::F_GETFL);
                    libc::fcntl(fd, libc::F_SETFL, fl | libc::O_NONBLOCK | libc::O_CLOEXEC);
                }
            }
        }
        let wake_rd = fds[0];
        let wake_wr = fds[1];

        std::thread::Builder::new()
            .name("rustx-clipboard".to_string())
            .spawn(move || {
                clipboard_thread(display_num, cursor_tx, rx, wake_rd);
            })
            .expect("Failed to spawn clipboard thread");

        Self {
            tx: Mutex::new(tx),
            wake_wr,
        }
    }

    pub fn set_text(&self, text: String) {
        if let Ok(guard) = self.tx.lock() {
            let _ = guard.send(text);
        }
        if self.wake_wr >= 0 {
            let b = [1u8; 1];
            unsafe {
                libc::write(self.wake_wr, b.as_ptr() as *const libc::c_void, 1);
            }
        }
    }
}

fn intern(conn: &RustConnection, name: &[u8]) -> Atom {
    conn.intern_atom(false, name)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.atom)
        .unwrap_or(0)
}

fn clipboard_thread(
    display_num: String,
    cursor_tx: broadcast::Sender<String>,
    rx: mpsc::Receiver<String>,
    wake_rd: i32,
) {
    let mut owned_text = String::new();
    let mut last_broadcast = String::new();

    loop {
        let (conn, screen_num) = match x11rb::connect(Some(&display_num)) {
            Ok(c) => c,
            Err(_) => {
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
        };

        let root = conn.setup().roots[screen_num].root;
        let depth = conn.setup().roots[screen_num].root_depth;
        let visual = conn.setup().roots[screen_num].root_visual;
        let win = match conn.generate_id() {
            Ok(id) => id,
            Err(_) => {
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
        };

        let _ = conn.create_window(
            depth,
            win,
            root,
            -10,
            -10,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            visual,
            &CreateWindowAux::new().override_redirect(1),
        );

        let clipboard_atom = intern(&conn, b"CLIPBOARD");
        let targets_atom = intern(&conn, b"TARGETS");
        let utf8_string = intern(&conn, b"UTF8_STRING");
        let text_atom = intern(&conn, b"TEXT");
        let text_plain = intern(&conn, b"text/plain;charset=utf-8");
        let prop_atom = intern(&conn, b"RUSTX_CLIP_BUF");

        let xfixes_ok = conn.xfixes_query_version(4, 0).ok().and_then(|c| c.reply().ok()).is_some();
        if xfixes_ok {
            let _ = conn.xfixes_select_selection_input(
                win,
                clipboard_atom,
                SelectionEventMask::SET_SELECTION_OWNER,
            );
        }
        let _ = conn.flush();
        info!("Two-way X11 clipboard bridge ACTIVE (XFixes: {})", xfixes_ok);

        let x11_fd = conn.stream().as_raw_fd();
        let mut fallback_ascii_pending = false;

        'inner: loop {
            // Drain incoming Browser -> Container clipboard sets
            while let Ok(new_text) = rx.try_recv() {
                if new_text.len() <= MAX_CLIPBOARD_BYTES {
                    owned_text = new_text.clone();
                    last_broadcast = new_text;
                    let _ = conn.set_selection_owner(win, clipboard_atom, x11rb::CURRENT_TIME);
                    let _ = conn.set_selection_owner(win, AtomEnum::PRIMARY.into(), x11rb::CURRENT_TIME);
                    let _ = conn.flush();
                }
            }

            // Drain X11 events
            loop {
                let ev = match conn.poll_for_event() {
                    Ok(Some(ev)) => ev,
                    Ok(None) => break,
                    Err(e) => {
                        warn!("Clipboard X11 connection lost: {}. Reconnecting...", e);
                        break 'inner;
                    }
                };

                match ev {
                    Event::XfixesSelectionNotify(e) => {
                        if e.selection == clipboard_atom
                            && e.owner != win
                            && e.owner != x11rb::NONE
                        {
                            fallback_ascii_pending = true;
                            let _ = conn.convert_selection(
                                win,
                                clipboard_atom,
                                utf8_string,
                                prop_atom,
                                e.timestamp,
                            );
                            let _ = conn.flush();
                        }
                    }
                    Event::SelectionNotify(e) => {
                        if e.property != x11rb::NONE {
                            fallback_ascii_pending = false;
                            if let Ok(cookie) = conn.get_property(
                                true,
                                win,
                                e.property,
                                AtomEnum::ANY,
                                0,
                                (MAX_CLIPBOARD_BYTES / 4) as u32,
                            ) {
                                if let Ok(rep) = cookie.reply() {
                                    // An INCR header is a byte count, not clipboard text.
                                    if rep.format == 8
                                        && !rep.value.is_empty()
                                        && rep.value.len() <= MAX_CLIPBOARD_BYTES
                                    {
                                        let text = String::from_utf8_lossy(&rep.value).into_owned();
                                        if text != last_broadcast {
                                            last_broadcast = text.clone();
                                            let msg = serde_json::json!({
                                                "type": "clipboard",
                                                "text": text,
                                            });
                                            if let Ok(s) = serde_json::to_string(&msg) {
                                                let _ = cursor_tx.send(s);
                                            }
                                        }
                                    }
                                }
                            }
                        } else if fallback_ascii_pending && e.target == utf8_string {
                            fallback_ascii_pending = false;
                            let _ = conn.convert_selection(
                                win,
                                clipboard_atom,
                                AtomEnum::STRING.into(),
                                prop_atom,
                                e.time,
                            );
                            let _ = conn.flush();
                        }
                    }
                    Event::SelectionRequest(e) => {
                        let mut prop = x11rb::NONE;
                        let string_atom: Atom = AtomEnum::STRING.into();
                        if e.property != x11rb::NONE {
                            if e.target == targets_atom {
                                let targets = [
                                    targets_atom,
                                    utf8_string,
                                    text_plain,
                                    text_atom,
                                    string_atom,
                                ];
                                let _ = conn.change_property32(
                                    PropMode::REPLACE,
                                    e.requestor,
                                    e.property,
                                    AtomEnum::ATOM,
                                    &targets,
                                );
                                prop = e.property;
                            } else if e.target == utf8_string
                                || e.target == text_plain
                                || e.target == text_atom
                                || e.target == string_atom
                            {
                                let _ = conn.change_property8(
                                    PropMode::REPLACE,
                                    e.requestor,
                                    e.property,
                                    e.target,
                                    owned_text.as_bytes(),
                                );
                                prop = e.property;
                            }
                        }
                        let notify = SelectionNotifyEvent {
                            response_type: SELECTION_NOTIFY_EVENT,
                            sequence: 0,
                            time: e.time,
                            requestor: e.requestor,
                            selection: e.selection,
                            target: e.target,
                            property: prop,
                        };
                        let _ = conn.send_event(false, e.requestor, EventMask::NO_EVENT, notify);
                        let _ = conn.flush();
                    }
                    _ => {}
                }
            }

            let mut pfds = [
                libc::pollfd {
                    fd: x11_fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: wake_rd,
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            let nfds = if wake_rd >= 0 { 2 } else { 1 };
            let rc = unsafe { libc::poll(pfds.as_mut_ptr(), nfds, -1) };
            if rc < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if wake_rd >= 0 && (pfds[1].revents & libc::POLLIN) != 0 {
                let mut drain = [0u8; 64];
                loop {
                    let n = unsafe {
                        libc::read(wake_rd, drain.as_mut_ptr() as *mut libc::c_void, drain.len())
                    };
                    if n <= 0 {
                        break;
                    }
                }
            }
            if (pfds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

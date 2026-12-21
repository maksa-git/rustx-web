//! ICCCM input focus negotiation shared by the framed and kiosk WMs.
use std::cell::Cell;
use x11rb::{
    errors::ConnectionError, protocol::xproto::*, rust_connection::RustConnection,
    wrapper::ConnectionExt as _, CURRENT_TIME,
};

pub struct Focus {
    support: Window,
    protocols: Atom,
    take_focus: Atom,
    clock: Atom,
    pending: Cell<Option<(u16, Window)>>,
}

impl Focus {
    pub fn new(support: Window, protocols: Atom, take_focus: Atom, clock: Atom) -> Self {
        Self {
            support,
            protocols,
            take_focus,
            clock,
            pending: Cell::new(None),
        }
    }

    pub fn request(
        &self,
        conn: &RustConnection,
        window: Window,
        time: Timestamp,
    ) -> Result<(), ConnectionError> {
        self.pending.set(None);
        let hints =
            conn.get_property(false, window, AtomEnum::WM_HINTS, AtomEnum::WM_HINTS, 0, 2)?;
        let protocols = conn.get_property(false, window, self.protocols, AtomEnum::ATOM, 0, 64)?;
        let accepts_input = hints
            .reply()
            .ok()
            .and_then(|r| {
                let mut fields = r.value32()?;
                Some(fields.next()? & 1 == 0 || fields.next()? != 0)
            })
            .unwrap_or(true);
        if accepts_input {
            conn.set_input_focus(InputFocus::POINTER_ROOT, window, time)?;
        }
        if protocols
            .reply()
            .ok()
            .and_then(|r| {
                r.value32()
                    .map(|mut atoms| atoms.any(|a| a == self.take_focus))
            })
            .unwrap_or(false)
        {
            if time != CURRENT_TIME {
                self.send(conn, window, time)?;
            } else {
                // MapRequest has no timestamp. Match the server's reply to this
                // request so an older event can't focus a newly activated client.
                let cookie = conn.change_property8(
                    PropMode::REPLACE,
                    self.support,
                    self.clock,
                    AtomEnum::STRING,
                    b"",
                )?;
                self.pending
                    .set(Some((cookie.sequence_number() as u16, window)));
            }
        }
        Ok(())
    }

    pub fn property_changed(
        &self,
        conn: &RustConnection,
        event: &PropertyNotifyEvent,
        active: Option<Window>,
    ) -> Result<(), ConnectionError> {
        if event.window == self.support
            && event.atom == self.clock
            && event.response_type & 0x80 == 0
        {
            if let Some((sequence, window)) = self.pending.get() {
                if event.sequence == sequence {
                    self.pending.set(None);
                    if active == Some(window) {
                        self.send(conn, window, event.time)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn send(
        &self,
        conn: &RustConnection,
        window: Window,
        time: Timestamp,
    ) -> Result<(), ConnectionError> {
        let event =
            ClientMessageEvent::new(32, window, self.protocols, [self.take_focus, time, 0, 0, 0]);
        conn.send_event(false, window, EventMask::NO_EVENT, event)?;
        Ok(())
    }
}

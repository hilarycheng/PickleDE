//! Read one X11 selection at a time. A new owner invalidates the previous request window.
use super::{Atoms, Bridge, ITEM_LIMIT, Item, TIMEOUT, append_transfer};
use smithay::reexports::x11rb::{
    connection::Connection,
    errors::ConnectionError,
    protocol::{Event, xproto::*},
};
use std::time::Instant;

pub(super) struct Read {
    window: Window,
    target: Atom,
    time: Timestamp,
    id: u64,
    minimum: Option<usize>,
    kind: Option<Atom>,
    bytes: Vec<u8>,
    pub(super) deadline: Instant,
}

enum Progress {
    Pending,
    Complete(Item),
    Failed,
}

impl Bridge {
    pub(super) fn cancel_read(&mut self) {
        self.cancel_save();
        if let Some(read) = self.incoming.take() {
            let _ = self.conn.destroy_window(read.window);
        }
    }

    pub(super) fn start_read(&mut self, id: u64, time: Timestamp) -> Result<(), ConnectionError> {
        let Ok(window) = self.conn.generate_id() else {
            return Ok(());
        };
        self.conn.create_window(
            0,
            window,
            self.window,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )?;
        let read = Read {
            window,
            target: self.atoms.TARGETS,
            time,
            id,
            minimum: None,
            kind: None,
            bytes: Vec::new(),
            deadline: Instant::now() + TIMEOUT,
        };
        read.request(self)?;
        self.incoming = Some(read);
        Ok(())
    }

    pub(super) fn receive(
        &mut self,
        event: &Event,
        text_only: bool,
    ) -> Result<Option<Item>, ConnectionError> {
        let Some(mut read) = self.incoming.take() else {
            return Ok(None);
        };
        let progress = if Instant::now() < read.deadline {
            read.handle(self, event, text_only)?
        } else {
            Progress::Failed
        };
        if matches!(progress, Progress::Pending) {
            self.incoming = Some(read);
            return Ok(None);
        }
        self.conn.destroy_window(read.window)?;
        Ok(match progress {
            Progress::Complete(item) => Some(item),
            _ => None,
        })
    }
}

impl Read {
    fn request(&self, bridge: &Bridge) -> Result<(), ConnectionError> {
        let a = &bridge.atoms;
        bridge.conn.convert_selection(
            self.window,
            a.CLIPBOARD,
            self.target,
            a._PICKLEDE_SELECTION,
            self.time,
        )?;
        Ok(())
    }

    fn handle(
        &mut self,
        bridge: &Bridge,
        event: &Event,
        text_only: bool,
    ) -> Result<Progress, ConnectionError> {
        let a = &bridge.atoms;
        match event {
            Event::SelectionNotify(n)
                if self.minimum.is_none()
                    && n.requestor == self.window
                    && n.selection == a.CLIPBOARD
                    && n.target == self.target =>
            {
                if n.property != a._PICKLEDE_SELECTION {
                    return Ok(Progress::Failed);
                }
            }
            Event::PropertyNotify(p)
                if self.minimum.is_some()
                    && p.response_type & 0x80 == 0
                    && p.window == self.window
                    && p.atom == a._PICKLEDE_SELECTION
                    && p.state == Property::NEW_VALUE => {}
            _ => return Ok(Progress::Pending),
        }

        // GetProperty measures length in 32-bit units. Never allocate from the owner's reported size.
        let remaining = ITEM_LIMIT - self.bytes.len();
        let words = if self.target == a.TARGETS {
            1024
        } else {
            remaining.div_ceil(4) as u32
        };
        let Ok(reply) = bridge
            .conn
            .get_property(
                true,
                self.window,
                a._PICKLEDE_SELECTION,
                AtomEnum::ANY,
                0,
                words,
            )?
            .reply()
        else {
            return Ok(Progress::Failed);
        };
        if reply.bytes_after != 0 {
            return Ok(Progress::Failed);
        }
        if self.target == a.TARGETS {
            let Some(offered) = reply
                .value32()
                .filter(|_| reply.type_ == Atom::from(AtomEnum::ATOM))
            else {
                return Ok(Progress::Failed);
            };
            let targets: Vec<_> = offered.collect();
            let text = [
                a.UTF8_STRING,
                a.UTF8,
                a.PLAIN,
                a.TEXT,
                AtomEnum::STRING.into(),
            ];
            let image = [a.PNG, a.JPEG];
            let mut preferred = if text_only {
                text.iter().chain(image.iter())
            } else {
                image.iter().chain(text.iter())
            };
            let Some(&target) = preferred.find(|target| targets.contains(target)) else {
                return Ok(Progress::Failed);
            };
            self.target = target;
            self.request(bridge)?;
            return Ok(Progress::Pending);
        }
        if reply.type_ == a.INCR && self.minimum.is_none() {
            let Some(mut words) = reply.value32() else {
                return Ok(Progress::Failed);
            };
            // xclip 0.13 omits the size hint. Enforce the cap on every chunk either way.
            let size = words.next().unwrap_or(0) as usize;
            if size > ITEM_LIMIT || words.next().is_some() {
                return Ok(Progress::Failed);
            }
            self.minimum = Some(size);
            return Ok(Progress::Pending);
        }
        if reply.value.len() > remaining || reply.format != 8 || !self.accepts(a, reply.type_) {
            return Ok(Progress::Failed);
        }
        if !reply.value.is_empty() {
            self.kind = Some(reply.type_);
            if self.bytes.is_empty() {
                self.bytes = reply.value;
            } else if !append_transfer(&mut self.bytes, &reply.value, ITEM_LIMIT) {
                return Ok(Progress::Failed);
            }
            if self.minimum.is_some() {
                return Ok(Progress::Pending);
            }
        }
        if self.bytes.is_empty() || self.minimum.is_some_and(|min| self.bytes.len() < min) {
            return Ok(Progress::Failed);
        }
        let mut bytes = std::mem::take(&mut self.bytes);
        let mime = if self.target == a.PNG {
            "image/png"
        } else if self.target == a.JPEG {
            "image/jpeg"
        } else {
            if self.kind == Some(AtomEnum::STRING.into()) && !bytes.is_ascii() {
                let size = bytes.len() + bytes.iter().filter(|b| !b.is_ascii()).count();
                if size > ITEM_LIMIT {
                    return Ok(Progress::Failed);
                }
                let mut text = String::with_capacity(size);
                text.extend(bytes.into_iter().map(char::from));
                bytes = text.into_bytes();
            }
            "text/plain;charset=utf-8"
        };
        let item = Item::from_transfer(self.id, mime.into(), bytes);
        if self.target != a.PNG && self.target != a.JPEG && !item.utf8 {
            return Ok(Progress::Failed);
        }
        Ok(Progress::Complete(item))
    }

    fn accepts(&self, a: &Atoms, kind: Atom) -> bool {
        if let Some(previous) = self.kind {
            return previous == kind;
        }
        if self.target == a.PNG || self.target == a.JPEG {
            return self.target == kind;
        }
        [
            a.UTF8_STRING,
            a.UTF8,
            a.PLAIN,
            a.TEXT,
            AtomEnum::STRING.into(),
        ]
        .contains(&kind)
    }
}

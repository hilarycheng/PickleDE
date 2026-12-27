//! Read one X11 selection at a time. A new owner invalidates the previous request window.
use super::{Atoms, Bridge, ITEM_LIMIT, Item, TIMEOUT, append_transfer};
use smithay::reexports::x11rb::{
    connection::Connection,
    errors::ConnectionError,
    protocol::{Event, xproto::*},
};
use std::{collections::VecDeque, time::Instant};

pub(super) struct Read {
    window: Window,
    target: Atom,
    time: Timestamp,
    id: u64,
    minimum: Option<usize>,
    kind: Option<Atom>,
    bytes: Vec<u8>,
    alternatives: VecDeque<Atom>,
    text: Option<Item>,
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
            alternatives: VecDeque::new(),
            text: None,
            deadline: Instant::now() + TIMEOUT,
        };
        read.request(self)?;
        self.incoming = Some(read);
        Ok(())
    }

    pub(super) fn receive(&mut self, event: &Event) -> Result<Option<Item>, ConnectionError> {
        let Some(mut read) = self.incoming.take() else {
            return Ok(None);
        };
        if Instant::now() >= read.deadline {
            self.conn.destroy_window(read.window)?;
            return Ok(None);
        }
        let item = match read.handle(self, event)? {
            Progress::Pending => {
                self.incoming = Some(read);
                return Ok(None);
            }
            Progress::Complete(item) if item.utf8 => {
                // A text field can paste immediately. An optional image may take several round trips.
                read.alternatives
                    .retain(|&t| t == self.atoms.PNG || t == self.atoms.JPEG);
                if item.bytes.len() < ITEM_LIMIT && read.next_target(self)? {
                    read.text = Some(item.clone());
                    self.incoming = Some(read);
                    return Ok(Some(item));
                }
                Some(item)
            }
            Progress::Complete(item) => Some(if let Some(mut text) = read.text.take() {
                text.image = Some(Box::new(item));
                text
            } else {
                item
            }),
            // Some applications advertise UTF8_STRING and only implement a MIME target.
            // Never mix in-flight INCR chunks from one target with another.
            Progress::Failed if read.minimum.is_none() && read.next_target(self)? => {
                self.incoming = Some(read);
                return Ok(None);
            }
            Progress::Failed => None,
        };
        self.conn.destroy_window(read.window)?;
        Ok(item)
    }
}

impl Read {
    fn next_target(&mut self, bridge: &Bridge) -> Result<bool, ConnectionError> {
        let Some(target) = self.alternatives.pop_front() else {
            return Ok(false);
        };
        self.target = target;
        self.minimum = None;
        self.kind = None;
        self.bytes.clear();
        self.request(bridge)?;
        Ok(true)
    }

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

    fn handle(&mut self, bridge: &Bridge, event: &Event) -> Result<Progress, ConnectionError> {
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
        let remaining =
            ITEM_LIMIT - self.text.as_ref().map_or(0, |t| t.bytes.len()) - self.bytes.len();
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
        let starts_incr = self.minimum.is_none() && reply.type_ == a.INCR;
        if starts_incr {
            // Reading the header can already acknowledge it. Never reuse this property
            // for a fallback target while the owner might still stream chunks.
            self.minimum = Some(0);
        }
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
            // Keep the candidate count bounded by our own allow-list, not the owner's list.
            self.alternatives = a
                .utf8_targets()
                .into_iter()
                .chain([a.URI_LIST, AtomEnum::STRING.into(), a.PNG, a.JPEG])
                .filter(|target| targets.contains(target))
                .collect();
            if !self.next_target(bridge)? {
                return Ok(Progress::Failed);
            }
            return Ok(Progress::Pending);
        }
        if starts_incr {
            let Some(mut words) = reply.value32() else {
                return Ok(Progress::Failed);
            };
            // xclip 0.13 omits the size hint. Enforce the cap on every chunk either way.
            let size = words.next().unwrap_or(0) as usize;
            if size > remaining || words.next().is_some() {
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
            if self.target == a.URI_LIST {
                let Ok(text) = std::str::from_utf8(&bytes) else {
                    return Ok(Progress::Failed);
                };
                let mut urls = String::with_capacity(bytes.len());
                for url in text
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.starts_with('#'))
                {
                    if !urls.is_empty() {
                        urls.push('\n');
                    }
                    urls.push_str(url);
                }
                if urls.is_empty() {
                    return Ok(Progress::Failed);
                }
                bytes = urls.into_bytes();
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
        (self.target == a.URI_LIST && kind == a.URI_LIST)
            || a.utf8_targets().contains(&kind)
            || kind == Atom::from(AtomEnum::STRING)
    }
}

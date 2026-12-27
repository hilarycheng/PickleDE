//! Keep the owner alive until its SAVE_TARGETS transfer finishes or fails.
use super::{Bridge, Item};
use smithay::reexports::x11rb::{
    self, errors::ConnectionError, protocol::xproto::*, wrapper::ConnectionExt as _,
};

pub(super) struct Pending {
    request: SelectionRequestEvent,
    targets: Option<Vec<Atom>>,
}

impl Bridge {
    pub(super) fn announce(&mut self, time: Timestamp) -> Result<(), ConnectionError> {
        self.manager_time = time;
        self.conn.send_event(
            false,
            self.root,
            EventMask::STRUCTURE_NOTIFY,
            ClientMessageEvent::new(
                32,
                self.root,
                self.atoms.MANAGER,
                [time, self.atoms.CLIPBOARD_MANAGER, self.window, 0, 0],
            ),
        )?;
        Ok(())
    }

    pub(super) fn cancel_save(&mut self) {
        if let Some(pending) = self.save.take() {
            let _ = self.notify(pending.request, false);
        }
    }

    pub(super) fn manager_request(
        &mut self,
        mut request: SelectionRequestEvent,
        imported: bool,
        item: Option<&Item>,
    ) -> Result<Option<Vec<String>>, ConnectionError> {
        let a = &self.atoms;
        let list = request.property != x11rb::NONE;
        if !list {
            request.property = request.target;
        }
        if request.target == a.TARGETS {
            self.conn.change_property32(
                PropMode::REPLACE,
                request.requestor,
                request.property,
                AtomEnum::ATOM,
                &[a.TARGETS, a.TIMESTAMP, a.SAVE_TARGETS],
            )?;
        } else if request.target == a.TIMESTAMP {
            self.conn.change_property32(
                PropMode::REPLACE,
                request.requestor,
                request.property,
                AtomEnum::INTEGER,
                &[self.manager_time],
            )?;
        } else if request.target == a.SAVE_TARGETS
            && imported
            && self.owner == request.requestor
            && self.save.is_none()
        {
            let targets = if list {
                let Ok(property) = self
                    .conn
                    .get_property(
                        false,
                        request.requestor,
                        request.property,
                        AtomEnum::ANY,
                        0,
                        128,
                    )?
                    .reply()
                else {
                    self.notify(request, false)?;
                    return Ok(None);
                };
                if property.type_ == x11rb::NONE {
                    None
                } else if property.type_ == Atom::from(AtomEnum::ATOM)
                    && property.bytes_after == 0
                    && let Some(values) = property.value32()
                {
                    Some(values.collect())
                } else {
                    self.notify(request, false)?;
                    return Ok(None);
                }
            } else {
                None
            };
            self.save = Some(Pending { request, targets });
            if self.incoming.is_some() {
                return Ok(None);
            }
            return self.finish_save(item);
        } else {
            self.notify(request, false)?;
            return Ok(None);
        }
        self.notify(request, true)?;
        Ok(None)
    }

    pub(super) fn finish_save(
        &mut self,
        item: Option<&Item>,
    ) -> Result<Option<Vec<String>>, ConnectionError> {
        let Some(save) = self.save.take() else {
            return Ok(None);
        };
        let request = save.request;
        let Some(item) = item else {
            self.notify(request, false)?;
            return Ok(None);
        };
        let a = &self.atoms;
        let mut saved = match item.mime.as_str() {
            "image/png" => vec![a.PNG],
            "image/jpeg" => vec![a.JPEG],
            _ if item.utf8 => a.utf8_targets().to_vec(),
            _ => Vec::new(),
        };
        if let Some(image) = &item.image {
            saved.push(if image.mime == "image/png" {
                a.PNG
            } else {
                a.JPEG
            });
        }
        if item.latin1_len().is_some() {
            saved.push(AtomEnum::STRING.into());
        }
        if let Some(requested) = save.targets {
            saved.retain(|target| requested.contains(target));
        }
        if saved.is_empty() || self.owner != request.requestor {
            self.notify(request, false)?;
            return Ok(None);
        }
        // Use the original ownership timestamp so an intervening copy wins.
        self.claim(self.window, self.timestamp);
        self.conn.change_property32(
            PropMode::REPLACE,
            request.requestor,
            request.property,
            AtomEnum::ATOM,
            &saved,
        )?;
        self.notify(request, true)?;
        Ok(Some(item.formats()))
    }
}

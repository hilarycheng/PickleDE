//! X11 CLIPBOARD on the compositor's private XWayland connection.
use super::{ITEM_LIMIT, Item, ServerState, TEXT_TYPES, append_transfer, text_type};
use calloop::{Interest, LoopHandle, Mode, PostAction, RegistrationToken, generic::Generic};
use smithay::{
    input::Seat,
    reexports::wayland_server::DisplayHandle,
    reexports::x11rb::{
        self,
        connection::Connection,
        errors::ConnectionError,
        protocol::{
            Event,
            xfixes::{self, ConnectionExt as _},
            xproto::*,
        },
        rust_connection::RustConnection,
        wrapper::ConnectionExt as _,
    },
    wayland::selection::data_device::{
        clear_data_device_selection, request_data_device_client_selection,
    },
};
use std::{
    io::{ErrorKind, Read},
    os::{fd::AsFd, unix::net::UnixStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const CHUNK: usize = 64 * 1024;
const EVENTS_PER_DISPATCH: usize = 64;
const TIMEOUT: Duration = Duration::from_secs(3);
mod incoming;
mod save;

x11rb::atom_manager! {
    Atoms: Cookies {
        CLIPBOARD, TARGETS, TIMESTAMP, INCR, UTF8_STRING, TEXT, _PICKLEDE_SELECTION,
        CLIPBOARD_MANAGER, MANAGER, SAVE_TARGETS,
        PLAIN: b"text/plain", UTF8: b"text/plain;charset=utf-8",
        UTF8_UPPER: b"text/plain;charset=UTF-8",
        UTF8_SPACED: b"text/plain; charset=utf-8",
        UTF8_SPACED_UPPER: b"text/plain; charset=UTF-8",
        PNG: b"image/png", JPEG: b"image/jpeg", URI_LIST: b"text/uri-list",
    }
}

impl Atoms {
    // X11 compares atom IDs, so each spelling needs an explicit target.
    fn utf8_targets(&self) -> [Atom; 7] {
        [
            self.UTF8_STRING,
            self.UTF8,
            self.UTF8_UPPER,
            self.UTF8_SPACED,
            self.UTF8_SPACED_UPPER,
            self.PLAIN,
            self.TEXT,
        ]
    }
}

impl Item {
    // STRING uses Latin-1. Cache only its length so TARGETS never rescans the same selection.
    fn latin1_len(&self) -> Option<usize> {
        *self.latin1_len.get_or_init(|| {
            if !self.utf8 {
                return None;
            }
            if self.bytes.is_ascii() {
                return Some(self.bytes.len());
            }
            std::str::from_utf8(&self.bytes)
                .ok()?
                .chars()
                .try_fold(0, |len, c| (c <= '\u{ff}').then_some(len + 1))
        })
    }
}

#[derive(Default)]
pub struct Selection {
    bridge: Option<Bridge>,
    formats: Vec<String>,
    capture: Option<u64>,
    cached: Option<Item>,
    focused: bool,
    imported: bool,
    republish_on_focus: bool,
    wayland_closed: Option<Arc<AtomicBool>>,
}

struct Bridge {
    conn: Arc<RustConnection>,
    handle: LoopHandle<'static, ServerState>,
    atoms: Atoms,
    window: Window,
    root: Window,
    manager_time: Timestamp,
    owner: Window,
    save: Option<save::Pending>,
    timestamp: Timestamp,
    pending_claim: Option<u16>,
    incoming: Option<incoming::Read>,
    outgoing: Vec<Transfer>,
}

struct Transfer {
    request: SelectionRequestEvent,
    deadline: Instant,
    data: Data,
}

enum Data {
    Waiting(RegistrationToken),
    Incremental { bytes: Arc<Vec<u8>>, offset: usize },
}

impl Selection {
    pub fn detach(&mut self) {
        self.focus(false);
        self.bridge = None;
        // A server crash skips the owner's normal exit notification. Only offer a completed copy.
        if self.imported {
            if let Some(item) = &self.cached {
                self.formats = item.formats();
            }
            self.imported = false;
        }
    }

    pub fn attach(
        &mut self,
        handle: LoopHandle<'static, ServerState>,
        conn: Arc<RustConnection>,
        screen: usize,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let atoms = Atoms::new(&*conn)?.reply()?;
        conn.xfixes_query_version(1, 0)?.reply()?;
        let window = conn.generate_id()?;
        let root = conn.setup().roots[screen].root;
        conn.create_window(
            0,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new(),
        )?;
        conn.xfixes_select_selection_input(
            window,
            atoms.CLIPBOARD,
            xfixes::SelectionEventMask::SET_SELECTION_OWNER
                | xfixes::SelectionEventMask::SELECTION_WINDOW_DESTROY
                | xfixes::SelectionEventMask::SELECTION_CLIENT_CLOSE,
        )?;
        // Replace the XWM's placeholder before publishing this private display.
        conn.xfixes_select_selection_input(
            window,
            atoms.CLIPBOARD_MANAGER,
            xfixes::SelectionEventMask::SET_SELECTION_OWNER,
        )?;
        conn.set_selection_owner(window, atoms.CLIPBOARD_MANAGER, x11rb::CURRENT_TIME)?;
        conn.flush()?;
        handle.insert_source(
            Generic::new(
                conn.stream().as_fd().try_clone_to_owned()?,
                Interest::READ,
                Mode::Level,
            ),
            |_, _, state| {
                if let Err(error) = Self::dispatch(state) {
                    eprintln!("X11 clipboard disconnected: {error}");
                    state.clipboard.x11.detach();
                    return Ok(PostAction::Remove);
                }
                Ok(PostAction::Continue)
            },
        )?;
        self.bridge = Some(Bridge {
            conn,
            handle,
            atoms,
            window,
            root,
            manager_time: 0,
            owner: x11rb::NONE,
            save: None,
            timestamp: 0,
            pending_claim: None,
            incoming: None,
            outgoing: Vec::new(),
        });
        if !self.formats.is_empty() {
            self.publish();
        }
        Ok(())
    }

    pub(super) fn offer(&mut self, types: &[String], closed: Option<Arc<AtomicBool>>) {
        self.capture = None;
        self.cached = None;
        self.formats.clear();
        for expected in ["image/png", "image/jpeg"].into_iter().chain(TEXT_TYPES) {
            if let Some(mime) = types.iter().find(|ty| ty.eq_ignore_ascii_case(expected)) {
                self.formats.push(mime.clone());
                if text_type(mime) {
                    break;
                }
            }
        }
        self.wayland_closed = closed.filter(|_| !self.formats.is_empty());
        self.publish();
    }

    pub fn source_closed(&self) -> bool {
        self.wayland_closed
            .as_ref()
            .is_some_and(|closed| closed.load(Ordering::Acquire))
    }

    pub(super) fn keep_completed_copy(
        &mut self,
        display: &DisplayHandle,
        seat: &Seat<ServerState>,
        reading: bool,
    ) -> Option<Item> {
        if let Some(item) = &self.cached {
            self.wayland_closed = None;
            self.formats = item.formats();
            return Some(item.clone());
        }
        if (self.capture.is_some() && reading)
            || self
                .bridge
                .as_ref()
                .is_some_and(|bridge| bridge.pending_claim.is_some() || !bridge.outgoing.is_empty())
        {
            return None;
        }
        // Release only our own offer. A newer X11 owner may already have taken over.
        if let Some(bridge) = &mut self.bridge
            && bridge.owner == bridge.window
        {
            bridge.claim(x11rb::NONE, bridge.timestamp);
        }
        self.wayland_closed = None;
        self.republish_on_focus = false;
        self.capture = None;
        self.formats.clear();
        clear_data_device_selection(display, seat);
        None
    }

    pub(super) fn restore(&mut self, item: &Item) {
        self.wayland_closed = None;
        self.capture = None;
        self.cached = Some(item.clone());
        self.formats = item.formats();
        self.publish();
    }

    pub(super) fn reading(&mut self, id: u64) {
        if !self.formats.is_empty() {
            self.capture = Some(id)
        }
    }

    pub(super) fn captured(&mut self, item: &Item) {
        if self.capture == Some(item.id) && !item.bytes.is_empty() {
            self.capture = None;
            self.cached = Some(item.clone());
        }
    }

    fn publish(&mut self) {
        self.imported = false;
        self.republish_on_focus = false;
        let Some(bridge) = &mut self.bridge else {
            return;
        };
        bridge.cancel_read();
        bridge.abort_all();
        let owner = if self.formats.is_empty() {
            x11rb::NONE
        } else {
            bridge.window
        };
        bridge.claim(owner, x11rb::CURRENT_TIME);
    }

    pub(super) fn cancel_read(&mut self) {
        self.capture = None;
        let Some(bridge) = &mut self.bridge else {
            return;
        };
        if bridge.incoming.is_none() {
            return;
        }
        bridge.cancel_read();
        let _ = bridge.conn.flush();
    }

    pub fn focus(&mut self, focused: bool) {
        self.focused = focused;
        if focused && self.republish_on_focus {
            self.publish();
        } else if !focused && let Some(bridge) = &mut self.bridge {
            bridge.abort_all();
        }
    }

    pub fn expire(&mut self) {
        if let Some(bridge) = &mut self.bridge {
            bridge.expire();
        }
    }

    fn dispatch(state: &mut ServerState) -> Result<(), ConnectionError> {
        let clipboard = &mut state.clipboard;
        clipboard.drain();
        let unavailable = clipboard.x11.source_closed() && clipboard.x11.cached.is_none();
        clipboard.x11.expire();
        let mut remaining = EVENTS_PER_DISPATCH;
        loop {
            let selection = &mut clipboard.x11;
            let Some(bridge) = &mut selection.bridge else {
                return Ok(());
            };
            if remaining == 0 {
                // x11rb may have buffered events even when the fd is no longer readable.
                // Wake our private window after yielding to input, lock and IPC handlers.
                bridge.conn.send_event(
                    false,
                    bridge.window,
                    EventMask::NO_EVENT,
                    ClientMessageEvent::new(
                        32,
                        bridge.window,
                        bridge.atoms._PICKLEDE_SELECTION,
                        [0; 5],
                    ),
                )?;
                return bridge.conn.flush();
            }
            remaining -= 1;
            let Some(event) = bridge.conn.poll_for_event()? else {
                return bridge.conn.flush();
            };
            match event {
                Event::XfixesSelectionNotify(event)
                    if event.response_type & 0x80 == 0
                        && event.selection == bridge.atoms.CLIPBOARD_MANAGER =>
                {
                    if event.owner == bridge.window {
                        bridge.announce(event.selection_timestamp)?;
                    } else {
                        bridge.cancel_save();
                    }
                }
                Event::XfixesSelectionNotify(event)
                    if event.response_type & 0x80 == 0
                        && event.selection == bridge.atoms.CLIPBOARD =>
                {
                    // Ignore older notifications queued before a local copy or restore.
                    if bridge
                        .pending_claim
                        .is_some_and(|seq| event.sequence.wrapping_sub(seq) >= 0x8000)
                    {
                        continue;
                    }
                    let local = bridge.pending_claim.take().is_some();
                    bridge.cancel_read();
                    bridge.owner = event.owner;
                    bridge.timestamp = event.selection_timestamp;
                    if event.owner == bridge.window {
                        continue;
                    }
                    bridge.abort_all();
                    if event.owner == x11rb::NONE {
                        let explicit = event.subtype == xfixes::SelectionEvent::SET_SELECTION_OWNER;
                        if explicit && !local && (selection.imported || selection.focused) {
                            selection.republish_on_focus = false;
                            selection.capture = None;
                            selection.cached = None;
                            selection.formats.clear();
                            selection.wayland_closed = None;
                            clipboard.pending = None;
                            clipboard.active = None;
                            clear_data_device_selection(&state.handle, &clipboard.seat);
                        } else if !explicit
                            && selection.imported
                            && let Some(item) = &selection.cached
                        {
                            // Only reclaim a completed copy when the owner disappears.
                            selection.formats = item.formats();
                            bridge.claim(bridge.window, event.timestamp);
                        } else if !local && !selection.formats.is_empty() {
                            selection.republish_on_focus = true;
                        }
                        selection.imported = false;
                        continue;
                    }
                    if !selection.focused || state.shell.locked {
                        // Resync once on focus. Never compete with background clients for ownership.
                        if selection.imported
                            && let Some(item) = &selection.cached
                        {
                            selection.formats = item.formats();
                        }
                        selection.republish_on_focus = !selection.formats.is_empty();
                        selection.imported = false;
                        continue;
                    }
                    selection.imported = true;
                    selection.republish_on_focus = false;
                    selection.wayland_closed = None;
                    selection.capture = None;
                    selection.cached = None;
                    selection.formats.clear();
                    clipboard.pending = None;
                    clipboard.active = None;
                    clear_data_device_selection(&state.handle, &clipboard.seat);
                    let id = clipboard.next;
                    clipboard.next += 1;
                    bridge.start_read(id, event.timestamp)?;
                }
                Event::SelectionNotify(_)
                | Event::PropertyNotify(PropertyNotifyEvent {
                    state: Property::NEW_VALUE,
                    ..
                }) => {
                    let item = bridge.receive(&event)?;
                    if bridge.incoming.is_none()
                        && let Some(formats) =
                            bridge.finish_save(item.as_ref().or(selection.cached.as_ref()))?
                    {
                        selection.imported = false;
                        selection.formats = formats;
                    }
                    if let Some(item) = item {
                        selection.cached = Some(item.clone());
                        clipboard.offer_item(&state.handle, item.clone());
                        clipboard.insert(item);
                    }
                }
                Event::SelectionRequest(request)
                    if request.response_type & 0x80 == 0
                        && request.owner == bridge.window
                        && request.selection == bridge.atoms.CLIPBOARD_MANAGER =>
                {
                    if !selection.focused || state.shell.locked {
                        bridge.notify(request, false)?;
                    } else if let Some(formats) = bridge.manager_request(
                        request,
                        selection.imported,
                        selection.cached.as_ref(),
                    )? {
                        selection.imported = false;
                        selection.formats = formats;
                    }
                }
                Event::SelectionRequest(mut request)
                    if request.response_type & 0x80 == 0
                        && request.owner == bridge.window
                        && request.selection == bridge.atoms.CLIPBOARD =>
                {
                    if request.property == x11rb::NONE {
                        request.property = request.target;
                    }
                    let valid_time = request.time == x11rb::CURRENT_TIME
                        || request.time.wrapping_sub(bridge.timestamp) < (1 << 31);
                    if !selection.focused
                        || state.shell.locked
                        || unavailable
                        || !valid_time
                        || selection.formats.is_empty()
                        || bridge.pending_claim.is_some()
                    {
                        bridge.notify(request, false)?;
                    } else {
                        bridge.request(
                            request,
                            &selection.formats,
                            selection.cached.as_ref(),
                            &clipboard.seat,
                            &clipboard.jobs,
                        )?;
                    }
                }
                Event::PropertyNotify(e)
                    if e.response_type & 0x80 == 0 && e.state == Property::DELETE =>
                {
                    bridge.advance(e.window, e.atom)?;
                }
                Event::DestroyNotify(e) if e.response_type & 0x80 == 0 => {
                    // The requestor is gone. Drop its transfer without sending to a dead window.
                    if let Some(index) = bridge.find(e.window)
                        && let Data::Waiting(token) = bridge.outgoing.swap_remove(index).data
                    {
                        bridge.handle.remove(token);
                    }
                }
                _ => {}
            }
        }
    }
}

impl Bridge {
    fn claim(&mut self, owner: Window, time: Timestamp) {
        if let Ok(cookie) = self
            .conn
            .set_selection_owner(owner, self.atoms.CLIPBOARD, time)
        {
            self.pending_claim = Some(cookie.sequence_number() as u16);
            let _ = self.conn.flush();
        }
    }

    fn find(&self, window: Window) -> Option<usize> {
        self.outgoing
            .iter()
            .position(|t| t.request.requestor == window)
    }

    fn abort(&mut self, index: usize) {
        let transfer = self.outgoing.swap_remove(index);
        match transfer.data {
            Data::Waiting(token) => {
                self.handle.remove(token);
                self.unwatch(transfer.request.requestor);
                let _ = self.notify(transfer.request, false);
            }
            Data::Incremental { .. } => {
                // Let receivers finish waiting without releasing another chunk.
                let _ = self.write(transfer.request, &[]);
                self.unwatch(transfer.request.requestor);
            }
        }
    }

    fn abort_all(&mut self) {
        if self.outgoing.is_empty() {
            return;
        }
        while !self.outgoing.is_empty() {
            self.abort(0);
        }
        let _ = self.conn.flush();
    }

    fn expire(&mut self) {
        if self
            .incoming
            .as_ref()
            .is_some_and(|read| Instant::now() >= read.deadline)
        {
            self.cancel_read();
            let _ = self.conn.flush();
        }
        if self.outgoing.is_empty() {
            return;
        }
        let now = Instant::now();
        for i in (0..self.outgoing.len()).rev() {
            if now >= self.outgoing[i].deadline {
                self.abort(i);
            }
        }
        let _ = self.conn.flush();
    }

    fn notify(&self, request: SelectionRequestEvent, success: bool) -> Result<(), ConnectionError> {
        self.conn.send_event(
            false,
            request.requestor,
            EventMask::NO_EVENT,
            SelectionNotifyEvent {
                response_type: SELECTION_NOTIFY_EVENT,
                sequence: 0,
                time: request.time,
                requestor: request.requestor,
                selection: request.selection,
                target: request.target,
                property: if success {
                    request.property
                } else {
                    x11rb::NONE
                },
            },
        )?;
        Ok(())
    }

    fn request(
        &mut self,
        request: SelectionRequestEvent,
        formats: &[String],
        cached: Option<&Item>,
        seat: &Seat<ServerState>,
        jobs: &Arc<()>,
    ) -> Result<(), ConnectionError> {
        let a = &self.atoms;
        let text = a.utf8_targets();
        let string = Atom::from(AtomEnum::STRING);
        let mut targets = Vec::new();
        if request.target == a.TARGETS {
            targets.reserve(2 + formats.len() + text.len());
            targets.extend([a.TARGETS, a.TIMESTAMP]);
        }
        let mut selected = None;
        for mime in formats {
            let aliases = if mime.eq_ignore_ascii_case("image/png") {
                &[a.PNG][..]
            } else if mime.eq_ignore_ascii_case("image/jpeg") {
                &[a.JPEG][..]
            } else if cached.is_some_and(|item| &item.mime == mime && !item.utf8) {
                &[a.PLAIN][..]
            } else {
                &text[..]
            };
            if request.target == a.TARGETS {
                targets.extend_from_slice(aliases);
                if text_type(mime)
                    && cached
                        .filter(|item| &item.mime == mime)
                        .is_none_or(|item| item.latin1_len().is_some())
                {
                    targets.push(string);
                }
            } else if aliases.contains(&request.target)
                || (request.target == string && text_type(mime))
            {
                selected = Some(mime);
            }
        }
        if request.target == a.TARGETS {
            self.conn.change_property32(
                PropMode::REPLACE,
                request.requestor,
                request.property,
                AtomEnum::ATOM,
                &targets,
            )?;
            return self.notify(request, true);
        }
        if request.target == a.TIMESTAMP {
            self.conn.change_property32(
                PropMode::REPLACE,
                request.requestor,
                request.property,
                AtomEnum::INTEGER,
                &[self.timestamp],
            )?;
            return self.notify(request, true);
        }
        let Some(mime) = selected else {
            return self.notify(request, false);
        };
        if self.outgoing.len() >= 4 || self.find(request.requestor).is_some() {
            return self.notify(request, false);
        }
        if let Some(item) = cached.and_then(|item| item.payload(mime)) {
            return self.deliver(request, item);
        }
        if Arc::strong_count(jobs) > 4 {
            return self.notify(request, false);
        }
        // History may be disabled or hold a different format. Ask the live source only on paste.
        let Ok((rx, tx)) = UnixStream::pair() else {
            return self.notify(request, false);
        };
        if rx.set_nonblocking(true).is_err()
            || !self.watch(request.requestor, EventMask::NO_EVENT)?
        {
            return self.notify(request, false);
        }
        if request_data_device_client_selection(seat, mime.clone(), tx.into()).is_err() {
            self.unwatch(request.requestor);
            return self.notify(request, false);
        }
        let slot = jobs.clone();
        let mut bytes = Vec::new();
        let mime = mime.clone();
        let deadline = Instant::now() + TIMEOUT;
        let token = self.handle.insert_source(
            Generic::new(rx, Interest::READ, Mode::Level),
            move |_, socket, state| {
                let _guard = &slot;
                let Some(bridge) = &mut state.clipboard.x11.bridge else {
                    return Ok(PostAction::Remove);
                };
                if Instant::now() < deadline {
                    // Read at most one X11 chunk per dispatch, even when more data is ready.
                    let mut block = [0; CHUNK];
                    match (&**socket).read(&mut block) {
                        Ok(0) => {
                            if let Some(i) = bridge.find(request.requestor) {
                                bridge.outgoing.swap_remove(i);
                                bridge.unwatch(request.requestor);
                                let item = Item::from_transfer(
                                    0,
                                    mime.clone(),
                                    std::mem::take(&mut bytes),
                                );
                                let _ = bridge.deliver(request, &item);
                                let _ = bridge.conn.flush();
                            }
                            return Ok(PostAction::Remove);
                        }
                        Ok(n) if append_transfer(&mut bytes, &block[..n], ITEM_LIMIT) => {
                            return Ok(PostAction::Continue);
                        }
                        Err(e)
                            if matches!(
                                e.kind(),
                                ErrorKind::WouldBlock | ErrorKind::Interrupted
                            ) =>
                        {
                            return Ok(PostAction::Continue);
                        }
                        _ => {}
                    }
                }
                if let Some(i) = bridge.find(request.requestor) {
                    bridge.outgoing.swap_remove(i);
                    bridge.unwatch(request.requestor);
                    let _ = bridge.notify(request, false);
                    let _ = bridge.conn.flush();
                }
                Ok(PostAction::Remove)
            },
        );
        let Ok(token) = token else {
            self.unwatch(request.requestor);
            return self.notify(request, false);
        };
        self.outgoing.push(Transfer {
            request,
            deadline,
            data: Data::Waiting(token),
        });
        Ok(())
    }

    fn deliver(
        &mut self,
        request: SelectionRequestEvent,
        item: &Item,
    ) -> Result<(), ConnectionError> {
        if text_type(&item.mime) && !item.utf8 && request.target != self.atoms.PLAIN {
            return self.notify(request, false);
        }
        let length = if request.target == Atom::from(AtomEnum::STRING) {
            let Some(length) = item.latin1_len() else {
                return self.notify(request, false);
            };
            length
        } else {
            item.bytes.len()
        };
        if item.bytes.len() <= CHUNK {
            self.write(request, &item.bytes)?;
        } else {
            if !self.watch(request.requestor, EventMask::PROPERTY_CHANGE)? {
                return self.notify(request, false);
            }
            self.conn.change_property32(
                PropMode::REPLACE,
                request.requestor,
                request.property,
                self.atoms.INCR,
                &[length as u32],
            )?;
            self.outgoing.push(Transfer {
                request,
                deadline: Instant::now() + TIMEOUT,
                data: Data::Incremental {
                    bytes: item.bytes.clone(),
                    offset: 0,
                },
            });
        }
        self.notify(request, true)
    }

    fn write(&self, request: SelectionRequestEvent, bytes: &[u8]) -> Result<(), ConnectionError> {
        let kind = if request.target == self.atoms.TEXT {
            self.atoms.UTF8_STRING
        } else {
            request.target
        };
        // deliver() checks representability before the first byte. Convert at most one chunk.
        let mut converted = Vec::new();
        let bytes = if kind == Atom::from(AtomEnum::STRING) && !bytes.is_ascii() {
            let Ok(text) = std::str::from_utf8(bytes) else {
                return self.notify(request, false);
            };
            converted.reserve_exact(bytes.len());
            converted.extend(text.chars().map(|c| c as u8));
            &converted
        } else {
            bytes
        };
        self.conn.change_property8(
            PropMode::REPLACE,
            request.requestor,
            request.property,
            kind,
            bytes,
        )?;
        Ok(())
    }

    fn watch(&self, window: Window, extra: EventMask) -> Result<bool, ConnectionError> {
        // A window destroyed before this subscription will never send DestroyNotify.
        Ok(self
            .conn
            .change_window_attributes(
                window,
                &ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY | extra),
            )?
            .check()
            .is_ok())
    }

    fn unwatch(&self, window: Window) {
        let _ = self.conn.change_window_attributes(
            window,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT),
        );
    }

    fn advance(&mut self, window: Window, property: Atom) -> Result<(), ConnectionError> {
        let Some(index) = self.find(window) else {
            return Ok(());
        };
        let transfer = &self.outgoing[index];
        if property != transfer.request.property {
            return Ok(());
        }
        let Data::Incremental { bytes, offset } = &transfer.data else {
            return Ok(());
        };
        let mut end = (*offset + CHUNK).min(bytes.len());
        if transfer.request.target == Atom::from(AtomEnum::STRING)
            && bytes.get(end).is_some_and(|b| b & 0xc0 == 0x80)
        {
            // Latin-1 characters occupy at most two bytes in the original UTF-8 buffer.
            end -= 1;
        }
        self.write(transfer.request, &bytes[*offset..end])?;
        if end == *offset {
            self.outgoing.swap_remove(index);
            self.unwatch(window);
        } else if let Data::Incremental { offset, .. } = &mut self.outgoing[index].data {
            *offset = end;
        }
        Ok(())
    }
}

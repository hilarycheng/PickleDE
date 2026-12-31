use crate::{ClientState, ServerState, tree::Rect};
use smithay::{
    delegate_data_device, delegate_input_method_manager, delegate_text_input_manager,
    input::{Seat, SeatHandler},
    reexports::{
        rustix::{
            event::{PollFd, PollFlags, Timespec, poll},
            fs::{self, OFlags},
            io::Errno,
        },
        wayland_server::{
            Client, DisplayHandle, Resource, backend::ClientId, protocol::wl_surface::WlSurface,
        },
    },
    wayland::{
        input_method::{InputMethodHandler, InputMethodManagerState, PopupSurface},
        selection::{
            SelectionHandler, SelectionSource, SelectionTarget,
            data_device::{
                ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler,
                request_data_device_client_selection, set_data_device_focus,
                set_data_device_selection,
            },
        },
        text_input::TextInputManagerState,
    },
};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    net::Shutdown,
    os::{fd::OwnedFd, unix::net::UnixStream},
    sync::{
        Arc, OnceLock, Weak,
        atomic::Ordering,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

mod x11;

const ITEM_LIMIT: usize = 4 * 1024 * 1024;
pub const MAX_MIB: u8 = 16;
const MIB: usize = 1024 * 1024;
const COUNT: usize = 32;
pub const MAX_ITEMS: u16 = 256;
const PREVIEW_CHARS: usize = 120;
const TEXT_TYPES: [&str; 6] = [
    "text/plain;charset=utf-8",
    "text/plain;charset=UTF-8",
    "text/plain; charset=utf-8",
    "text/plain; charset=UTF-8",
    "text/plain",
    "UTF8_STRING",
];

fn text_type(mime: &str) -> bool {
    TEXT_TYPES.iter().any(|ty| ty.eq_ignore_ascii_case(mime))
}

fn append_transfer(bytes: &mut Vec<u8>, part: &[u8], limit: usize) -> bool {
    if part.len() > limit.saturating_sub(bytes.len()) {
        return false;
    }
    let end = bytes.len() + part.len();
    if end > bytes.capacity() {
        // Odd-sized chunks can double a nearly full buffer beyond the transfer limit.
        let capacity = end.max(bytes.capacity() * 2).min(limit);
        if bytes.try_reserve_exact(capacity - bytes.len()).is_err() {
            return false;
        }
    }
    bytes.extend_from_slice(part);
    true
}

#[derive(Clone, Debug)]
pub struct Item {
    id: u64,
    mime: String,
    bytes: Arc<Vec<u8>>,
    utf8: bool,
    latin1_len: OnceLock<Option<usize>>,
    // Only a live mixed X selection keeps an image beside its searchable text.
    image: Option<Box<Item>>,
}

impl Item {
    fn from_transfer(id: u64, mime: String, mut bytes: Vec<u8>) -> Self {
        // A final short read can leave nearly half a growing buffer unused.
        // Release that capacity on the reader thread before retaining the entry.
        bytes.shrink_to_fit();
        // Validate on the reader thread so restoring a large entry never scans it.
        let utf8 = text_type(&mime) && std::str::from_utf8(&bytes).is_ok();
        Self {
            id,
            mime,
            bytes: Arc::new(bytes),
            utf8,
            latin1_len: OnceLock::new(),
            image: None,
        }
    }

    fn formats(&self) -> Vec<String> {
        std::iter::once(self.mime.clone())
            .chain(self.image.as_ref().map(|i| i.mime.clone()))
            .collect()
    }

    fn payload(&self, mime: &str) -> Option<&Item> {
        if self.mime == mime || (self.utf8 && TEXT_TYPES.contains(&mime)) {
            Some(self)
        } else {
            self.image.as_deref().filter(|i| i.mime == mime)
        }
    }

    fn offers(&self) -> Vec<String> {
        let mut types = self.formats();
        if self.utf8 {
            for mime in TEXT_TYPES {
                if mime != self.mime {
                    types.push(mime.into());
                }
            }
        }
        types
    }
}

pub struct Clipboard {
    device: DataDeviceState,
    seat: Seat<ServerState>,
    pub x11: x11::Selection,
    focused_client: Option<ClientId>,
    active: Option<Item>,
    offer_serial: u64,
    pending: Option<String>,
    history: VecDeque<Item>,
    history_limit: usize,
    history_items: usize,
    #[cfg(test)]
    heap_trim_requests: usize,
    text_only: bool,
    generation: Arc<()>,
    next: u64,
    sender: SyncSender<Item>,
    receiver: Receiver<Item>,
    readers: Vec<Weak<UnixStream>>,
    jobs: Arc<()>,
    searches: Arc<()>,
    session: Arc<()>,
    pub popup: Option<PopupSurface>,
}

impl Clipboard {
    pub fn new(display: &DisplayHandle, seat: Seat<ServerState>) -> Self {
        TextInputManagerState::new::<ServerState>(display);
        InputMethodManagerState::new::<ServerState, _>(display, |c| {
            c.get_data::<ClientState>()
                .is_some_and(|s| s.ime.load(Ordering::Acquire))
        });
        // Fcitx forwards unhandled keys on the virtual keyboard paired with input-method-v2.
        smithay::wayland::virtual_keyboard::VirtualKeyboardManagerState::new::<ServerState, _>(
            display,
            |c| {
                c.get_data::<ClientState>()
                    .is_some_and(|s| s.ime.load(Ordering::Acquire))
            },
        );
        let (sender, receiver) = mpsc::sync_channel(4);
        Self {
            device: DataDeviceState::new::<ServerState>(display),
            seat,
            x11: x11::Selection::default(),
            focused_client: None,
            active: None,
            offer_serial: 0,
            pending: None,
            history: VecDeque::new(),
            history_limit: usize::from(MAX_MIB) * MIB,
            history_items: COUNT,
            #[cfg(test)]
            heap_trim_requests: 0,
            text_only: false,
            generation: Arc::new(()),
            next: 1,
            sender,
            receiver,
            readers: Vec::new(),
            jobs: Arc::new(()),
            searches: Arc::new(()),
            session: Arc::new(()),
            popup: None,
        }
    }

    pub fn set_focus(&mut self, display: &DisplayHandle, client: Option<Client>) {
        let id = client.as_ref().map(Client::id);
        if self.focused_client != id {
            if self.focused_client.is_some() && self.active.is_some() {
                // Withdraw focus before rotating the serial so the old client never receives it.
                set_data_device_focus(display, &self.seat, None);
                self.refresh_offer(display);
            }
            self.focused_client = id;
            set_data_device_focus(display, &self.seat, client);
        }
    }

    fn offer_item(&mut self, display: &DisplayHandle, item: Item) {
        if item.image.is_some()
            && self.active.as_ref().is_some_and(|old| {
                old.id == item.id && old.image.is_none() && Arc::ptr_eq(&old.bytes, &item.bytes)
            })
        {
            // Adding a second target must not invalidate pending receives of the same text.
            set_data_device_selection(display, &self.seat, item.offers(), self.offer_serial);
            self.active = Some(item);
            return;
        }
        self.active = Some(item);
        self.refresh_offer(display);
    }

    fn refresh_offer(&mut self, display: &DisplayHandle) {
        if let Some(item) = &self.active {
            // A client can keep old wl_data_offer objects. Never attach the payload to them.
            self.offer_serial = self.offer_serial.wrapping_add(1);
            set_data_device_selection(display, &self.seat, item.offers(), self.offer_serial);
        }
    }

    pub fn cancel_transfers(&mut self, display: &DisplayHandle) {
        // Invalidate worker tokens and discard any later replies from the old selection.
        self.x11.focus(false);
        self.set_focus(display, None);
        self.session = Arc::new(());
        self.drain();
        self.cancel_readers();
    }

    fn invalidate_history_jobs(&mut self) {
        // A clear must revoke stale readers and searches without interrupting a paste.
        self.generation = Arc::new(());
        self.cancel_readers();
    }

    fn cancel_readers(&mut self) {
        self.pending = None;
        self.x11.cancel_read();
        (self.sender, self.receiver) = mpsc::sync_channel(4);
        // Wake a blocked read without retaining completed transfers or duplicating descriptors.
        for reader in self.readers.drain(..).filter_map(|weak| weak.upgrade()) {
            let _ = reader.shutdown(Shutdown::Read);
        }
    }

    pub fn clear_history(&mut self) {
        let previous = self.history_bytes();
        self.invalidate_history_jobs();
        self.history.clear();
        self.release_history_pages(previous);
    }

    #[cfg(test)]
    pub fn set_policy(&mut self, mib: Option<u8>, text_only: bool) {
        self.configure(mib, text_only, None);
    }

    pub fn configure(&mut self, mib: Option<u8>, text_only: bool, count: Option<u16>) {
        let items = count.map_or(COUNT, |n| usize::from(n.clamp(1, MAX_ITEMS)));
        let limit = usize::from(mib.unwrap_or(MAX_MIB).min(MAX_MIB)) * MIB;
        let mut previous = 0;
        if items < self.history_items
            || limit < self.history_limit
            || (text_only && !self.text_only)
        {
            self.drain();
            previous = self.history_bytes();
            self.invalidate_history_jobs();
            self.history
                .retain(|item| item.bytes.len() <= limit && (!text_only || text_type(&item.mime)));
        }
        self.history_limit = limit;
        self.history_items = items;
        self.text_only = text_only;
        self.trim_history();
        self.release_history_pages(previous);
    }

    fn release_history_pages(&mut self, previous: usize) {
        // Trimming scans all glibc arenas. Only explicit history changes may request it.
        if previous.saturating_sub(self.history_bytes()) < ITEM_LIMIT {
            return;
        }
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        // SAFETY: malloc_trim is thread-safe and accepts only a padding size.
        unsafe {
            nix::libc::malloc_trim(0);
        }
        #[cfg(test)]
        {
            self.heap_trim_requests += 1;
        }
    }

    fn history_bytes(&self) -> usize {
        self.history.iter().map(|i| i.bytes.len()).sum()
    }

    fn trim_history(&mut self) {
        let mut bytes = self.history_bytes();
        while self.history.len() > self.history_items || bytes > self.history_limit {
            bytes -= self.history.pop_back().unwrap().bytes.len();
        }
    }

    pub fn usage(&mut self) -> String {
        self.drain();
        serde_json::json!({
            "count": self.history.len(),
            "bytes": self.history_bytes(),
            "limit_bytes": self.history_limit,
            "limit_items": self.history_items,
            "text_only": self.text_only,
        })
        .to_string()
    }

    fn insert(&mut self, mut item: Item) {
        item.image = None;
        if item.bytes.is_empty()
            || item.bytes.len() > ITEM_LIMIT.min(self.history_limit)
            || (self.text_only && !text_type(&item.mime))
        {
            return;
        }
        if let Some(index) = self
            .history
            .iter()
            .position(|i| i.mime == item.mime && i.bytes == item.bytes)
        {
            // Selection order is assigned before the transfer workers start.
            if self.history[index].id >= item.id {
                return;
            }
            self.history.remove(index);
        }
        let pos = self.history.partition_point(|i| i.id > item.id);
        self.history.insert(pos, item);
        self.trim_history();
    }

    fn drain(&mut self) {
        while let Ok(item) = self.receiver.try_recv() {
            self.x11.captured(&item);
            self.insert(item)
        }
    }

    // Smithay installs the new offer after the new_selection callback returns.
    pub fn fetch(&mut self, display: &DisplayHandle) {
        let closed = self.x11.source_closed();
        // Check before draining. A finishing reader queues its result before dropping the socket.
        let reading = closed && self.readers.iter().any(|reader| reader.strong_count() != 0);
        if self.history_limit != 0 {
            self.drain();
        }
        if closed {
            self.pending = None;
            if let Some(item) = self.x11.keep_completed_copy(display, &self.seat, reading) {
                self.offer_item(display, item);
            }
            return;
        }
        if self.history_limit == 0 {
            return;
        }
        let Some(mime) = self.pending.take() else {
            return;
        };
        if Arc::strong_count(&self.jobs) > 4 {
            return;
        }
        let Ok((rx, tx)) = UnixStream::pair() else {
            return;
        };
        if request_data_device_client_selection(&self.seat, mime.clone(), tx.into()).is_err() {
            return;
        }
        let rx = Arc::new(rx);
        self.readers.retain(|weak| weak.strong_count() != 0);
        self.readers.push(Arc::downgrade(&rx));
        let slot = self.jobs.clone();
        let session = Arc::downgrade(&self.session);
        let generation = Arc::downgrade(&self.generation);
        let limit = ITEM_LIMIT.min(self.history_limit);
        let sender = self.sender.clone();
        let id = self.next;
        self.next += 1;
        self.x11.reading(id);
        let _ = thread::Builder::new()
            .name("clipboard-read".into())
            .spawn(move || {
                let _guard = slot;
                let mut rx = &*rx;
                let deadline = Instant::now() + Duration::from_secs(3);
                let mut bytes = Vec::new();
                let mut block = [0u8; 8192];
                while session.strong_count() != 0
                    && generation.strong_count() != 0
                    && Instant::now() < deadline
                {
                    if rx
                        .set_read_timeout(Some(deadline.saturating_duration_since(Instant::now())))
                        .is_err()
                    {
                        return;
                    }
                    match rx.read(&mut block) {
                        Ok(0) => {
                            if session.strong_count() != 0 && generation.strong_count() != 0 {
                                let _ = sender.try_send(Item::from_transfer(id, mime, bytes));
                            }
                            return;
                        }
                        Ok(n) if append_transfer(&mut bytes, &block[..n], limit) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        _ => return,
                    }
                }
            });
    }

    pub fn search_snapshot(&mut self) -> Result<Search, &'static str> {
        if Arc::strong_count(&self.searches) > 4 {
            return Err("clipboard busy");
        }
        self.drain();
        Ok(Search {
            history: self.history.clone(),
            session: Arc::downgrade(&self.session),
            generation: Arc::downgrade(&self.generation),
            _slot: self.searches.clone(),
        })
    }

    #[cfg(test)]
    pub fn search(&mut self, query: &str) -> String {
        self.search_snapshot().unwrap().run(query).unwrap()
    }
}

// IPC workers share immutable item bytes. Only the compositor changes the history.
pub struct Search {
    history: VecDeque<Item>,
    session: std::sync::Weak<()>,
    generation: std::sync::Weak<()>,
    _slot: Arc<()>,
}

fn contains_lowercase(text: &str, query: &str) -> bool {
    const BLOCK: usize = 64 * 1024;
    if query.is_empty() {
        return true;
    }
    // Uppercase Greek sigma depends on the letters around it. Fold that case as one string.
    if text.len() <= BLOCK || query.len() > BLOCK / 2 || text.contains('Σ') {
        return text.to_lowercase().contains(query);
    }
    let mut folded = String::with_capacity(BLOCK + query.len());
    let mut rest = text;
    loop {
        let mut n = rest.len().min(BLOCK);
        while !rest.is_char_boundary(n) {
            n -= 1;
        }
        let part = &rest[..n];
        if part.is_ascii() {
            let start = folded.len();
            folded.push_str(part);
            folded[start..].make_ascii_lowercase();
        } else {
            folded.push_str(&part.to_lowercase());
        }
        if folded.contains(query) {
            return true;
        }
        if n == rest.len() {
            return false;
        }
        // Keep only the folded suffix that could match across the next boundary.
        let mut cut = folded.len().saturating_sub(query.len() - 1);
        while !folded.is_char_boundary(cut) {
            cut += 1;
        }
        folded.drain(..cut);
        rest = &rest[n..];
    }
}

impl Search {
    pub fn run(self, query: &str) -> Result<String, &'static str> {
        let query = query.to_lowercase();
        let found: Vec<_> = self
            .history
            .iter()
            .take_while(|_| self.session.strong_count() != 0 && self.generation.strong_count() != 0)
            .filter_map(|item| {
                let text = if text_type(&item.mime) {
                    // A preview needs at most four UTF-8 bytes per character.
                    let len = if query.is_empty() {
                        item.bytes.len().min(4 * PREVIEW_CHARS)
                    } else {
                        item.bytes.len()
                    };
                    String::from_utf8_lossy(&item.bytes[..len])
                } else {
                    std::borrow::Cow::Borrowed(item.mime.as_str())
                };
                contains_lowercase(&text, &query).then(|| {
                    serde_json::json!({
                        "id": item.id, "type": item.mime, "size": item.bytes.len(),
                        "preview": text.chars().take(PREVIEW_CHARS).collect::<String>()
                    })
                })
            })
            .collect();
        let reply = serde_json::Value::Array(found).to_string();
        if self.session.strong_count() == 0 {
            return Err("session locked");
        }
        if self.generation.strong_count() == 0 {
            return Err("clipboard history changed");
        }
        Ok(reply)
    }
}

impl ServerState {
    pub(super) fn clear_unfocused_clipboard(&mut self) {
        // Smithay 0.7 skips focus_changed when the keyboard loses its last surface.
        if self.keyboard.current_focus().is_none() {
            self.focus_changed(&self.clipboard.seat.clone(), None);
        }
    }

    pub fn copy_screenshot(&mut self, bytes: Vec<u8>) {
        let cb = &mut self.clipboard;
        let item = Item::from_transfer(cb.next, "image/png".into(), bytes);
        cb.next += 1;
        cb.pending = None;
        cb.insert(item.clone());
        if self.x11.enabled == Some(true) {
            cb.x11.restore(&item);
        }
        cb.offer_item(&self.handle, item);
    }

    pub fn restore(&mut self, id: u64) -> Result<(), String> {
        if self.shell.locked {
            return Err("session locked".into());
        }
        self.clipboard.drain();
        let item = self
            .clipboard
            .history
            .iter()
            .find(|i| i.id == id)
            .ok_or("clipboard item unavailable")?
            .clone();
        self.clipboard.pending = None;
        if self.x11.enabled == Some(true) {
            self.clipboard.x11.restore(&item);
        }
        self.clipboard.offer_item(&self.handle, item);
        Ok(())
    }
}

impl SelectionHandler for ServerState {
    type SelectionUserData = u64;
    fn new_selection(
        &mut self,
        target: SelectionTarget,
        source: Option<SelectionSource>,
        _: Seat<Self>,
    ) {
        if self.shell.locked || target != SelectionTarget::Clipboard {
            return;
        }
        self.clipboard.active = None;
        if self.clipboard.history_limit == 0 && self.x11.enabled != Some(true) {
            return;
        }
        let types = source.map(|s| s.mime_types()).unwrap_or_default();
        if self.x11.enabled == Some(true) {
            // Smithay accepts set_selection only from the focused client.
            let closed = self
                .keyboard
                .current_focus()
                .and_then(|s| s.client())
                .and_then(|client| {
                    let data = client.get_data::<ClientState>()?;
                    Some(data.clipboard_closed.get_or_init(Default::default).clone())
                });
            self.clipboard.x11.offer(&types, closed);
        }
        if self.clipboard.history_limit == 0 {
            return;
        }
        self.clipboard.pending = ["image/png", "image/jpeg"]
            .into_iter()
            .filter(|_| !self.clipboard.text_only)
            .chain(TEXT_TYPES)
            .find_map(|mime| types.iter().find(|s| s.eq_ignore_ascii_case(mime)).cloned());
    }
    fn send_selection(
        &mut self,
        target: SelectionTarget,
        mime: String,
        fd: OwnedFd,
        _: Seat<Self>,
        serial: &u64,
    ) {
        let Some(item) = self
            .clipboard
            .active
            .as_ref()
            .and_then(|offer| offer.payload(&mime))
        else {
            return;
        };
        if self.shell.locked
            || target != SelectionTarget::Clipboard
            || *serial != self.clipboard.offer_serial
            || Arc::strong_count(&self.clipboard.jobs) > 4
        {
            return;
        }
        let slot = self.clipboard.jobs.clone();
        let session = Arc::downgrade(&self.clipboard.session);
        let bytes = item.bytes.clone();
        let _ = thread::Builder::new()
            .name("clipboard-send".into())
            .spawn(move || {
                let _guard = slot;
                let Ok(flags) = fs::fcntl_getfl(&fd) else {
                    return;
                };
                if fs::fcntl_setfl(&fd, flags | OFlags::NONBLOCK).is_err() {
                    return;
                }
                let mut out = std::fs::File::from(fd);
                let mut rest = &bytes[..];
                let limit = Instant::now() + Duration::from_secs(3);
                while !rest.is_empty() && Instant::now() < limit && session.strong_count() != 0 {
                    match out.write(rest) {
                        Ok(0) => return,
                        Ok(n) => rest = &rest[n..],
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            // Wake as soon as the receiver drains the pipe. Recheck lock state within 5 ms.
                            let mut ready = [PollFd::new(&out, PollFlags::OUT)];
                            let remaining = limit.saturating_duration_since(Instant::now());
                            let wait = Timespec::try_from(remaining.min(Duration::from_millis(5)))
                                .unwrap();
                            match poll(&mut ready, Some(&wait)) {
                                Ok(0) | Err(Errno::INTR) => continue,
                                Ok(_) if ready[0].revents().contains(PollFlags::OUT) => continue,
                                _ => return,
                            }
                        }
                        Err(_) => return,
                    }
                }
            });
    }
}
impl ClientDndGrabHandler for ServerState {}
impl ServerDndGrabHandler for ServerState {}
impl DataDeviceHandler for ServerState {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.clipboard.device
    }
}
impl InputMethodHandler for ServerState {
    fn new_popup(&mut self, p: PopupSurface) {
        self.clipboard.popup = Some(p);
        self.repaint = true
    }
    fn dismiss_popup(&mut self, _: PopupSurface) {
        self.clipboard.popup = None;
        self.repaint = true
    }
    fn popup_repositioned(&mut self, p: PopupSurface) {
        self.clipboard.popup = Some(p);
        self.repaint = true
    }
    fn parent_geometry(&self, parent: &WlSurface) -> Rect {
        self.shell
            .views
            .iter()
            .find(|v| v.surface == *parent)
            .map(|v| v.rect)
            .unwrap_or_default()
    }
}
delegate_data_device!(ServerState);
delegate_input_method_manager!(ServerState);
smithay::delegate_virtual_keyboard_manager!(ServerState);
delegate_text_input_manager!(ServerState);

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::reexports::wayland_server::Display;

    #[test]
    fn replacing_a_clipboard_offer_releases_its_unlisted_bytes() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let item = Item::from_transfer(1, "image/png".into(), vec![1; MIB]);
        let bytes = Arc::downgrade(&item.bytes);
        state.clipboard.insert(item.clone());
        state.clipboard.offer_item(&display.handle(), item);
        let serial = state.clipboard.offer_serial;
        state.clipboard.clear_history();
        assert!(bytes.upgrade().is_some());
        state.clipboard.offer_item(
            &display.handle(),
            Item::from_transfer(2, "text/plain".into(), b"new".to_vec()),
        );
        assert_ne!(serial, state.clipboard.offer_serial);
        assert!(bytes.upgrade().is_none());
    }

    #[test]
    fn only_large_explicit_clipboard_history_removals_request_heap_trimming() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let clipboard = &mut state.clipboard;
        let image = |id, len| Item::from_transfer(id, "image/png".into(), vec![id as u8; len]);
        clipboard.insert(image(1, ITEM_LIMIT - 1));
        clipboard.clear_history();
        for id in 2..=6 {
            clipboard.insert(image(id, ITEM_LIMIT));
        }
        assert_eq!(clipboard.history_bytes(), 4 * ITEM_LIMIT);
        assert_eq!(clipboard.heap_trim_requests, 0);

        let oldest = Arc::downgrade(&clipboard.history.back().unwrap().bytes);
        let current = clipboard.history.front().unwrap().clone();
        clipboard.offer_item(&display.handle(), current);
        clipboard.set_policy(Some(12), false);
        assert_eq!(clipboard.history_bytes(), 3 * ITEM_LIMIT);
        assert!(oldest.upgrade().is_none());
        assert_eq!(clipboard.heap_trim_requests, 1);
        clipboard.set_policy(Some(16), false);
        clipboard.set_policy(Some(12), false);
        assert_eq!(clipboard.heap_trim_requests, 1);

        clipboard.clear_history();
        clipboard.clear_history();
        assert_eq!(clipboard.heap_trim_requests, 2);
        assert_eq!(clipboard.active.as_ref().unwrap().bytes.len(), ITEM_LIMIT);
        clipboard.insert(image(7, ITEM_LIMIT));
        clipboard.set_policy(Some(12), true);
        assert_eq!(clipboard.heap_trim_requests, 3);
        assert_eq!(clipboard.history_bytes(), 0);
    }

    #[test]
    fn clipboard_capacity_stays_bounded_for_uneven_transfers() {
        for (limit, chunk) in [(ITEM_LIMIT, 60_000), (MIB, 7_001)] {
            let mut bytes = Vec::new();
            let block = vec![42; chunk];
            while bytes.len() < limit {
                let part = &block[..chunk.min(limit - bytes.len())];
                assert!(append_transfer(&mut bytes, part, limit));
                assert!(bytes.capacity() <= limit);
            }
            assert!(!append_transfer(&mut bytes, b"!", limit));
            assert_eq!(bytes.len(), limit);
            assert!(bytes.iter().all(|b| *b == 42));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn headless_workload_clipboard_pastes_a_full_item_through_a_small_pipe() {
        use smithay::reexports::rustix::pipe::{PipeFlags, fcntl_setpipe_size, pipe_with};

        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let (reader, writer) = pipe_with(PipeFlags::CLOEXEC).unwrap();
        let capacity = fcntl_setpipe_size(&writer, 4096).unwrap();
        let bytes = (0..ITEM_LIMIT).map(|i| (i % 251) as u8).collect();
        let item = Item::from_transfer(1, "image/png".into(), bytes);
        state.clipboard.offer_item(&display.handle(), item.clone());
        let serial = state.clipboard.offer_serial;
        let start = Instant::now();
        state.send_selection(
            SelectionTarget::Clipboard,
            item.mime.clone(),
            writer,
            state.clipboard.seat.clone(),
            &serial,
        );
        let mut received = Vec::with_capacity(ITEM_LIMIT);
        std::fs::File::from(reader)
            .read_to_end(&mut received)
            .unwrap();
        eprintln!(
            "Clipboard paste: {} bytes, {capacity}-byte pipe, {:?}",
            received.len(),
            start.elapsed()
        );
        assert_eq!(received.len(), ITEM_LIMIT);
        assert!(received == *item.bytes);
    }

    #[test]
    fn restored_clipboard_offers_only_compatible_types() {
        for ty in ["text/plain", "text/plain; charset=UTF-8", "UTF8_STRING"] {
            let item = Item::from_transfer(1, ty.into(), "Hello Ω".as_bytes().to_vec());
            let offers = item.offers();
            assert_eq!(offers[0], ty);
            for alias in TEXT_TYPES {
                assert_eq!(offers.iter().filter(|s| *s == alias).count(), 1);
            }
        }
        let invalid = Item::from_transfer(2, "text/plain".into(), vec![0xff]);
        assert_eq!(invalid.offers(), ["text/plain"]);
        let image = Item::from_transfer(3, "image/png".into(), vec![0]);
        assert_eq!(image.offers(), ["image/png"]);
    }

    #[test]
    fn clipboard_search_shares_bytes_and_revokes_pending_results_on_lock() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let bytes = Arc::new(b"Private sample".to_vec());
        state.clipboard.insert(Item {
            id: 1,
            mime: "text/plain".into(),
            bytes: bytes.clone(),
            utf8: true,
            latin1_len: OnceLock::new(),
            image: None,
        });
        let mut jobs: Vec<_> = (0..4)
            .map(|_| state.clipboard.search_snapshot().unwrap())
            .collect();
        assert_eq!(Arc::strong_count(&bytes), 6);
        assert!(matches!(
            state.clipboard.search_snapshot(),
            Err("clipboard busy")
        ));
        let search = jobs.pop().unwrap();
        let result = thread::spawn(move || search.run("SAMPLE"))
            .join()
            .unwrap()
            .unwrap();
        assert!(result.contains("Private sample"));
        jobs.push(state.clipboard.search_snapshot().unwrap());
        state.isolate();
        for search in jobs {
            assert_eq!(search.run("sample"), Err("session locked"));
        }
        assert_eq!(Arc::strong_count(&bytes), 2);
    }

    #[test]
    fn clearing_or_disabling_history_keeps_an_in_progress_paste() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let (mut reader, writer) = UnixStream::pair().unwrap();
        reader
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let item = Item::from_transfer(1, "image/png".into(), vec![42; MIB]);
        state.clipboard.insert(item.clone());
        state.clipboard.offer_item(&display.handle(), item.clone());
        let serial = state.clipboard.offer_serial;
        state.send_selection(
            SelectionTarget::Clipboard,
            item.mime.clone(),
            writer.into(),
            state.clipboard.seat.clone(),
            &serial,
        );
        let mut received = vec![0; MIB];
        reader.read_exact(&mut received[..1]).unwrap();
        state.clipboard.clear_history();
        state.clipboard.set_policy(Some(0), true);
        reader.read_exact(&mut received[1..]).unwrap();
        assert!(received == *item.bytes);
        assert_eq!(state.clipboard.search(""), "[]");
    }

    #[test]
    fn locking_cancels_blocked_clipboard_transfers_but_keeps_completed_history() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let item = Item {
            id: 1,
            mime: "text/plain".into(),
            bytes: Arc::new(b"private".to_vec()),
            utf8: true,
            latin1_len: OnceLock::new(),
            image: None,
        };
        state.clipboard.insert(item.clone());
        state.clipboard.pending = Some("text/plain".into());
        let old_sender = state.clipboard.sender.clone();
        let (mut reader, mut writer) = UnixStream::pair().unwrap();
        writer.set_nonblocking(true).unwrap();
        // Fill the socket before requesting the selection so delivery must wait.
        let mut filled = 0;
        loop {
            match writer.write(&[0; 8192]) {
                Ok(n) if n > 0 => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                other => panic!("unexpected socket write: {other:?}"),
            }
            assert!(filled <= ITEM_LIMIT);
        }
        state.clipboard.offer_item(&display.handle(), item.clone());
        let serial = state.clipboard.offer_serial;
        state.send_selection(
            SelectionTarget::Clipboard,
            item.mime.clone(),
            writer.into(),
            state.clipboard.seat.clone(),
            &serial,
        );
        state.isolate();
        reader
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut received = Vec::new();
        reader.read_to_end(&mut received).unwrap();
        assert_eq!(received.len(), filled);
        assert!(state.clipboard.pending.is_none());
        assert!(old_sender.try_send(Item { id: 2, ..item }).is_err());
        state.clipboard.drain();
        assert_eq!(state.clipboard.history.len(), 1);
        assert_eq!(state.clipboard.history[0].id, 1);
    }

    #[test]
    fn delayed_duplicate_cannot_replace_a_newer_clipboard_id() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let item = |id, text: &str| Item {
            id,
            mime: "text/plain".into(),
            bytes: Arc::new(text.as_bytes().to_vec()),
            utf8: true,
            latin1_len: OnceLock::new(),
            image: None,
        };
        for entry in [item(2, "other"), item(3, "repeat")] {
            state.clipboard.sender.try_send(entry).unwrap();
        }
        let menu: serde_json::Value =
            serde_json::from_str(&state.clipboard.search("repeat")).unwrap();
        assert_eq!(menu[0]["id"], 3);
        state.clipboard.sender.try_send(item(1, "repeat")).unwrap();
        state.restore(3).unwrap();
        assert_eq!(state.clipboard.history.len(), 2);
        assert_eq!(state.clipboard.history[0].id, 3);
        state.clipboard.insert(item(4, "repeat"));
        assert_eq!(state.clipboard.history.len(), 2);
        assert_eq!(state.clipboard.history[0].id, 4);
        assert_eq!(state.clipboard.history[1].id, 2);
    }

    #[test]
    fn headless_workload_clipboard_previews_keep_full_text_search() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let clipboard = &mut state.clipboard;
        let prefix = "🍋".repeat(120);
        for id in 1..=4 {
            let mut bytes = prefix.as_bytes().to_vec();
            bytes.resize(ITEM_LIMIT - 2, b'x');
            bytes.extend([b'X', b'0' + id as u8]);
            clipboard.insert(Item {
                id,
                mime: "text/plain".into(),
                bytes: Arc::new(bytes),
                utf8: true,
                latin1_len: OnceLock::new(),
                image: None,
            });
        }
        let start = Instant::now();
        let listing = clipboard.search("");
        println!(
            "headless clipboard: 16 MiB list in {:.1} us",
            start.elapsed().as_secs_f64() * 1e6
        );
        let menu: serde_json::Value = serde_json::from_str(&listing).unwrap();
        assert_eq!(menu.as_array().unwrap().len(), 4);
        assert_eq!(menu[0]["preview"], prefix);
        assert_eq!(menu[0]["size"], ITEM_LIMIT);
        let found: serde_json::Value = serde_json::from_str(&clipboard.search("x2")).unwrap();
        assert_eq!(found.as_array().unwrap().len(), 1);
        assert_eq!(found[0]["id"], 2);
        assert_eq!(found[0]["preview"], prefix);
    }

    #[test]
    fn retained_items_release_growth_capacity_and_search_preserves_unicode_case() {
        let mut payload = Vec::with_capacity(ITEM_LIMIT);
        payload.resize(ITEM_LIMIT / 2 + 1, b'a');
        let item = Item::from_transfer(1, "text/plain".into(), payload);
        assert_eq!(item.bytes.capacity(), item.bytes.len());
        let mut text = "A".repeat(64 * 1024 - 1);
        text.push_str("ΟΣ Καφές 檔案");
        for query in ["ος", "οσ", "καφές", "檔案", "missing"] {
            assert_eq!(
                contains_lowercase(&text, query),
                text.to_lowercase().contains(query)
            );
        }
        assert!(!contains_lowercase(&"A".repeat(65537), "檔案"));
        let mut mixed = "檔".repeat(21_845);
        mixed.push_str("案İÉ🖥ABC");
        for query in ["檔案", "檔案i\u{307}é", "🖥abc", "i", "檔🖥", "a"] {
            assert_eq!(
                contains_lowercase(&mixed, query),
                mixed.to_lowercase().contains(query)
            );
        }
        assert!(contains_lowercase("", ""));
    }

    #[test]
    fn headless_workload_large_clipboard_search() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let mut bytes = vec![b'X'; ITEM_LIMIT];
        let needle = b"late-NEEDLE";
        let offset = 64 * 1024 - 4;
        bytes[offset..offset + needle.len()].copy_from_slice(needle);
        let tail = ITEM_LIMIT - needle.len();
        bytes[tail..].copy_from_slice(b"last-NEEDLE");
        state
            .clipboard
            .insert(Item::from_transfer(1, "text/plain".into(), bytes));
        let high_water = || {
            std::fs::read_to_string("/proc/self/status")
                .ok()?
                .lines()
                .find(|line| line.starts_with("VmHWM:"))?
                .split_whitespace()
                .nth(1)?
                .parse::<u64>()
                .ok()
        };
        let before = high_water();
        let start = Instant::now();
        for (query, matches) in [("LATE-neEDle", 1), ("Last-NEEDLE", 1), ("absent", 0)] {
            let result: serde_json::Value =
                serde_json::from_str(&state.clipboard.search(query)).unwrap();
            assert_eq!(result.as_array().unwrap().len(), matches);
        }
        let elapsed = start.elapsed();
        if let (Some(before), Some(after)) = (before, high_water()) {
            println!(
                "headless 4 MiB clipboard: three searches in {:.1} ms, resident peak increase {} KiB",
                elapsed.as_secs_f64() * 1000.,
                after.saturating_sub(before)
            );
        }
    }

    #[test]
    fn history_limits_revoke_stale_jobs_but_keep_the_active_selection() {
        let d = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&d.handle()).unwrap();
        let history = &mut state.clipboard;
        let text = |id| Item::from_transfer(id, "text/plain".into(), vec![id as u8; MIB]);
        for id in 1..=3 {
            history.insert(text(id));
        }
        history.insert(Item::from_transfer(4, "image/png".into(), vec![1]));
        let old_search = history.search_snapshot().unwrap();
        let sender = history.sender.clone();
        let session = Arc::downgrade(&history.session);
        history.pending = Some("image/jpeg".into());
        history.set_policy(Some(2), true);
        assert_eq!(old_search.run(""), Err("clipboard history changed"));
        assert!(sender.try_send(text(5)).is_err());
        assert!(history.pending.is_none());
        assert_eq!(history.history_bytes(), 2 * MIB);
        assert_eq!(history.history.front().unwrap().id, 3);
        assert_eq!(history.history.back().unwrap().id, 2);
        history.insert(Item::from_transfer(6, "image/jpeg".into(), vec![1]));
        history.insert(Item::from_transfer(
            7,
            "text/plain".into(),
            vec![1; 2 * MIB + 1],
        ));
        assert_eq!(history.history.front().unwrap().id, 3);
        let search = history.search_snapshot().unwrap();
        let sender = history.sender.clone();
        history.clear_history();
        assert_eq!(search.run(""), Err("clipboard history changed"));
        assert!(sender.try_send(text(8)).is_err());
        assert!(session.upgrade().is_some());
        history.insert(text(9));
        history.set_policy(Some(0), false);
        history.insert(text(10));
        assert_eq!(history.search(""), "[]");
        history.set_policy(None, false);
        history.insert(text(11));
        assert_eq!(history.history.len(), 1);
        assert_eq!(history.history.front().unwrap().id, 11);
    }

    #[test]
    fn history_limits_item_size_count_and_total_bytes() {
        let d = Display::<ServerState>::new().unwrap();
        let mut s = ServerState::new(&d.handle()).unwrap();
        let history = &mut s.clipboard;
        for id in 1..=40 {
            history.insert(Item {
                id,
                mime: "text/plain".into(),
                bytes: Arc::new(vec![id as u8]),
                utf8: true,
                latin1_len: OnceLock::new(),
                image: None,
            });
        }
        assert_eq!(history.history.len(), COUNT);
        assert_eq!(history.history.back().unwrap().id, 9);
        for id in 41..=46 {
            history.insert(Item {
                id,
                mime: "image/png".into(),
                bytes: Arc::new(vec![id as u8; ITEM_LIMIT]),
                utf8: false,
                latin1_len: OnceLock::new(),
                image: None,
            });
        }
        history.insert(Item {
            id: 47,
            mime: "image/png".into(),
            bytes: Arc::new(vec![0; ITEM_LIMIT + 1]),
            utf8: false,
            latin1_len: OnceLock::new(),
            image: None,
        });
        assert_eq!(history.history.len(), 4);
        assert_eq!(history.history.front().unwrap().id, 46);
    }
}

#[test]
fn history_item_limit_revokes_search_and_preserves_paste() {
    let d = smithay::reexports::wayland_server::Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&d.handle()).unwrap();
    let history = &mut state.clipboard;
    let item = |id| Item::from_transfer(id, "text/plain".into(), vec![id as u8; MIB]);
    history.configure(Some(2), false, Some(3));
    for id in [1, 3, 2] {
        history.insert(item(id));
    }
    assert_eq!(
        history.history.iter().map(|x| x.id).collect::<Vec<_>>(),
        [3, 2]
    );
    history.offer_item(&d.handle(), item(3));
    let snapshot = history.search_snapshot().unwrap();
    history.configure(Some(16), false, Some(1));
    assert!(snapshot.run("").is_err());
    assert_eq!(history.history.len(), 1);
    assert_eq!(history.history[0].id, 3);
    history.configure(Some(0), false, Some(256));
    history.insert(item(4));
    assert_eq!(history.history_bytes(), 0);
    assert_eq!(history.active.as_ref().unwrap().bytes[0], 3);
    history.configure(None, false, Some(u16::MAX));
    for id in 1u64..=300 {
        history.insert(Item::from_transfer(
            id,
            "text/plain".into(),
            id.to_string().into_bytes(),
        ));
    }
    assert_eq!(history.history.len(), 256);
    assert_eq!(history.history.back().unwrap().id, 45);
}

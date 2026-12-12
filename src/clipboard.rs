use crate::{ClientState, ServerState, tree::Rect};
use smithay::{
    delegate_data_device, delegate_input_method_manager, delegate_text_input_manager,
    input::Seat,
    reexports::{
        rustix::fs::{self, OFlags},
        wayland_server::{DisplayHandle, protocol::wl_surface::WlSurface},
    },
    wayland::{
        input_method::{InputMethodHandler, InputMethodManagerState, PopupSurface},
        selection::{
            SelectionHandler, SelectionSource, SelectionTarget,
            data_device::{
                ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler,
                request_data_device_client_selection, set_data_device_selection,
            },
        },
        text_input::TextInputManagerState,
    },
};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    sync::{
        Arc,
        atomic::Ordering,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

const ITEM_LIMIT: usize = 4 * 1024 * 1024;
const HISTORY_LIMIT: usize = 16 * 1024 * 1024;
const COUNT: usize = 32;

#[derive(Clone, Debug)]
pub struct Item {
    id: u64,
    mime: String,
    bytes: Arc<Vec<u8>>,
}

pub struct Clipboard {
    device: DataDeviceState,
    seat: Seat<ServerState>,
    pending: Option<String>,
    history: VecDeque<Item>,
    next: u64,
    sender: SyncSender<Item>,
    receiver: Receiver<Item>,
    jobs: Arc<()>,
    pub popup: Option<PopupSurface>,
}

impl Clipboard {
    pub fn new(display: &DisplayHandle, seat: Seat<ServerState>) -> Self {
        TextInputManagerState::new::<ServerState>(display);
        InputMethodManagerState::new::<ServerState, _>(display, |c| {
            c.get_data::<ClientState>()
                .is_some_and(|s| s.ime.load(Ordering::Acquire))
        });
        let (sender, receiver) = mpsc::sync_channel(4);
        Self {
            device: DataDeviceState::new::<ServerState>(display),
            seat,
            pending: None,
            history: VecDeque::new(),
            next: 1,
            sender,
            receiver,
            jobs: Arc::new(()),
            popup: None,
        }
    }

    fn insert(&mut self, item: Item) {
        if item.bytes.is_empty() || item.bytes.len() > ITEM_LIMIT {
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
        while self.history.len() > COUNT
            || self.history.iter().map(|i| i.bytes.len()).sum::<usize>() > HISTORY_LIMIT
        {
            self.history.pop_back();
        }
    }

    fn drain(&mut self) {
        while let Ok(item) = self.receiver.try_recv() {
            self.insert(item)
        }
    }

    // Smithay installs the new offer after the new_selection callback returns.
    pub fn fetch(&mut self) {
        self.drain();
        let Some(mime) = self.pending.take() else {
            return;
        };
        if Arc::strong_count(&self.jobs) > 4 {
            return;
        }
        let Ok((mut rx, tx)) = UnixStream::pair() else {
            return;
        };
        if request_data_device_client_selection(&self.seat, mime.clone(), tx.into()).is_err() {
            return;
        }
        let slot = self.jobs.clone();
        let sender = self.sender.clone();
        let id = self.next;
        self.next += 1;
        let _ = thread::Builder::new()
            .name("clipboard-read".into())
            .spawn(move || {
                let _guard = slot;
                let deadline = Instant::now() + Duration::from_secs(3);
                let mut bytes = Vec::new();
                let mut block = [0u8; 8192];
                while Instant::now() < deadline {
                    if rx
                        .set_read_timeout(Some(deadline.saturating_duration_since(Instant::now())))
                        .is_err()
                    {
                        return;
                    }
                    match rx.read(&mut block) {
                        Ok(0) => {
                            let _ = sender.try_send(Item {
                                id,
                                mime,
                                bytes: Arc::new(bytes),
                            });
                            return;
                        }
                        Ok(n) if bytes.len() + n <= ITEM_LIMIT => {
                            bytes.extend_from_slice(&block[..n])
                        }
                        _ => return,
                    }
                }
            });
    }

    pub fn search(&mut self, query: &str) -> String {
        self.drain();
        let query = query.to_lowercase();
        let found:Vec<_>=self.history.iter().filter_map(|item|{
            let text=if item.mime.starts_with("text/")||item.mime=="UTF8_STRING"{
                String::from_utf8_lossy(&item.bytes).into_owned()
            }else{item.mime.clone()};
            text.to_lowercase().contains(&query).then(||serde_json::json!({
                "id":item.id,"type":item.mime,"size":item.bytes.len(),"preview":text.chars().take(120).collect::<String>()
            }))
        }).collect();
        serde_json::Value::Array(found).to_string()
    }
}

impl ServerState {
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
        set_data_device_selection(
            &self.handle,
            &self.clipboard.seat,
            vec![item.mime.clone()],
            item,
        );
        Ok(())
    }
}

impl SelectionHandler for ServerState {
    type SelectionUserData = Item;
    fn new_selection(
        &mut self,
        target: SelectionTarget,
        source: Option<SelectionSource>,
        _: Seat<Self>,
    ) {
        if self.shell.locked || target != SelectionTarget::Clipboard {
            return;
        }
        let types = source.map(|s| s.mime_types()).unwrap_or_default();
        self.clipboard.pending = [
            "image/png",
            "image/jpeg",
            "text/plain;charset=utf-8",
            "text/plain",
            "UTF8_STRING",
        ]
        .into_iter()
        .find_map(|mime| types.iter().find(|s| s.eq_ignore_ascii_case(mime)).cloned());
    }
    fn send_selection(
        &mut self,
        _: SelectionTarget,
        mime: String,
        fd: OwnedFd,
        _: Seat<Self>,
        item: &Item,
    ) {
        if self.shell.locked || mime != item.mime || Arc::strong_count(&self.clipboard.jobs) > 4 {
            return;
        }
        let slot = self.clipboard.jobs.clone();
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
                while !rest.is_empty() && Instant::now() < limit {
                    match out.write(rest) {
                        Ok(0) => return,
                        Ok(n) => rest = &rest[n..],
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5))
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
delegate_text_input_manager!(ServerState);

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::reexports::wayland_server::Display;

    #[test]
    fn delayed_duplicate_cannot_replace_a_newer_clipboard_id() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let item = |id, text: &str| Item {
            id,
            mime: "text/plain".into(),
            bytes: Arc::new(text.as_bytes().to_vec()),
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
    fn history_limits_item_size_count_and_total_bytes() {
        let d = Display::<ServerState>::new().unwrap();
        let mut s = ServerState::new(&d.handle()).unwrap();
        let history = &mut s.clipboard;
        for id in 1..=40 {
            history.insert(Item {
                id,
                mime: "text/plain".into(),
                bytes: Arc::new(vec![id as u8]),
            });
        }
        assert_eq!(history.history.len(), COUNT);
        assert_eq!(history.history.back().unwrap().id, 9);
        for id in 41..=46 {
            history.insert(Item {
                id,
                mime: "image/png".into(),
                bytes: Arc::new(vec![id as u8; ITEM_LIMIT]),
            });
        }
        history.insert(Item {
            id: 47,
            mime: "image/png".into(),
            bytes: Arc::new(vec![0; ITEM_LIMIT + 1]),
        });
        assert_eq!(history.history.len(), 4);
        assert_eq!(history.history.front().unwrap().id, 46);
    }
}

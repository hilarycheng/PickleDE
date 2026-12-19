use super::*;
use std::os::unix::net::UnixStream;
use wayland_client::{
    event_created_child,
    protocol::{
        wl_data_device as dd, wl_data_device_manager as dm, wl_data_offer as offer,
        wl_data_source as source,
    },
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3 as tm, zwp_text_input_v3 as text,
};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_manager_v2 as im, zwp_input_method_v2 as ime,
};

#[derive(Default)]
pub(super) struct Transfer {
    manager: Option<dm::WlDataDeviceManager>,
    device: Option<dd::WlDataDevice>,
    selection: Option<offer::WlDataOffer>,
    held_writers: Option<Vec<std::fs::File>>,
    dropped: bool,
    drag: Option<offer::WlDataOffer>,
    pub serial: u32,
    tm: Option<tm::ZwpTextInputManagerV3>,
    im: Option<im::ZwpInputMethodManagerV2>,
    input: Option<text::ZwpTextInputV3>,
    method: Option<ime::ZwpInputMethodV2>,
    committed: String,
    activated: bool,
    serial_ime: u32,
}

impl Transfer {
    pub(super) fn global(
        &mut self,
        registry: &wl_registry::WlRegistry,
        name: u32,
        interface: &str,
        version: u32,
        q: &QueueHandle<State>,
    ) {
        match interface {
            "wl_data_device_manager" => {
                self.manager = Some(registry.bind(name, version.min(3), q, ()))
            }
            "zwp_text_input_manager_v3" => self.tm = Some(registry.bind(name, 1, q, ())),
            "zwp_input_method_manager_v2" => self.im = Some(registry.bind(name, 1, q, ())),
            _ => {}
        }
    }
}
impl XdgClient {
    pub fn transfers(&mut self, method: bool) {
        let seat = self.state.seat.as_ref().unwrap();
        let t = &mut self.state.transfer;
        let q = &self.queue.handle();
        t.device = Some(t.manager.as_ref().unwrap().get_data_device(seat, q, ()));
        if method {
            t.method = Some(t.im.as_ref().unwrap().get_input_method(seat, q, ()));
        } else {
            assert!(t.im.is_none());
            t.input = Some(t.tm.as_ref().unwrap().get_text_input(seat, q, ()));
        }
    }
    pub fn copy(&self, mime: &str, bytes: &[u8], drag: Option<&wl_surface::WlSurface>) {
        let t = &self.state.transfer;
        let source = t
            .manager
            .as_ref()
            .unwrap()
            .create_data_source(&self.queue.handle(), bytes.to_vec());
        source.offer(mime.into());
        let device = t.device.as_ref().unwrap();
        if let Some(origin) = drag {
            source.set_actions(dm::DndAction::Copy);
            device.start_drag(Some(&source), origin, None, t.serial);
        } else {
            device.set_selection(Some(&source), t.serial)
        }
    }
    pub fn hold_copy_writers(&mut self) {
        self.state.transfer.held_writers = Some(Vec::new());
    }
    pub fn take_copy_writers(&mut self) -> Vec<std::fs::File> {
        self.state.transfer.held_writers.take().unwrap()
    }
    pub fn has_selection(&self) -> bool {
        self.state.transfer.selection.is_some()
    }
    pub fn take_selection_offer(&mut self) -> offer::WlDataOffer {
        self.state.transfer.selection.take().unwrap()
    }
    pub fn receive(&self, mime: &str, drag: bool) -> UnixStream {
        let t = &self.state.transfer;
        let offer = if drag {
            assert!(t.dropped);
            t.drag.as_ref()
        } else {
            t.selection.as_ref()
        }
        .unwrap();
        let (rx, tx) = UnixStream::pair().unwrap();
        rx.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        offer.receive(mime.into(), tx.as_fd());
        if drag {
            offer.finish()
        }
        rx
    }
    pub fn send_text(&self, content: &str) {
        let t = &self.state.transfer;
        assert!(t.activated);
        let method = t.method.as_ref().unwrap();
        method.commit_string(content.into());
        method.commit(t.serial_ime);
    }
    pub fn committed(&self) -> &str {
        &self.state.transfer.committed
    }
}

impl Dispatch<dd::WlDataDevice, ()> for State {
    event_created_child!(State,dd::WlDataDevice,[dd::EVT_DATA_OFFER_OPCODE=>(offer::WlDataOffer,())]);
    fn event(
        state: &mut Self,
        _: &dd::WlDataDevice,
        e: dd::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            dd::Event::Selection { id } => {
                if let Some(previous) = std::mem::replace(&mut state.transfer.selection, id) {
                    previous.destroy();
                }
            }
            dd::Event::Enter {
                serial,
                id: Some(offer),
                ..
            } => {
                offer.accept(serial, Some("text/plain".into()));
                offer.set_actions(dm::DndAction::Copy, dm::DndAction::Copy);
                state.transfer.drag = Some(offer);
            }
            dd::Event::Drop => state.transfer.dropped = true,
            _ => {}
        }
    }
}
impl Dispatch<source::WlDataSource, Vec<u8>> for State {
    fn event(
        state: &mut Self,
        _: &source::WlDataSource,
        e: source::Event,
        bytes: &Vec<u8>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let source::Event::Send { fd, .. } = e {
            let mut writer = std::fs::File::from(fd);
            writer.write_all(bytes).unwrap();
            if let Some(held) = &mut state.transfer.held_writers {
                held.push(writer);
            }
        }
    }
}
impl Dispatch<text::ZwpTextInputV3, ()> for State {
    fn event(
        state: &mut Self,
        text: &text::ZwpTextInputV3,
        e: text::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            text::Event::Enter { .. } => {
                text.enable();
                text.commit()
            }
            text::Event::CommitString { text: Some(s) } => state.transfer.committed = s,
            _ => {}
        }
    }
}
impl Dispatch<ime::ZwpInputMethodV2, ()> for State {
    fn event(
        state: &mut Self,
        _: &ime::ZwpInputMethodV2,
        e: ime::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            ime::Event::Activate => state.transfer.activated = true,
            ime::Event::Deactivate => state.transfer.activated = false,
            ime::Event::Done => state.transfer.serial_ime += 1,
            _ => {}
        }
    }
}
delegate_noop!(State:ignore dm::WlDataDeviceManager);
delegate_noop!(State:ignore offer::WlDataOffer);
delegate_noop!(State:ignore tm::ZwpTextInputManagerV3);
delegate_noop!(State:ignore im::ZwpInputMethodManagerV2);

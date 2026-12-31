use std::{
    io::Write,
    os::fd::AsFd,
    time::{Duration, Instant},
};

use smithay::reexports::rustix::event::{PollFd, PollFlags, Timespec, poll};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    backend::{ReadEventsGuard, WaylandError},
    delegate_noop,
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_pointer, wl_region, wl_registry,
        wl_seat, wl_shm, wl_shm_pool, wl_surface,
    },
};
use wayland_protocols::xdg::{
    activation::v1::client::{xdg_activation_token_v1, xdg_activation_v1},
    shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
};
#[path = "desktop.rs"]
mod desktop;
#[path = "transfers.rs"]
mod transfers;

pub const WINDOW_SIZE: (i32, i32) = (3, 2);
pub const WINDOW_PIXELS: [u32; 6] = [
    0xffff0000, 0xff00ff00, 0xff0000ff, 0xffffff00, 0xffff00ff, 0xff00ffff,
];

struct FrameCallback;

pub fn read_events(read: ReadEventsGuard) {
    // Readiness can mean only part of a message arrived. Keep the original poll deadline.
    match read.read() {
        Ok(_) => (),
        Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => (),
        Err(error) => panic!("Wayland client read failed: {error}"),
    }
}

#[derive(Debug, PartialEq)]
pub enum InputEvent {
    KeyboardEnter(wl_surface::WlSurface),
    KeyboardLeave(wl_surface::WlSurface),
    Key(u32, wl_keyboard::KeyState),
    PointerEnter(wl_surface::WlSurface, f64, f64),
    PointerLeave(wl_surface::WlSurface),
    Axis(f64),
    Motion(f64, f64),
    Button(u32, wl_pointer::ButtonState),
}

#[derive(Default)]
struct State {
    desktop: desktop::Desktop,
    transfer: transfers::Transfer,
    done: bool,
    compositor: Option<wl_compositor::WlCompositor>,
    shell: Option<xdg_wm_base::XdgWmBase>,
    activation: Option<xdg_activation_v1::XdgActivationV1>,
    token: Option<String>,
    shm: Option<wl_shm::WlShm>,
    seat: Option<wl_seat::WlSeat>,
    seat_capabilities: Option<wl_seat::Capability>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    pointer_serial: Option<u32>,
    menu_serial: u32,
    last_release: u32,
    keymap_received: bool,
    enter_keys: Option<Vec<u8>>,
    input_events: Vec<InputEvent>,
    configure_serials: Vec<u32>,
    toplevel_configures: usize,
    toplevel_sizes: Vec<(i32, i32)>,
    toplevel_states: Vec<u32>,
    wm_capabilities: Vec<u32>,
    close_requested: bool,
    dismissed: Vec<xdg_popup::XdgPopup>,
    requested_frames: usize,
    frames: usize,
    released_buffers: usize,
}

pub struct XdgClient {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
}

impl XdgClient {
    pub fn new(connection: Connection) -> Self {
        let queue = connection.new_event_queue();
        Self {
            connection,
            queue,
            state: State::default(),
        }
    }

    pub fn discover_globals(&self) {
        self.connection
            .display()
            .get_registry(&self.queue.handle(), ());
    }

    pub fn disconnect(&self) {
        // Close the transport without sending protocol destructors, even with live proxies.
        std::os::unix::net::UnixStream::from(self.connection.as_fd().try_clone_to_owned().unwrap())
            .shutdown(std::net::Shutdown::Both)
            .unwrap();
    }

    pub fn create_surface(&self) -> wl_surface::WlSurface {
        self.state
            .compositor
            .as_ref()
            .expect("missing wl_compositor")
            .create_surface(&self.queue.handle(), ())
    }

    pub fn create_toplevel(
        &self,
        surface: &wl_surface::WlSurface,
    ) -> (xdg_surface::XdgSurface, xdg_toplevel::XdgToplevel) {
        let xdg_surface = self
            .state
            .shell
            .as_ref()
            .expect("missing xdg_wm_base")
            .get_xdg_surface(surface, &self.queue.handle(), ());
        let toplevel = xdg_surface.get_toplevel(&self.queue.handle(), ());
        (xdg_surface, toplevel)
    }

    pub fn configure_serials(&self) -> &[u32] {
        &self.state.configure_serials
    }

    pub fn request_token(&self) {
        let token = self
            .state
            .activation
            .as_ref()
            .unwrap()
            .get_activation_token(&self.queue.handle(), ());
        token.commit();
    }

    pub fn take_token(&mut self) -> String {
        self.state.token.take().unwrap()
    }

    pub fn activate(&self, token: &str, surface: &wl_surface::WlSurface) {
        self.state
            .activation
            .as_ref()
            .unwrap()
            .activate(token.to_owned(), surface);
    }

    pub fn toplevel_configures(&self) -> usize {
        self.state.toplevel_configures
    }

    pub fn latest_size(&self) -> (i32, i32) {
        *self
            .state
            .toplevel_sizes
            .last()
            .expect("missing toplevel configure")
    }

    pub fn toplevel_states(&self) -> &[u32] {
        &self.state.toplevel_states
    }

    pub fn wm_capabilities(&self) -> &[u32] {
        &self.state.wm_capabilities
    }

    pub fn close_requested(&self) -> bool {
        self.state.close_requested
    }

    pub fn input_ready(&self) -> bool {
        self.state.seat.is_some()
            && self.state.seat_capabilities.is_some_and(|capabilities| {
                capabilities.contains(wl_seat::Capability::Keyboard | wl_seat::Capability::Pointer)
            })
            && self.state.keyboard.is_some()
            && self.state.pointer.is_some()
            && self.state.keymap_received
    }

    pub fn take_input_events(&mut self) -> Vec<InputEvent> {
        std::mem::take(&mut self.state.input_events)
    }

    pub fn enter_keys(&self) -> Option<&[u8]> {
        self.state.enter_keys.as_deref()
    }

    pub fn set_cursor(&self, surface: Option<&wl_surface::WlSurface>) {
        self.state.pointer.as_ref().unwrap().set_cursor(
            self.state.pointer_serial.expect("pointer focus"),
            surface,
            0,
            0,
        );
    }

    pub fn set_input_region(&self, surface: &wl_surface::WlSurface, width: i32, height: i32) {
        let region = self
            .state
            .compositor
            .as_ref()
            .expect("missing wl_compositor")
            .create_region(&self.queue.handle(), ());
        region.add(0, 0, width, height);
        surface.set_input_region(Some(&region));
        region.destroy();
    }

    pub fn create_buffer(&self) -> wl_buffer::WlBuffer {
        self.create_pixels_buffer(WINDOW_SIZE, &WINDOW_PIXELS)
    }

    pub fn create_solid_buffer(&self, size: (i32, i32), pixel: u32) -> wl_buffer::WlBuffer {
        self.create_pixels_buffer(size, &vec![pixel; (size.0 * size.1) as usize])
    }

    pub fn create_pixels_buffer(&self, size: (i32, i32), pixels: &[u32]) -> wl_buffer::WlBuffer {
        let mut file = tempfile::tempfile().unwrap();
        let bytes: Vec<_> = pixels
            .iter()
            .flat_map(|pixel| pixel.to_ne_bytes())
            .collect();
        file.write_all(&bytes).unwrap();
        let queue = self.queue.handle();
        let pool = self
            .state
            .shm
            .as_ref()
            .expect("missing wl_shm")
            .create_pool(file.as_fd(), bytes.len() as i32, &queue, ());
        let buffer = pool.create_buffer(
            0,
            size.0,
            size.1,
            size.0 * 4,
            wl_shm::Format::Argb8888,
            &queue,
            (),
        );
        pool.destroy();
        buffer
    }

    pub fn request_frame(&mut self, surface: &wl_surface::WlSurface) {
        surface.frame(&self.queue.handle(), FrameCallback);
        self.state.requested_frames += 1;
    }

    pub fn frames(&self) -> usize {
        self.state.frames
    }

    pub fn released_buffers(&self) -> usize {
        self.state.released_buffers
    }

    pub fn roundtrip(&mut self, mut pump_server: impl FnMut()) {
        self.state.done = false;
        self.connection.display().sync(&self.queue.handle(), ());
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.state.done || self.state.frames < self.state.requested_frames {
            assert!(Instant::now() < deadline, "Wayland roundtrip timed out");
            self.connection.flush().unwrap();
            pump_server();
            self.queue.dispatch_pending(&mut self.state).unwrap();
            if self.state.done && self.state.frames == self.state.requested_frames {
                break;
            }
            let Some(read) = self.queue.prepare_read() else {
                continue;
            };
            let fd = read.connection_fd();
            let mut fds = [PollFd::new(&fd, PollFlags::IN)];
            let timeout =
                Timespec::try_from(deadline.saturating_duration_since(Instant::now())).unwrap();
            assert!(
                poll(&mut fds, Some(&timeout)).unwrap() > 0,
                "Wayland roundtrip timed out"
            );
            read_events(read);
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            state
                .desktop
                .global(registry, name, &interface, version, queue);
            state
                .transfer
                .global(registry, name, &interface, version, queue);
            if interface == wl_compositor::WlCompositor::interface().name {
                state.compositor = Some(registry.bind(name, version.min(5), queue, ()));
            } else if interface == xdg_wm_base::XdgWmBase::interface().name {
                state.shell = Some(registry.bind(name, version.min(6), queue, ()));
            } else if interface == xdg_activation_v1::XdgActivationV1::interface().name {
                state.activation = Some(registry.bind(name, 1, queue, ()));
            } else if interface == wl_shm::WlShm::interface().name {
                state.shm = Some(registry.bind(name, 1, queue, ()));
            } else if interface == wl_seat::WlSeat::interface().name {
                state.seat = Some(registry.bind(name, version.min(7), queue, ()));
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities { capabilities } = event {
            let capabilities = capabilities.into_result().unwrap();
            state.seat_capabilities = Some(capabilities);
            if capabilities.contains(wl_seat::Capability::Keyboard) && state.keyboard.is_none() {
                state.keyboard = Some(seat.get_keyboard(queue, ()));
            }
            if capabilities.contains(wl_seat::Capability::Pointer) && state.pointer.is_none() {
                state.pointer = Some(seat.get_pointer(queue, ()));
            }
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Keymap { format, size, .. } => {
                state.keymap_received = format
                    .into_result()
                    .is_ok_and(|format| format == wl_keyboard::KeymapFormat::XkbV1)
                    && size > 0;
            }
            wl_keyboard::Event::Enter { surface, keys, .. } => {
                state.enter_keys = Some(keys);
                state.input_events.push(InputEvent::KeyboardEnter(surface));
            }
            wl_keyboard::Event::Leave { surface, .. } => {
                state.input_events.push(InputEvent::KeyboardLeave(surface));
            }
            wl_keyboard::Event::Key {
                serial,
                key,
                state: key_state,
                ..
            } => {
                if key_state == wayland_client::WEnum::Value(wl_keyboard::KeyState::Pressed) {
                    state.menu_serial = serial;
                } else {
                    state.last_release = serial;
                }
                state
                    .input_events
                    .push(InputEvent::Key(key, key_state.into_result().unwrap()));
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                state.pointer_serial = Some(serial);
                state
                    .input_events
                    .push(InputEvent::PointerEnter(surface, surface_x, surface_y));
            }
            wl_pointer::Event::Leave { surface, .. } => {
                state.pointer_serial = None;
                state.input_events.push(InputEvent::PointerLeave(surface));
            }
            wl_pointer::Event::Axis { value, .. } => {
                state.input_events.push(InputEvent::Axis(value))
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                state
                    .input_events
                    .push(InputEvent::Motion(surface_x, surface_y));
            }
            wl_pointer::Event::Button {
                serial,
                button,
                state: button_state,
                ..
            } => {
                state.transfer.serial = serial;
                if button_state == wayland_client::WEnum::Value(wl_pointer::ButtonState::Pressed) {
                    state.menu_serial = serial;
                }
                state.input_events.push(InputEvent::Button(
                    button,
                    button_state.into_result().unwrap(),
                ));
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, FrameCallback> for State {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        _: &FrameCallback,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            state.frames += 1;
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            state.released_buffers += 1;
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            state.done = true;
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State {
    fn event(
        _: &mut Self,
        shell: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            shell.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for State {
    fn event(
        state: &mut Self,
        _: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            state.configure_serials.push(serial);
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for State {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, xdg_toplevel::Event::Close) {
            state.close_requested = true;
        }
        if let xdg_toplevel::Event::WmCapabilities { ref capabilities } = event {
            state.wm_capabilities = capabilities
                .chunks_exact(4)
                .map(|word| u32::from_ne_bytes(word.try_into().unwrap()))
                .collect();
        }
        if let xdg_toplevel::Event::Configure {
            width,
            height,
            states,
        } = event
        {
            state.toplevel_configures += 1;
            state.toplevel_sizes.push((width, height));
            state.toplevel_states = states
                .chunks_exact(4)
                .map(|word| u32::from_ne_bytes(word.try_into().unwrap()))
                .collect();
        }
    }
}

delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore xdg_activation_v1::XdgActivationV1);

impl Dispatch<xdg_activation_token_v1::XdgActivationTokenV1, ()> for State {
    fn event(
        state: &mut Self,
        request: &xdg_activation_token_v1::XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            state.token = Some(token);
            request.destroy();
        }
    }
}

use wayland_protocols::xdg::shell::client::{xdg_popup, xdg_positioner};
impl Dispatch<xdg_popup::XdgPopup, ()> for State {
    fn event(
        state: &mut Self,
        popup: &xdg_popup::XdgPopup,
        event: xdg_popup::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, xdg_popup::Event::PopupDone) {
            state.dismissed.push(popup.clone());
        }
    }
}
delegate_noop!(State: ignore xdg_positioner::XdgPositioner);

impl XdgClient {
    pub fn take_popup_done(&mut self) -> Vec<xdg_popup::XdgPopup> {
        std::mem::take(&mut self.state.dismissed)
    }

    pub fn use_key_release_for_menu(&mut self) {
        self.state.menu_serial = self.state.last_release;
    }

    pub fn menu(
        &self,
        parent: &xdg_surface::XdgSurface,
        grab: bool,
    ) -> (
        wl_surface::WlSurface,
        xdg_surface::XdgSurface,
        xdg_popup::XdgPopup,
    ) {
        let q = &self.queue.handle();
        let wm = self.state.shell.as_ref().unwrap();
        let surface = self.create_surface();
        let shell = wm.get_xdg_surface(&surface, q, ());
        let pos = wm.create_positioner(q, ());
        pos.set_size(150, 90);
        pos.set_anchor_rect(32, 40, 10, 10);
        pos.set_anchor(xdg_positioner::Anchor::BottomRight);
        pos.set_gravity(xdg_positioner::Gravity::BottomRight);
        let popup = shell.get_popup(Some(parent), &pos, q, ());
        if grab {
            popup.grab(self.state.seat.as_ref().unwrap(), self.state.menu_serial);
        }
        pos.destroy();
        surface.commit();
        (surface, shell, popup)
    }
}

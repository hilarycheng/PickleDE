use std::{os::unix::net::UnixStream, sync::Arc};

use smithay::{
    backend::input::{ButtonState, KeyState},
    input::keyboard::Keycode,
    reexports::wayland_server::Display,
};
use wayland_client::{
    Connection,
    protocol::{wl_buffer, wl_keyboard, wl_pointer, wl_surface},
};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel};

use crate::{
    ClientState, ServerState,
    tests::roundtrip,
    xdg_client::{InputEvent, WINDOW_SIZE, XdgClient},
};

const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;

struct Window {
    client: XdgClient,
    surface: wl_surface::WlSurface,
    shell: xdg_surface::XdgSurface,
    role: xdg_toplevel::XdgToplevel,
    buffer: wl_buffer::WlBuffer,
}

impl Window {
    fn new(
        display: &mut Display<ServerState>,
        state: &mut ServerState,
        small_input_region: bool,
    ) -> Self {
        let (server, client) = UnixStream::pair().unwrap();
        display
            .handle()
            .insert_client(server, Arc::new(ClientState::default()))
            .unwrap();
        let mut client = XdgClient::new(Connection::from_socket(client).unwrap());
        client.discover_globals();
        for _ in 0..3 {
            roundtrip(&mut client, display, state);
        }
        assert!(client.input_ready(), "missing seat capabilities or keymap");
        let surface = client.create_surface();
        let (shell, role) = client.create_toplevel(&surface);
        surface.commit();
        roundtrip(&mut client, display, state);
        shell.ack_configure(client.configure_serials()[0]);
        let buffer = client.create_buffer();
        if small_input_region {
            client.set_input_region(&surface, 1, 1);
        }
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, WINDOW_SIZE.0, WINDOW_SIZE.1);
        client.request_frame(&surface);
        surface.commit();
        roundtrip(&mut client, display, state);
        Self {
            client,
            surface,
            shell,
            role,
            buffer,
        }
    }

    fn events(
        &mut self,
        display: &mut Display<ServerState>,
        state: &mut ServerState,
    ) -> Vec<InputEvent> {
        roundtrip(&mut self.client, display, state);
        self.client.take_input_events()
    }

    fn destroy(&mut self, display: &mut Display<ServerState>, state: &mut ServerState) {
        self.role.destroy();
        self.shell.destroy();
        self.surface.destroy();
        self.buffer.destroy();
        roundtrip(&mut self.client, display, state);
    }
}

fn key_pair(state: &mut ServerState, evdev_key: u32) {
    state.keyboard_key(Keycode::from(evdev_key + 8), KeyState::Pressed, 10);
    state.keyboard_key(Keycode::from(evdev_key + 8), KeyState::Released, 11);
}

fn click(state: &mut ServerState) {
    state.pointer_button(LEFT, ButtonState::Pressed, 1);
    state.pointer_button(LEFT, ButtonState::Released, 2);
}

#[test]
fn input_routes_to_the_focused_client_and_clears_on_unmap() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut first = Window::new(&mut display, &mut state, false);
    let mut second = Window::new(&mut display, &mut state, true);
    first.events(&mut display, &mut state);
    second.events(&mut display, &mut state);

    state.pointer_motion((2.0, 1.0).into(), 0);
    click(&mut state);
    let events = first.events(&mut display, &mut state);
    assert!(events.contains(&InputEvent::PointerEnter(first.surface.clone(), 2.0, 1.0)));
    assert!(events.contains(&InputEvent::KeyboardEnter(first.surface.clone())));
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Pressed)));
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Released)));
    assert_eq!(
        second.events(&mut display, &mut state),
        [InputEvent::PointerLeave(second.surface.clone())]
    );

    key_pair(&mut state, 30);
    assert_eq!(
        first.events(&mut display, &mut state),
        [
            InputEvent::Key(30, wl_keyboard::KeyState::Pressed),
            InputEvent::Key(30, wl_keyboard::KeyState::Released),
        ]
    );
    assert!(second.events(&mut display, &mut state).is_empty());

    state.pointer_motion((0.25, 0.25).into(), 12);
    click(&mut state);
    assert_eq!(
        first.events(&mut display, &mut state),
        [
            InputEvent::PointerLeave(first.surface.clone()),
            InputEvent::KeyboardLeave(first.surface.clone()),
        ]
    );
    let events = second.events(&mut display, &mut state);
    assert!(events.contains(&InputEvent::PointerEnter(
        second.surface.clone(),
        0.25,
        0.25
    )));
    assert!(events.contains(&InputEvent::KeyboardEnter(second.surface.clone())));
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Pressed)));
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Released)));
    key_pair(&mut state, 48);
    assert!(first.events(&mut display, &mut state).is_empty());
    assert_eq!(
        second.events(&mut display, &mut state),
        [
            InputEvent::Key(48, wl_keyboard::KeyState::Pressed),
            InputEvent::Key(48, wl_keyboard::KeyState::Released),
        ]
    );

    second.surface.attach(None, 0, 0);
    second.surface.commit();
    let events = second.events(&mut display, &mut state);
    assert!(events.contains(&InputEvent::KeyboardLeave(second.surface.clone())));
    assert!(events.contains(&InputEvent::PointerLeave(second.surface.clone())));
    first.events(&mut display, &mut state);
    key_pair(&mut state, 30);
    assert!(first.events(&mut display, &mut state).is_empty());
    assert!(second.events(&mut display, &mut state).is_empty());

    click(&mut state);
    first.destroy(&mut display, &mut state);
    second.destroy(&mut display, &mut state);
    assert!(state.keyboard.current_focus().is_none());
    assert!(state.pointer.current_focus().is_none());
    assert!(state.xdg_shell.toplevel_surfaces().is_empty());
}

#[test]
fn pointer_grab_keeps_release_on_its_original_client() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut first = Window::new(&mut display, &mut state, false);
    let mut second = Window::new(&mut display, &mut state, true);
    state.pointer_motion((2.0, 1.0).into(), 0);
    state.pointer_button(LEFT, ButtonState::Pressed, 1);
    let events = first.events(&mut display, &mut state);
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Pressed)));
    second.events(&mut display, &mut state);

    state.pointer_motion((0.25, 0.25).into(), 2);
    assert_eq!(
        first.events(&mut display, &mut state),
        [InputEvent::Motion(0.25, 0.25)]
    );
    assert!(second.events(&mut display, &mut state).is_empty());
    state.pointer_button(LEFT, ButtonState::Released, 3);
    let events = first.events(&mut display, &mut state);
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Released)));
    assert_eq!(
        second.events(&mut display, &mut state),
        [InputEvent::PointerEnter(second.surface.clone(), 0.25, 0.25)]
    );
    key_pair(&mut state, 30);
    assert_eq!(
        first.events(&mut display, &mut state),
        [
            InputEvent::Key(30, wl_keyboard::KeyState::Pressed),
            InputEvent::Key(30, wl_keyboard::KeyState::Released),
        ]
    );
    assert!(second.events(&mut display, &mut state).is_empty());

    state.pointer_button(LEFT, ButtonState::Pressed, 4);
    second.surface.attach(None, 0, 0);
    second.surface.commit();
    second.events(&mut display, &mut state);
    first.events(&mut display, &mut state);
    assert!(!state.pointer.is_grabbed());
    state.pointer_button(RIGHT, ButtonState::Pressed, 5);
    assert!(
        first
            .events(&mut display, &mut state)
            .contains(&InputEvent::Button(RIGHT, wl_pointer::ButtonState::Pressed),)
    );
    second.events(&mut display, &mut state);
    state.pointer_button(LEFT, ButtonState::Released, 6);
    for events in [
        first.events(&mut display, &mut state),
        second.events(&mut display, &mut state),
    ] {
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, InputEvent::Button(..)))
        );
    }
    assert!(
        state.pointer.is_grabbed(),
        "stale release ended the new grab"
    );
    state.pointer_button(RIGHT, ButtonState::Released, 7);
    assert!(
        first
            .events(&mut display, &mut state)
            .contains(&InputEvent::Button(
                RIGHT,
                wl_pointer::ButtonState::Released
            ),)
    );
    assert!(second.events(&mut display, &mut state).is_empty());
    assert!(!state.pointer.is_grabbed());
    assert!(state.pressed_buttons.is_empty());
    first.destroy(&mut display, &mut state);
    second.destroy(&mut display, &mut state);
}

use std::{os::unix::net::UnixStream, sync::Arc};

use smithay::{
    backend::{
        allocator::Fourcc,
        input::ButtonState,
        renderer::{Bind, ExportMem},
    },
    reexports::wayland_server::Display,
    utils::Rectangle,
};
use wayland_client::{
    Connection,
    protocol::{wl_buffer, wl_pointer, wl_surface},
};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel};

use crate::{
    ClientState, OUTPUT_SIZE, ServerState,
    tests::roundtrip,
    xdg_client::{InputEvent, XdgClient},
};

struct Window {
    client: XdgClient,
    surface: wl_surface::WlSurface,
    shell: xdg_surface::XdgSurface,
    role: xdg_toplevel::XdgToplevel,
    buffer: Option<wl_buffer::WlBuffer>,
    acknowledged: usize,
}

impl Window {
    fn new(display: &mut Display<ServerState>, state: &mut ServerState) -> Self {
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
        let surface = client.create_surface();
        let (shell, role) = client.create_toplevel(&surface);
        roundtrip(&mut client, display, state);
        assert!(client.configure_serials().is_empty());
        surface.commit();
        roundtrip(&mut client, display, state);
        for edge in [
            xdg_toplevel::State::TiledLeft,
            xdg_toplevel::State::TiledRight,
            xdg_toplevel::State::TiledTop,
            xdg_toplevel::State::TiledBottom,
        ] {
            assert!(client.toplevel_states().contains(&(edge as u32)));
        }
        assert_eq!(client.toplevel_states().len(), 4);
        Self {
            client,
            surface,
            shell,
            role,
            buffer: None,
            acknowledged: 0,
        }
    }

    fn paint(
        &mut self,
        display: &mut Display<ServerState>,
        state: &mut ServerState,
        color: u32,
        padding: i32,
    ) {
        roundtrip(&mut self.client, display, state);
        let size = self.client.latest_size();
        let serials = self.client.configure_serials();
        if serials.len() > self.acknowledged {
            self.shell.ack_configure(*serials.last().unwrap());
            self.acknowledged = serials.len();
        }
        self.shell
            .set_window_geometry(padding, padding, size.0, size.1);
        let buffer = self
            .client
            .create_solid_buffer((size.0 + padding * 2, size.1 + padding * 2), color);
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        self.client.request_frame(&self.surface);
        self.surface.commit();
        roundtrip(&mut self.client, display, state);
        if let Some(old) = self.buffer.replace(buffer) {
            old.destroy();
        }
    }
}

fn assert_columns(state: &mut ServerState, columns: &[(usize, u32)]) {
    assert_eq!(
        columns.iter().map(|(width, _)| width).sum::<usize>(),
        OUTPUT_SIZE.0 as usize
    );
    let target = state.renderer.bind(&mut state.framebuffer).unwrap();
    let mapping = state
        .renderer
        .copy_framebuffer(
            &target,
            Rectangle::from_size(OUTPUT_SIZE.into()),
            Fourcc::Argb8888,
        )
        .unwrap();
    let pixels = state.renderer.map_texture(&mapping).unwrap();
    for (index, pixel) in pixels.chunks_exact(4).enumerate() {
        let mut x = index % OUTPUT_SIZE.0 as usize;
        let expected = columns
            .iter()
            .find_map(|&(width, color)| {
                if x < width {
                    Some(color)
                } else {
                    x -= width;
                    None
                }
            })
            .unwrap();
        assert_eq!(
            u32::from_ne_bytes(pixel.try_into().unwrap()),
            expected,
            "pixel {index}"
        );
    }
}

#[test]
fn real_windows_tile_reflow_and_clip_with_matching_input_coordinates() {
    const RED: u32 = 0xffff0000;
    const BLUE: u32 = 0xff0000ff;
    const GREEN: u32 = 0xff00ff00;
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut first = Window::new(&mut display, &mut state);
    assert_eq!(first.client.latest_size(), OUTPUT_SIZE);
    first.paint(&mut display, &mut state, RED, 0);
    assert_columns(&mut state, &[(1280, RED)]);

    let mut second = Window::new(&mut display, &mut state);
    assert_eq!(second.client.latest_size(), (640, 720));
    assert_eq!(state.tiles.len(), 1, "unmapped role reserved a tile");
    assert_columns(&mut state, &[(1280, RED)]);
    second.paint(&mut display, &mut state, BLUE, 4);
    roundtrip(&mut first.client, &mut display, &mut state);
    assert_eq!(first.client.latest_size(), (640, 720));
    assert_columns(&mut state, &[(640, RED), (640, BLUE)]);
    let count = second.client.configure_serials().len();
    second.paint(&mut display, &mut state, BLUE, 4);
    assert_eq!(
        second.client.configure_serials().len(),
        count,
        "unchanged tile resent configure"
    );
    first.client.take_input_events();
    second.client.take_input_events();
    state.pointer_motion((641.0, 1.0).into(), 1);
    state.pointer_button(0x110, ButtonState::Pressed, 2);
    state.pointer_button(0x110, ButtonState::Released, 3);
    roundtrip(&mut second.client, &mut display, &mut state);
    let events = second.client.take_input_events();
    assert!(events.contains(&InputEvent::PointerEnter(second.surface.clone(), 5.0, 5.0)));
    assert!(events.contains(&InputEvent::Button(0x110, wl_pointer::ButtonState::Pressed)));
    state.pointer_motion((639.0, 1.0).into(), 4);
    roundtrip(&mut first.client, &mut display, &mut state);
    assert!(
        first
            .client
            .take_input_events()
            .contains(&InputEvent::PointerEnter(first.surface.clone(), 639.0, 1.0))
    );

    let mut third = Window::new(&mut display, &mut state);
    assert_eq!(third.client.latest_size(), (427, 720));
    third.paint(&mut display, &mut state, GREEN, 0);
    roundtrip(&mut first.client, &mut display, &mut state);
    roundtrip(&mut second.client, &mut display, &mut state);
    assert_eq!(first.client.latest_size(), (426, 720));
    assert_eq!(second.client.latest_size(), (427, 720));
    assert_columns(&mut state, &[(426, RED), (427, BLUE), (427, GREEN)]);

    third.surface.attach(None, 0, 0);
    third.surface.commit();
    roundtrip(&mut third.client, &mut display, &mut state);
    first.paint(&mut display, &mut state, RED, 0);
    second.paint(&mut display, &mut state, BLUE, 4);
    assert_columns(&mut state, &[(640, RED), (640, BLUE)]);
    third.surface.commit();
    roundtrip(&mut third.client, &mut display, &mut state);
    third.paint(&mut display, &mut state, GREEN, 0);
    assert_columns(&mut state, &[(426, RED), (427, BLUE), (427, GREEN)]);
    third.role.destroy();
    roundtrip(&mut third.client, &mut display, &mut state);
    assert_columns(&mut state, &[(640, RED), (640, BLUE)]);

    state.pointer_motion((641.0, 1.0).into(), 5);
    state.pointer_button(0x110, ButtonState::Pressed, 6);
    roundtrip(&mut second.client, &mut display, &mut state);
    second.client.take_input_events();
    first.client.disconnect();
    second.paint(&mut display, &mut state, BLUE, 4);
    assert_eq!(second.client.latest_size(), OUTPUT_SIZE);
    assert_columns(&mut state, &[(1280, BLUE)]);
    assert!(state.pointer.is_grabbed());
    state.pointer_motion((642.0, 2.0).into(), 7);
    state.pointer_button(0x110, ButtonState::Released, 8);
    roundtrip(&mut second.client, &mut display, &mut state);
    let events = second.client.take_input_events();
    assert!(events.contains(&InputEvent::Motion(646.0, 6.0)));
    assert!(events.contains(&InputEvent::Button(
        0x110,
        wl_pointer::ButtonState::Released
    )));
    assert!(!state.pointer.is_grabbed());
    second.client.disconnect();
    display.dispatch_clients(&mut state).unwrap();
    state.render_if_needed().unwrap();
    assert!(state.tiles.is_empty());
    assert_columns(&mut state, &[(1280, 0xff000000)]);
}

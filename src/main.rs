use std::{io::Write, os::fd::AsFd, sync::Arc};

use calloop::{
    EventLoop, Interest, Mode, PostAction,
    generic::Generic,
    signals::{Signal, Signals},
};
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, ListeningSocket, New,
    Resource,
    backend::ClientData,
    protocol::{wl_output, wl_seat, wl_surface},
};
use smithay::{
    delegate_compositor, delegate_xdg_shell,
    input::{SeatHandler, SeatState},
    utils::Serial,
    wayland::{
        compositor::{CompositorClientState, CompositorHandler, CompositorState},
        shell::xdg::{
            PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
        },
    },
};

struct ServerState {
    compositor: CompositorState,
    xdg_shell: XdgShellState,
    seats: SeatState<Self>,
}

impl ServerState {
    fn new(display: &DisplayHandle) -> Self {
        Self {
            compositor: CompositorState::new::<Self>(display),
            xdg_shell: XdgShellState::new_with_capabilities::<Self>(display, []),
            seats: SeatState::new(),
        }
    }
}

#[derive(Default)]
struct ClientState {
    compositor: CompositorClientState,
}

impl ClientData for ClientState {}

// Xdg-shell requires this interface; no seat or input capability is created.
impl SeatHandler for ServerState {
    type KeyboardFocus = wl_surface::WlSurface;
    type PointerFocus = wl_surface::WlSurface;
    type TouchFocus = wl_surface::WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seats
    }
}

impl CompositorHandler for ServerState {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        &client.get_data::<ClientState>().unwrap().compositor
    }

    fn commit(&mut self, surface: &wl_surface::WlSurface) {
        if let Some(toplevel) = self
            .xdg_shell
            .toplevel_surfaces()
            .iter()
            .find(|toplevel| toplevel.wl_surface() == surface)
        {
            if !toplevel.is_initial_configure_sent() {
                toplevel.send_configure();
            }
        }
    }
}

impl XdgShellHandler for ServerState {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell
    }

    fn new_toplevel(&mut self, _: ToplevelSurface) {}

    fn new_popup(&mut self, surface: PopupSurface, _: PositionerState) {
        surface.send_popup_done();
    }

    fn grab(&mut self, _: PopupSurface, _: wl_seat::WlSeat, _: Serial) {}

    fn reposition_request(&mut self, surface: PopupSurface, _: PositionerState, _: u32) {
        surface.send_popup_done();
    }

    // Unsupported state requests must not configure a toplevel before its first commit.
    fn maximize_request(&mut self, _: ToplevelSurface) {}

    fn fullscreen_request(&mut self, _: ToplevelSurface, _: Option<wl_output::WlOutput>) {}
}

delegate_compositor!(ServerState);
delegate_xdg_shell!(ServerState);

impl GlobalDispatch<wl_output::WlOutput, ()> for ServerState {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<wl_output::WlOutput>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let output = data_init.init(resource, ());
        output.geometry(
            0,
            0,
            0,
            0,
            wl_output::Subpixel::Unknown,
            "PickleDE".into(),
            "Headless".into(),
            wl_output::Transform::Normal,
        );
        output.mode(
            wl_output::Mode::Current | wl_output::Mode::Preferred,
            1280,
            720,
            60_000,
        );
        if output.version() >= 4 {
            output.name("HEADLESS-1".into());
            output.description("PickleDE virtual output".into());
        }
        if output.version() >= 2 {
            output.scale(1);
            output.done();
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for ServerState {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_output::WlOutput,
        _: wl_output::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        // The only request is release; the Wayland backend handles this destructor.
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let serve = match (args.next(), args.next()) {
        (None, None) => false,
        (Some(arg), None) if arg == "--serve" => true,
        _ => return Err("usage: picklede [--serve]".into()),
    };

    let display = Display::<ServerState>::new()?;
    if serve {
        run_server(display)?;
    } else {
        println!("PickleDE foundation");
    }
    Ok(())
}

fn run_server(mut display: Display<ServerState>) -> Result<(), Box<dyn std::error::Error>> {
    let signals = Signals::new(&[Signal::SIGINT, Signal::SIGTERM])?;
    let mut state = ServerState::new(&display.handle());
    display
        .handle()
        .create_global::<ServerState, wl_output::WlOutput, _>(4, ());
    let mut event_loop = EventLoop::<Display<ServerState>>::try_new()?;
    let handle = event_loop.handle();

    handle.insert_source(
        Generic::new(
            display.as_fd().try_clone_to_owned()?,
            Interest::READ,
            Mode::Level,
        ),
        move |_, _, display| {
            display.dispatch_clients(&mut state)?;
            display.flush_clients()?;
            Ok(PostAction::Continue)
        },
    )?;

    let socket = ListeningSocket::bind_auto("picklede", 0..32)?;
    let socket_name = socket.socket_name().unwrap().to_owned();
    handle.insert_source(
        Generic::new(socket, Interest::READ, Mode::Level),
        |_, socket, display| {
            while let Some(stream) = socket.accept()? {
                display
                    .handle()
                    .insert_client(stream, Arc::new(ClientState::default()))?;
            }
            Ok(PostAction::Continue)
        },
    )?;

    let stop = event_loop.get_signal();
    handle.insert_source(signals, move |_, _, _| stop.stop())?;

    println!("WAYLAND_DISPLAY={}", socket_name.to_string_lossy());
    std::io::stdout().flush()?;
    event_loop.run(None, &mut display, |_| {})?;
    Ok(())
}

#[cfg(test)]
#[path = "../tests/support/xdg_client.rs"]
mod xdg_client;

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::wayland::{compositor::with_states, shell::xdg::XdgToplevelSurfaceData};
    use std::os::unix::net::UnixStream;
    use wayland_client::Connection;
    use xdg_client::XdgClient;

    fn roundtrip(
        client: &mut XdgClient,
        display: &mut Display<ServerState>,
        state: &mut ServerState,
    ) {
        client.roundtrip(|| {
            display.dispatch_clients(state).unwrap();
            display.flush_clients().unwrap();
        });
    }

    #[test]
    fn toplevel_state_follows_client_lifecycle() {
        let mut display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle());
        let (server, client) = UnixStream::pair().unwrap();
        display
            .handle()
            .insert_client(server, Arc::new(ClientState::default()))
            .unwrap();
        let mut client = XdgClient::new(Connection::from_socket(client).unwrap());

        roundtrip(&mut client, &mut display, &mut state);
        assert!(state.xdg_shell.toplevel_surfaces().is_empty());
        client.discover_globals();
        roundtrip(&mut client, &mut display, &mut state);
        let surface = client.create_surface();
        roundtrip(&mut client, &mut display, &mut state);
        assert!(state.xdg_shell.toplevel_surfaces().is_empty());

        let (xdg_surface, toplevel) = client.create_toplevel(&surface);
        toplevel.set_maximized();
        toplevel.set_fullscreen(None);
        roundtrip(&mut client, &mut display, &mut state);
        assert_eq!(state.xdg_shell.toplevel_surfaces().len(), 1);
        assert!(client.configure_serials().is_empty());
        assert_eq!(client.toplevel_configures(), 0);

        surface.commit();
        roundtrip(&mut client, &mut display, &mut state);
        assert_eq!(client.configure_serials().len(), 1);
        assert_eq!(client.toplevel_configures(), 1);
        let serial = client.configure_serials()[0];
        xdg_surface.ack_configure(serial);
        roundtrip(&mut client, &mut display, &mut state);
        with_states(
            state.xdg_shell.toplevel_surfaces()[0].wl_surface(),
            |states| {
                let data = states
                    .data_map
                    .get::<XdgToplevelSurfaceData>()
                    .unwrap()
                    .lock()
                    .unwrap();
                assert!(data.configured);
                assert_eq!(data.configure_serial, Some(serial.into()));
            },
        );

        toplevel.destroy();
        roundtrip(&mut client, &mut display, &mut state);
        assert!(state.xdg_shell.toplevel_surfaces().is_empty());
        xdg_surface.destroy();
        surface.destroy();
        roundtrip(&mut client, &mut display, &mut state);
        assert!(state.xdg_shell.toplevel_surfaces().is_empty());
    }
}

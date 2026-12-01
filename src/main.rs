use std::{io::Write, os::fd::AsFd, sync::Arc};

use calloop::{
    EventLoop, Interest, Mode, PostAction,
    generic::Generic,
    signals::{Signal, Signals},
};
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, ListeningSocket, New,
    Resource, protocol::wl_output,
};

struct ServerState;

// Smithay's output delegate requires compositor state, which also advertises surface globals.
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
        |_, _, display| {
            display.dispatch_clients(&mut ServerState)?;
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
                display.handle().insert_client(stream, Arc::new(()))?;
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

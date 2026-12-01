use std::{io::Write, os::fd::AsFd, sync::Arc};

use calloop::{
    EventLoop, Interest, Mode, PostAction,
    generic::Generic,
    signals::{Signal, Signals},
};
use smithay::reexports::wayland_server::{Display, ListeningSocket};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let serve = match (args.next(), args.next()) {
        (None, None) => false,
        (Some(arg), None) if arg == "--serve" => true,
        _ => return Err("usage: picklede [--serve]".into()),
    };

    let display = Display::<()>::new()?;
    if serve {
        run_server(display)?;
    } else {
        println!("PickleDE foundation");
    }
    Ok(())
}

fn run_server(mut display: Display<()>) -> Result<(), Box<dyn std::error::Error>> {
    let signals = Signals::new(&[Signal::SIGINT, Signal::SIGTERM])?;
    let mut event_loop = EventLoop::<Display<()>>::try_new()?;
    let handle = event_loop.handle();

    handle.insert_source(
        Generic::new(
            display.as_fd().try_clone_to_owned()?,
            Interest::READ,
            Mode::Level,
        ),
        |_, _, display| {
            display.dispatch_clients(&mut ())?;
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

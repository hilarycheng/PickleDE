//! Bound the synchronous X11 setup immediately after XWayland signals displayfd.
use super::{RustConnection, ServerState, X11Wm};
use calloop::LoopHandle;
use smithay::reexports::{
    rustix::net::{self, AddressFamily, SocketAddrUnix, SocketFlags, SocketType},
    wayland_server::Client,
    x11rb::{protocol::xproto::ConnectionExt, rust_connection::DefaultStream},
};
use std::{
    io,
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

type Error = Box<dyn std::error::Error>;
const SETUP_LIMIT: Duration = Duration::from_secs(2);

// Some sandboxes allow socketpair but disallow shutdown. Never enter a blocking
// handshake there because the watchdog would have no way to interrupt it.
fn check_interrupt() -> io::Result<()> {
    let (probe, _peer) = UnixStream::pair()?;
    probe.shutdown(Shutdown::Both)
}

// x11rb polls nonblocking sockets indefinitely, even with SO_RCVTIMEO. Smithay
// registers sources on the compositor's loop, so keep setup on the owning thread.
// One temporary watchdog can interrupt both the WM and the clipboard handshake.
fn guarded<T>(
    stream: UnixStream,
    limit: Duration,
    run: impl FnOnce(UnixStream, &mpsc::SyncSender<UnixStream>) -> Result<T, Error>,
) -> Result<T, Error> {
    let wm = stream.try_clone()?;
    let start = Instant::now();
    thread::scope(|scope| {
        let (send, receive) = mpsc::sync_channel::<UnixStream>(0);
        let guard = thread::Builder::new()
            .name("x11-startup".into())
            .spawn_scoped(scope, move || {
                let mut secondary: Option<UnixStream> = None;
                loop {
                    match receive.recv_timeout(limit.saturating_sub(start.elapsed())) {
                        Ok(stream) => secondary = Some(stream),
                        Err(mpsc::RecvTimeoutError::Disconnected) => return false,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            let _ = wm.shutdown(Shutdown::Both);
                            if let Some(stream) = secondary {
                                let _ = stream.shutdown(Shutdown::Both);
                            }
                            return true;
                        }
                    }
                }
            })?;
        let result = run(stream, &send);
        drop(send);
        if guard
            .join()
            .map_err(|_| io::Error::other("X11 startup watchdog failed"))?
        {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "XWayland setup timed out").into());
        }
        result
    })
}

fn connect(number: u32, monitor: &mpsc::SyncSender<UnixStream>) -> Result<RustConnection, Error> {
    // Smithay was asked for only the filesystem socket. Do not probe the abstract
    // namespace or another display. A full listener backlog must not block login.
    let path = SocketAddrUnix::new(format!("/tmp/.X11-unix/X{number}"))?;
    let socket = UnixStream::from(net::socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
        None,
    )?);
    net::connect(&socket, &path)?;
    monitor.send(socket.try_clone()?)?;
    let (stream, _) = DefaultStream::from_unix_stream(socket)?;
    Ok(RustConnection::connect_to_stream(stream, 0)?)
}

pub(super) fn start(
    state: &mut ServerState,
    handle: LoopHandle<'static, ServerState>,
    stream: UnixStream,
    client: Client,
    number: u32,
) -> Result<(), Error> {
    check_interrupt()?;
    guarded(stream, SETUP_LIMIT, |socket, monitor| {
        // Keep the WM alive until Smithay dispatches its disconnect, even when
        // the second handshake times out with pending events in the X11 source.
        state.x11.wm = Some(X11Wm::start_wm(handle.clone(), socket, client)?);
        match connect(number, monitor) {
            Ok(connection) => {
                let conn = Arc::new(connection);
                // Pipeline DRI3 before clipboard initialization. Its later atom and
                // XFixes replies guarantee that this earlier reply is already queued.
                let query = conn.query_extension(b"DRI3").ok();
                match state.clipboard.x11.attach(handle, conn.clone(), 0) {
                    Ok(()) => {
                        state.x11.dri3 = query.and_then(|q| q.reply().ok()).map(|r| r.present)
                    }
                    Err(error) => eprintln!("X11 clipboard: {error}"),
                }
                state.x11.focus = Some(conn.clone());
            }
            Err(error) => eprintln!("X11 focus and clipboard connection: {error}"),
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::reexports::rustix::io::{read, write};

    #[test]
    fn stalled_setup_cannot_hold_the_event_loop() {
        if let Err(error) = check_interrupt() {
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
            return;
        }
        for secondary in [false, true] {
            let (client, peer) = UnixStream::pair().unwrap();
            let reader = client.try_clone().unwrap();
            reader.set_nonblocking(true).unwrap();
            let (other, other_peer) = UnixStream::pair().unwrap();
            // Limit the test itself if the timeout mechanism regresses.
            let (done, cancel) = mpsc::channel::<()>();
            let close = thread::spawn(move || {
                let _ = cancel.recv_timeout(Duration::from_secs(5));
                drop((peer, other_peer));
            });
            let start = Instant::now();
            let result = guarded(client, Duration::from_millis(80), |wm, monitor| {
                let socket = if secondary {
                    monitor.send(other.try_clone()?)?;
                    other
                } else {
                    wm
                };
                let (stream, _) = DefaultStream::from_unix_stream(socket)?;
                RustConnection::connect_to_stream(stream, 0)?;
                Ok(())
            });
            // A stalled clipboard must also wake Smithay's existing WM reader.
            let wm_read = read(&reader, &mut [0]);
            drop(done);
            close.join().unwrap();
            assert_eq!(wm_read.unwrap(), 0);
            let error = result.unwrap_err().downcast::<io::Error>().unwrap();
            assert_eq!(error.kind(), io::ErrorKind::TimedOut);
            assert!(start.elapsed() < Duration::from_secs(4));
        }
    }

    #[test]
    fn successful_setup_keeps_both_streams_open() {
        let (client, peer) = UnixStream::pair().unwrap();
        let (other, other_peer) = UnixStream::pair().unwrap();
        let (wm, aux) = guarded(client, SETUP_LIMIT, |wm, monitor| {
            monitor.send(other.try_clone()?)?;
            Ok((wm, other))
        })
        .unwrap();
        for (socket, remote) in [(wm, peer), (aux, other_peer)] {
            assert_eq!(write(&remote, b"a").unwrap(), 1);
            let mut byte = [0];
            assert_eq!(read(&socket, &mut byte).unwrap(), 1);
            assert_eq!(byte, [b'a']);
        }
    }
}

use std::{
    io,
    net::Shutdown,
    os::{fd::AsFd, unix::net::UnixStream},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use wayland_client::Connection;

// Wayland's synchronous round trip polls indefinitely, even with SO_RCVTIMEO.
pub(crate) fn request<T, E: std::error::Error + Send + Sync + 'static>(
    connection: &Connection,
    stage: &str,
    timeout: Duration,
    run: impl FnOnce() -> Result<T, E>,
) -> io::Result<T> {
    let socket = UnixStream::from(connection.as_fd().try_clone_to_owned()?);
    thread::scope(|scope| {
        let started = Instant::now();
        let (cancel, timer) = mpsc::channel::<()>();
        let monitor = thread::Builder::new().spawn_scoped(scope, move || {
            if matches!(
                timer.recv_timeout(timeout.saturating_sub(started.elapsed())),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                let _ = socket.shutdown(Shutdown::Both);
                return true;
            }
            false
        })?;
        let result = run();
        let late = started.elapsed() >= timeout;
        drop(cancel);
        if monitor.join().unwrap() || late {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("Wayland {stage} timed out after {timeout:?}"),
            ));
        }
        result.map_err(io::Error::other)
    })
}

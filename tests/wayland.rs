use std::{
    fs,
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use smithay::reexports::rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    process::{Pid, Signal, kill_process},
};
use wayland_client::{Connection, Dispatch, QueueHandle, protocol::wl_callback};

const TIMEOUT: Duration = Duration::from_secs(5);

struct Server(Child);

impl Server {
    fn start(runtime: Option<&Path>) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_picklede"));
        command
            .arg("--serve")
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env_remove("XDG_RUNTIME_DIR")
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        if let Some(runtime) = runtime {
            command.env("XDG_RUNTIME_DIR", runtime);
        }
        Self(command.spawn().expect("failed to start server"))
    }

    fn wait(&mut self) -> ExitStatus {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "server did not exit in time");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn connect(&mut self, socket: &Path) -> Connection {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            assert!(
                self.0.try_wait().unwrap().is_none(),
                "server exited before connection"
            );
            match UnixStream::connect(socket) {
                Ok(stream) => return Connection::from_socket(stream).unwrap(),
                Err(error) => {
                    assert!(
                        Instant::now() < deadline,
                        "server socket unavailable: {error}"
                    );
                    thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Default)]
struct SyncState {
    done: bool,
}

impl Dispatch<wl_callback::WlCallback, ()> for SyncState {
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

fn sync(connection: &Connection) {
    let mut queue = connection.new_event_queue::<SyncState>();
    connection.display().sync(&queue.handle(), ());
    connection.flush().unwrap();
    let mut state = SyncState::default();
    let deadline = Instant::now() + TIMEOUT;

    while !state.done {
        assert!(Instant::now() < deadline, "wl_display.sync timed out");
        queue.dispatch_pending(&mut state).unwrap();
        if state.done {
            break;
        }
        let Some(read) = queue.prepare_read() else {
            continue;
        };
        let fd = read.connection_fd();
        let mut fds = [PollFd::new(&fd, PollFlags::IN)];
        let timeout =
            Timespec::try_from(deadline.saturating_duration_since(Instant::now())).unwrap();
        assert!(
            poll(&mut fds, Some(&timeout)).unwrap() > 0,
            "wl_display.sync timed out"
        );
        read.read().unwrap();
    }
}

#[test]
fn server_syncs_and_shuts_down_cleanly() {
    for signal in [Signal::TERM, Signal::INT] {
        let runtime = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let mut server = Server::start(Some(runtime.path()));
        let socket = runtime.path().join("picklede-0");

        let first = server.connect(&socket);
        sync(&first);
        drop(first);
        let second = server.connect(&socket);
        sync(&second);

        kill_process(Pid::from_child(&server.0), signal).unwrap();
        assert!(server.wait().success(), "server did not shut down cleanly");
        assert!(
            fs::read_dir(runtime.path()).unwrap().next().is_none(),
            "socket files remain after shutdown"
        );
    }
}

#[test]
fn server_requires_a_runtime_directory() {
    let mut server = Server::start(None);
    assert!(!server.wait().success());
}

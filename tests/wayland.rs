use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use smithay::reexports::rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    process::{Pid, Signal, kill_process},
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    protocol::{wl_callback, wl_output, wl_registry},
};

const TIMEOUT: Duration = Duration::from_secs(5);

#[path = "support/attached_child.rs"]
mod attached_child;
#[path = "support/display_socket.rs"]
mod display_socket;

#[path = "support/x11_clipboard.rs"]
mod x11_clipboard;
#[path = "support/xdg_client.rs"]
#[allow(dead_code)]
mod xdg_client;

struct Server(Child);

impl Server {
    fn start(runtime: Option<&Path>) -> Self {
        let mut command = attached_child::command(env!("CARGO_BIN_EXE_picklede"));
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
            match display_socket::probe(socket) {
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
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = kill_process(Pid::from_child(&self.0), Signal::TERM);
            let until = Instant::now() + TIMEOUT;
            while Instant::now() < until && matches!(self.0.try_wait(), Ok(None)) {
                thread::sleep(Duration::from_millis(10));
            }
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Default)]
struct SyncState {
    done: bool,
    output_count: usize,
    output: Option<wl_output::WlOutput>,
    output_done: bool,
    name: Option<String>,
    position: Option<(i32, i32)>,
    modes: Vec<(wl_output::Mode, i32, i32, i32)>,
    scale: Option<i32>,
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

impl Dispatch<wl_registry::WlRegistry, ()> for SyncState {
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
            && interface == wl_output::WlOutput::interface().name
        {
            state.output_count += 1;
            state.output = Some(registry.bind(name, version.min(4), queue, ()));
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for SyncState {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_output::Event::Geometry { x, y, .. } => state.position = Some((x, y)),
            wl_output::Event::Mode {
                flags,
                width,
                height,
                refresh,
            } => {
                state
                    .modes
                    .push((flags.into_result().unwrap(), width, height, refresh));
            }
            wl_output::Event::Scale { factor } => state.scale = Some(factor),
            wl_output::Event::Name { name } => state.name = Some(name),
            wl_output::Event::Done => state.output_done = true,
            _ => {}
        }
    }
}

fn sync(connection: &Connection) -> SyncState {
    let mut queue = connection.new_event_queue::<SyncState>();
    let _registry = connection.display().get_registry(&queue.handle(), ());
    connection.display().sync(&queue.handle(), ());
    connection.flush().unwrap();
    let mut state = SyncState::default();
    let deadline = Instant::now() + TIMEOUT;

    while !state.done || !state.output_done {
        assert!(
            Instant::now() < deadline,
            "sync or output announcement timed out"
        );
        queue.dispatch_pending(&mut state).unwrap();
        if state.done && state.output_done {
            break;
        }
        connection.flush().unwrap();
        let Some(read) = queue.prepare_read() else {
            continue;
        };
        let fd = read.connection_fd();
        let mut fds = [PollFd::new(&fd, PollFlags::IN)];
        let timeout =
            Timespec::try_from(deadline.saturating_duration_since(Instant::now())).unwrap();
        assert!(
            poll(&mut fds, Some(&timeout)).unwrap() > 0,
            "sync or output announcement timed out"
        );
        xdg_client::read_events(read);
    }
    state
}

#[test]
fn fragmented_callback_waits_for_the_rest_of_the_event() {
    use std::{io::Write, os::unix::net::UnixStream};

    let (client, mut peer) = UnixStream::pair().unwrap();
    let connection = Connection::from_socket(client).unwrap();
    let mut queue = connection.new_event_queue::<SyncState>();
    let mut state = SyncState::default();
    let callback = connection.display().sync(&queue.handle(), ());
    connection.flush().unwrap();

    // The object ID arrives before the remaining wl_callback.done header and serial.
    peer.write_all(&callback.id().protocol_id().to_ne_bytes())
        .unwrap();
    xdg_client::read_events(queue.prepare_read().unwrap());
    assert_eq!(queue.dispatch_pending(&mut state).unwrap(), 0);
    assert!(!state.done);
    peer.write_all(&(12u32 << 16).to_ne_bytes()).unwrap();
    peer.write_all(&1u32.to_ne_bytes()).unwrap();
    xdg_client::read_events(queue.prepare_read().unwrap());
    queue.dispatch_pending(&mut state).unwrap();
    assert!(state.done);
}

fn assert_virtual_output(state: &SyncState) {
    assert_eq!(state.output_count, 1);
    assert_eq!(state.output.as_ref().unwrap().version(), 4);
    assert_eq!(state.name.as_deref(), Some("HEADLESS-1"));
    assert_eq!(state.position, Some((0, 0)));
    assert_eq!(state.scale, Some(1));
    assert_eq!(
        state.modes,
        [(
            wl_output::Mode::Current | wl_output::Mode::Preferred,
            1280,
            720,
            60_000
        )]
    );
}

#[test]
fn disconnected_window_leaves_other_client_running_until_server_shutdown() {
    use xdg_client::{InputEvent, XdgClient};

    for signal in [Signal::TERM, Signal::INT, Signal::HUP] {
        let runtime = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let sentinel = runtime.path().join("unrelated-file");
        fs::write(&sentinel, b"keep this file").unwrap();
        let mut server = Server::start(Some(runtime.path()));
        let socket = runtime.path().join("picklede-0");

        let mut windows = Vec::new();
        for index in 0..2 {
            let connection = server.connect(&socket);
            let initial = sync(&connection);
            assert_virtual_output(&initial);
            // The XDG client owns a separate output binding and event queue.
            initial.output.unwrap().release();
            let mut client = XdgClient::new(connection.clone());
            client.discover_globals();
            for _ in 0..3 {
                client.roundtrip(|| {});
            }
            assert!(client.input_ready());
            let surface = client.create_surface();
            let (shell, role) = client.create_toplevel(&surface);
            surface.commit();
            client.roundtrip(|| {});
            let size = (1280 / (index + 1), 720);
            assert_eq!(client.latest_size(), size);
            assert_eq!(client.toplevel_states().len(), 4);
            shell.ack_configure(client.configure_serials()[0]);
            let buffer = client.create_solid_buffer(size, 0xff00ff00);
            surface.attach(Some(&buffer), 0, 0);
            surface.damage_buffer(0, 0, size.0, size.1);
            client.request_frame(&surface);
            surface.commit();
            client.roundtrip(|| {});
            assert_eq!(client.frames(), 1);
            assert_eq!(client.take_output_changes(), [(true, "HEADLESS-1".into())]);
            windows.push((connection, client, surface, shell, role, buffer));
        }
        let mut first = windows.remove(0);
        first.1.roundtrip(|| {});
        assert_eq!(first.1.latest_size(), (640, 720));
        let (connection, mut client, surface, shell, _role, _buffer) = windows.pop().unwrap();
        client.roundtrip(|| {});
        client.take_input_events();
        first.1.disconnect();
        drop(first);
        let deadline = Instant::now() + TIMEOUT;
        loop {
            client.roundtrip(|| {});
            if client
                .take_input_events()
                .contains(&InputEvent::PointerEnter(surface.clone(), 0.0, 0.0))
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "disconnected window still owns pointer focus"
            );
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(client.latest_size(), (1280, 720));
        shell.ack_configure(*client.configure_serials().last().unwrap());
        let resized_buffer = client.create_solid_buffer((1280, 720), 0xff00ff00);
        surface.attach(Some(&resized_buffer), 0, 0);
        surface.damage_buffer(0, 0, 1280, 720);
        client.request_frame(&surface);
        surface.commit();
        client.roundtrip(|| {});
        assert_eq!(client.frames(), 2, "surviving client stopped rendering");
        assert!(server.0.try_wait().unwrap().is_none());

        kill_process(Pid::from_child(&server.0), signal).unwrap();
        let status = server.wait();
        assert!(
            status.success(),
            "server did not shut down cleanly on {signal:?}: {status}"
        );
        assert!(!socket.exists());
        assert!(!runtime.path().join("picklede-0.lock").exists());
        assert_eq!(fs::read(&sentinel).unwrap(), b"keep this file");
        assert_eq!(fs::read_dir(runtime.path()).unwrap().count(), 1);
        let mut fds = [PollFd::new(&connection, PollFlags::IN)];
        assert!(poll(&mut fds, Some(&Timespec::try_from(TIMEOUT).unwrap())).unwrap() > 0);
        assert!(
            fds[0].revents().contains(PollFlags::HUP),
            "server retained the client socket"
        );
    }
}

#[test]
#[cfg(target_os = "linux")]
fn compositor_stops_if_its_spawning_thread_exits() {
    let runtime = tempfile::tempdir().unwrap();
    let child_dir = runtime.path().to_owned();
    let (send, receive) = std::sync::mpsc::channel();
    let (finish, release) = std::sync::mpsc::channel::<()>();
    // Linux delivers the parent death signal when the thread that spawned it exits.
    let driver = thread::spawn(move || {
        send.send(Server::start(Some(&child_dir))).unwrap();
        let _ = release.recv_timeout(TIMEOUT);
    });
    let mut server = receive.recv_timeout(TIMEOUT).unwrap();
    let _client = server.connect(&runtime.path().join("picklede-0"));
    drop(finish);
    driver.join().unwrap();
    assert!(server.wait().success());
    assert!(fs::read_dir(runtime.path()).unwrap().next().is_none());
}

#[test]
#[cfg(target_os = "linux")]
fn full_display_queue_returns_to_the_startup_loop() {
    let runtime = tempfile::tempdir().unwrap();
    let path = runtime.path().join("busy");
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    smithay::reexports::rustix::net::listen(&listener, 0).unwrap();
    let _first = display_socket::probe(&path).unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    let worker = thread::spawn(move || send.send(display_socket::probe(&path)).unwrap());
    let result = receive.recv_timeout(Duration::from_secs(2));
    // Release a blocked connect on regression before joining the helper.
    drop(listener);
    worker.join().unwrap();
    assert_eq!(
        result.unwrap().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn server_requires_a_runtime_directory() {
    let mut server = Server::start(None);
    assert!(!server.wait().success());
}

#[test]
fn native_output_rejects_non_drm_input_without_changing_it() {
    use std::io::{Read, Seek, SeekFrom, Write};

    let runtime = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let mut input = tempfile::tempfile_in(runtime.path()).unwrap();
    input.write_all(b"private native output test").unwrap();
    let mut server = Server(
        attached_child::command(env!("CARGO_BIN_EXE_picklede"))
            .args(["--serve", "--drm-lease-stdin"])
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env("XDG_RUNTIME_DIR", runtime.path())
            .stdin(input.try_clone().unwrap())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    assert!(!server.wait().success());
    let mut error = String::new();
    server
        .0
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut error)
        .unwrap();
    #[cfg(all(feature = "native-drm", target_os = "linux"))]
    assert!(error.contains("native DRM output:"), "{error}");
    #[cfg(not(all(feature = "native-drm", target_os = "linux")))]
    assert!(
        error.contains("requires Linux and the native-drm Cargo feature"),
        "{error}"
    );
    input.seek(SeekFrom::Start(0)).unwrap();
    let mut contents = String::new();
    input.read_to_string(&mut contents).unwrap();
    assert_eq!(contents, "private native output test");
    assert!(fs::read_dir(runtime.path()).unwrap().next().is_none());
}

#[test]
fn client_creates_configures_and_destroys_a_toplevel() {
    let runtime = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let mut server = Server::start(Some(runtime.path()));
    let connection = server.connect(&runtime.path().join("picklede-0"));
    let mut client = xdg_client::XdgClient::new(connection);
    client.discover_globals();
    client.roundtrip(|| {});
    let surface = client.create_surface();
    client.roundtrip(|| {});
    assert!(client.configure_serials().is_empty());

    let (xdg_surface, toplevel) = client.create_toplevel(&surface);
    client.roundtrip(|| {});
    assert!(client.configure_serials().is_empty());
    assert_eq!(client.toplevel_configures(), 0);

    surface.commit();
    client.roundtrip(|| {});
    assert_eq!(client.configure_serials().len(), 1);
    assert_eq!(client.toplevel_configures(), 1);
    assert!(!client.close_requested());
    xdg_surface.ack_configure(client.configure_serials()[0]);
    client.roundtrip(|| {});
    assert_eq!(client.configure_serials().len(), 1);

    let buffer = client.create_buffer();
    assert!(client.input_ready(), "missing seat capabilities or keymap");
    client.set_input_region(
        &surface,
        xdg_client::WINDOW_SIZE.0,
        xdg_client::WINDOW_SIZE.1,
    );
    surface.attach(Some(&buffer), 0, 0);
    surface.damage_buffer(0, 0, xdg_client::WINDOW_SIZE.0, xdg_client::WINDOW_SIZE.1);
    client.request_frame(&surface);
    surface.commit();
    client.roundtrip(|| {});
    assert_eq!(client.frames(), 1);
    assert!(
        client
            .take_input_events()
            .contains(&xdg_client::InputEvent::PointerEnter(
                surface.clone(),
                0.0,
                0.0,
            ))
    );

    surface.attach(None, 0, 0);
    surface.commit();
    client.roundtrip(|| {});
    assert_eq!(client.released_buffers(), 1);
    buffer.destroy();
    toplevel.destroy();
    xdg_surface.destroy();
    surface.destroy();
    client.roundtrip(|| {});

    kill_process(Pid::from_child(&server.0), Signal::TERM).unwrap();
    assert!(server.wait().success());
    assert!(fs::read_dir(runtime.path()).unwrap().next().is_none());
}

#[test]
fn native_input_rejects_ordinary_files_without_reading_them() {
    use std::io::{Read, Seek, SeekFrom, Write};

    for option in ["--keyboard-fd", "--pointer-fd"] {
        let runtime = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let mut input = tempfile::tempfile_in(runtime.path()).unwrap();
        input.write_all(b"private input descriptor test").unwrap();
        input.seek(SeekFrom::Start(0)).unwrap();
        let mut server = Server(
            attached_child::command(env!("CARGO_BIN_EXE_picklede"))
                .args(["--serve", option, "0"])
                .env_remove("DISPLAY")
                .env_remove("WAYLAND_DISPLAY")
                .env_remove("WAYLAND_SOCKET")
                .env("XDG_RUNTIME_DIR", runtime.path())
                .stdin(input.try_clone().unwrap())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        assert!(!server.wait().success());
        let mut error = String::new();
        server
            .0
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut error)
            .unwrap();
        #[cfg(all(feature = "native-input", target_os = "linux"))]
        assert!(error.contains("native input:"), "{error}");
        #[cfg(not(all(feature = "native-input", target_os = "linux")))]
        assert!(
            error.contains("requires Linux and the native-input Cargo feature"),
            "{error}"
        );
        assert_eq!(input.stream_position().unwrap(), 0, "input was read");
        let mut contents = String::new();
        input.read_to_string(&mut contents).unwrap();
        assert_eq!(contents, "private input descriptor test");
        assert!(fs::read_dir(runtime.path()).unwrap().next().is_none());
    }
}

fn ctl(runtime: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new("timeout");
    cmd.arg("12s")
        .arg(env!("CARGO_BIN_EXE_picklede"))
        .arg("--ctl")
        .args(args)
        .env("XDG_RUNTIME_DIR", runtime)
        .env("WAYLAND_DISPLAY", "picklede-0")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .stdin(Stdio::null());
    cmd
}

#[test]
fn control_cli_reports_changes_to_subscribers_and_handles_bad_commands() {
    use std::io::{BufRead, BufReader};
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(Some(dir.path()));
    let connection = server.connect(&dir.path().join("picklede-0"));
    let socket = dir.path().join("picklede-0.ctl");
    let png = ctl(dir.path(), &["screenshot", "8", "0", "22", "12"])
        .output()
        .unwrap();
    assert!(png.status.success(), "{:?}", png.stderr);
    let image = png::Decoder::new(std::io::Cursor::new(png.stdout))
        .read_info()
        .unwrap();
    assert_eq!((image.info().width, image.info().height), (22, 12));
    assert_eq!(
        fs::metadata(&socket).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let mut watch = Server(
        ctl(dir.path(), &["watch"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut lines = BufReader::new(watch.0.stdout.take().unwrap()).lines();
    let mut next =
        || serde_json::from_str::<serde_json::Value>(&lines.next().unwrap().unwrap()).unwrap();
    assert_eq!(next()["active"], 1);
    let run = |args: &[&str]| {
        let out = ctl(dir.path(), args).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    assert_eq!(run(&["outputs", "2"]), "ok\n");
    assert_eq!(run(&["clipboard"]), "[]\n");
    assert_eq!(run(&["clipboard", "search", "example"]), "[]\n");
    assert_eq!(next()["outputs"].as_array().unwrap().len(), 2);
    assert_eq!(sync(&connection).output_count, 2);
    assert_eq!(run(&["workspace", "2"]), "ok\n");
    assert_eq!(next()["active"], 2);
    // Read-only requests must not duplicate events. Sharing changes need no redraw.
    assert!(!run(&["query"]).is_empty());
    assert_eq!(run(&["share", "start"]), "ok\n");
    assert_eq!(next()["sharing"], true);
    assert_eq!(run(&["share", "stop"]), "ok\n");
    assert_eq!(next()["sharing"], false);
    let bad = ctl(dir.path(), &["workspace", "700"]).output().unwrap();
    assert!(!bad.status.success());
    let snapshot: serde_json::Value = serde_json::from_str(&run(&["query"])).unwrap();
    assert_eq!(snapshot["active"], 2);
    assert_eq!(snapshot["workspaces"].as_array().unwrap().len(), 10);
    assert_eq!(snapshot["windows"], serde_json::json!([]));
    run(&["outputs", "1"]);
    assert_eq!(next()["outputs"].as_array().unwrap().len(), 1);
    assert_eq!(sync(&connection).output_count, 1);
    kill_process(Pid::from_child(&server.0), Signal::TERM).unwrap();
    assert!(server.wait().success());
    assert!(!socket.exists());
    let _ = watch.wait();
}

#[test]
fn launch_choice_reaches_a_real_client() {
    const CHILD: &str = "PICKLEDE_TEST_LAUNCHED_CLIENT";
    if std::env::var_os(CHILD).as_deref() == Some(std::ffi::OsStr::new("1")) {
        let dir = Path::new(&std::env::var_os("XDG_RUNTIME_DIR").unwrap()).to_owned();
        let connection =
            Connection::from_socket(display_socket::probe(&dir.join("picklede-0")).unwrap())
                .unwrap();
        let mut c = xdg_client::XdgClient::new(connection);
        c.discover_globals();
        c.roundtrip(|| {});
        let surface = c.create_surface();
        let (shell, role) = c.create_toplevel(&surface);
        role.set_app_id("org.picklede.test".into());
        surface.commit();
        c.roundtrip(|| {});
        shell.ack_configure(c.configure_serials()[0]);
        let pixels = c.create_buffer();
        surface.attach(Some(&pixels), 0, 0);
        surface.commit();
        c.roundtrip(|| {});
        let out = ctl(&dir, &["query"]).output().unwrap();
        assert!(out.status.success());
        fs::write(dir.join("result.tmp"), out.stdout).unwrap();
        fs::rename(dir.join("result.tmp"), dir.join("result")).unwrap();
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(Some(dir.path()));
    let _connection = server.connect(&dir.path().join("picklede-0"));
    let out = ctl(
        dir.path(),
        &[
            "launch",
            "workspace=6",
            "lock",
            "floating",
            "--",
            "/usr/bin/env",
            "PICKLEDE_TEST_LAUNCHED_CLIENT=1",
            std::env::current_exe().unwrap().to_str().unwrap(),
            "--exact",
            "launch_choice_reaches_a_real_client",
            "--test-threads=1",
        ],
    )
    .output()
    .unwrap();
    assert!(out.status.success(), "{out:?}");
    let deadline = Instant::now() + Duration::from_secs(12);
    let result = dir.path().join("result");
    while !result.exists() {
        assert!(
            Instant::now() < deadline,
            "launched client did not report its state"
        );
        thread::sleep(Duration::from_millis(25));
    }
    let state: serde_json::Value = serde_json::from_slice(&fs::read(result).unwrap()).unwrap();
    let window = &state["windows"][0];
    assert_eq!(window["workspace"], 6);
    assert_eq!(window["app_id"], "org.picklede.test");
    assert_eq!(window["floating"], true);
    assert_eq!(window["locked"], true);
    assert_eq!(state["active"], 1);
    kill_process(Pid::from_child(&server.0), Signal::TERM).unwrap();
    assert!(server.wait().success());
}

#[test]
fn private_xwayland_fullscreen_notifies_the_client_and_restores_the_tiled_origin() {
    use smithay::reexports::x11rb::{
        self,
        connection::Connection as XConnection,
        protocol::{Event, xproto::*},
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let profile = path.join("picklede");
    fs::create_dir(&profile).unwrap();
    fs::write(
        profile.join("config.toml"),
        "xwayland=true\ndefault_layout='tabbed'\n",
    )
    .unwrap();
    fs::write(
        profile.join("desktop.json"),
        r#"{"tab_height":28,"effects":{"border":2,"inner_gap":12,"outer_gap":16,"animation":"slide_up","duration_ms":80}}"#,
    ).unwrap();
    let mut server = Server(
        attached_child::command(env!("CARGO_BIN_EXE_picklede"))
            .arg("--serve")
            .env("XDG_RUNTIME_DIR", path)
            .env("XDG_CONFIG_HOME", path)
            .env("PICKLEDE_PREVIEW_DIR", path)
            .env("PICKLEDE_OUTPUT_SIZE", "1920x1080")
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env_remove("XAUTHORITY")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let _seat = server.connect(&path.join("picklede-0"));
    let query = || {
        let out = ctl(path, &["query"]).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let limit = Instant::now() + Duration::from_secs(12);
    let display = loop {
        let snapshot = query();
        if let Some(name) = snapshot["x11_display"].as_str() {
            assert_eq!(snapshot["effects"]["outer_gap"], 16);
            assert!(name.strip_prefix(':').unwrap().parse::<u32>().unwrap() >= 1000);
            break name.to_owned();
        }
        assert!(Instant::now() < limit);
        thread::sleep(Duration::from_millis(40));
    };
    let (x, screen) = x11rb::connect(Some(&display)).unwrap();
    let root = x.setup().roots[screen].root;
    let id = x.generate_id().unwrap();
    x.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        id,
        root,
        0,
        0,
        320,
        240,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new().event_mask(EventMask::STRUCTURE_NOTIFY),
    )
    .unwrap()
    .check()
    .unwrap();
    let atom = |name| x.intern_atom(false, name).unwrap().reply().unwrap().atom;
    let state = atom(b"_NET_WM_STATE");
    let fullscreen = atom(b"_NET_WM_STATE_FULLSCREEN");
    let request = |enable: bool| {
        x.send_event(
            false,
            root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            ClientMessageEvent::new(32, id, state, [enable as u32, fullscreen, 0, 1, 0]),
        )
        .unwrap();
        x.flush().unwrap();
    };
    let check = |expected: [i32; 4]| {
        let deadline = Instant::now() + TIMEOUT;
        let mut notified = None;
        loop {
            let origin = x
                .translate_coordinates(id, root, 0, 0)
                .unwrap()
                .reply()
                .unwrap();
            let size = x.get_geometry(id).unwrap().reply().unwrap();
            let actual = [
                i32::from(origin.dst_x),
                i32::from(origin.dst_y),
                i32::from(size.width),
                i32::from(size.height),
            ];
            while let Some(event) = x.poll_for_event().unwrap() {
                if let Event::ConfigureNotify(event) = event
                    && event.window == id
                {
                    notified = Some([i32::from(event.width), i32::from(event.height)]);
                }
            }
            if actual == expected && notified == Some([expected[2], expected[3]]) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "root geometry {actual:?}, last ConfigureNotify {notified:?}, expected {expected:?}"
            );
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(query()["windows"][0]["rect"], serde_json::json!(expected));
    };
    x.map_window(id).unwrap();
    x.flush().unwrap();
    let tiled = [18, 46, 1884, 1016];
    check(tiled);
    request(true);
    // A racing client resize must not put the old tab or gap offsets back in fullscreen.
    x.configure_window(
        id,
        &ConfigureWindowAux::new()
            .x(18)
            .y(46)
            .width(1884)
            .height(1016),
    )
    .unwrap();
    x.flush().unwrap();
    check([0, 0, 1920, 1080]);
    for (px, py) in [(960, 100), (960, 540), (960, 980), (200, 540), (1720, 540)] {
        let local = x
            .translate_coordinates(root, id, px, py)
            .unwrap()
            .reply()
            .unwrap();
        assert_eq!((local.dst_x, local.dst_y), (px, py));
    }
    request(false);
    check(tiled);

    // A raised title bar must also disappear from the X11 origin in fullscreen.
    fs::write(
        profile.join("desktop.json"),
        r#"{"title_bar":"thin_3d","tab_height":36,"theme":"Mist · Steel","effects":{"border":2,"outer_gap":16}}"#,
    )
    .unwrap();
    assert!(ctl(path, &["reload"]).status().unwrap().success());
    let thin = [18, 42, 1884, 1020];
    check(thin);
    let current = query();
    assert_eq!(current["theme"], "Mist · Steel");
    assert_eq!(current["title_bar"], "thin_3d");
    assert_eq!(current["tab_height"], 24);
    request(true);
    check([0, 0, 1920, 1080]);
    for (x_root, y_root) in [(960, 100), (960, 540), (960, 980)] {
        let local = x
            .translate_coordinates(root, id, x_root, y_root)
            .unwrap()
            .reply()
            .unwrap();
        assert_eq!((local.dst_x, local.dst_y), (x_root, y_root));
    }
    request(false);
    check(thin);
}

#[test]
fn private_xwayland_client_shares_layout_and_focus_with_xdg() {
    use smithay::reexports::x11rb::{
        self,
        connection::Connection as XConnection,
        protocol::xproto::{AtomEnum, ConnectionExt, CreateWindowAux, PropMode, WindowClass},
        wrapper::ConnectionExt as _,
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let config = path.join("test.toml");
    fs::write(
        &config,
        "xwayland=true\n[[rules]]\napp_id='Steam'\nworkspace=1\n\
         [[rules]]\napp_id='org.picklede.Preferences'\nfloating=true\n",
    )
    .unwrap();
    let mut server = Server(
        attached_child::command(env!("CARGO_BIN_EXE_picklede"))
            .arg("--serve")
            .arg("--config")
            .arg(&config)
            .env("XDG_RUNTIME_DIR", path)
            .env("XDG_CONFIG_HOME", path)
            .env("PICKLEDE_PREVIEW_DIR", path)
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env_remove("XAUTHORITY")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let connection = server.connect(&path.join("picklede-0"));
    let wait_for = |predicate: fn(&serde_json::Value) -> bool| {
        let limit = Instant::now() + Duration::from_secs(12);
        loop {
            let out = ctl(path, &["query"]).output().unwrap();
            assert!(out.status.success(), "{out:?}");
            let state: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            if predicate(&state) {
                break state;
            }
            assert!(Instant::now() < limit, "state did not converge: {state}");
            thread::sleep(Duration::from_millis(80));
        }
    };
    let snapshot = wait_for(|s| s["x11_display"].is_string());
    assert_eq!(snapshot["xwayland_next_login"], true);
    let name = snapshot["x11_display"].as_str().unwrap();
    assert!(name.strip_prefix(':').unwrap().parse::<u32>().unwrap() >= 1000);
    let (x, screen) = x11rb::connect(Some(name)).unwrap();
    let root = &x.setup().roots[screen];
    let wid = x.generate_id().unwrap();
    x.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        wid,
        root.root,
        0,
        0,
        200,
        150,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new().background_pixel(root.white_pixel),
    )
    .unwrap()
    .check()
    .unwrap();
    x.change_property8(
        PropMode::REPLACE,
        wid,
        AtomEnum::WM_CLASS,
        AtomEnum::STRING,
        b"steam\0Steam\0",
    )
    .unwrap();
    x.map_window(wid).unwrap();
    x.flush().unwrap();
    wait_for(|s| s["windows"][0]["app_id"] == "Steam" && s["windows"][0]["rect"][2] == 1280);
    let dialog = x.generate_id().unwrap();
    x.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        dialog,
        root.root,
        0,
        0,
        100,
        80,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new().background_pixel(root.black_pixel),
    )
    .unwrap()
    .check()
    .unwrap();
    x.change_property32(
        PropMode::REPLACE,
        dialog,
        AtomEnum::WM_TRANSIENT_FOR,
        AtomEnum::WINDOW,
        &[wid],
    )
    .unwrap();
    x.map_window(dialog).unwrap();
    x.flush().unwrap();
    let pair = wait_for(|s| s["windows"][1]["floating"] == true);
    assert_eq!(pair["windows"][0]["group"], pair["windows"][1]["group"]);
    fs::create_dir_all(path.join("picklede")).unwrap();
    fs::write(
        path.join("picklede/desktop.json"),
        r#"{"wayland_only":true}"#,
    )
    .unwrap();
    assert!(ctl(path, &["reload"]).status().unwrap().success());
    let pending = wait_for(|_| true);
    assert_eq!(pending["xwayland_next_login"], false);
    assert_eq!(pending["xwayland"], true);
    assert_eq!(pending["x11_display"], name);
    assert_eq!(pending["windows"].as_array().unwrap().len(), 2);
    let run = |args: &[&str]| {
        let out = ctl(path, args).output().unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    // Check the actual stacking order, since focus alone cannot detect a covered window.
    let center = |expected: [u8; 3]| {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let out = ctl(path, &["screenshot", "640", "360", "1", "1"])
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            let mut reader = png::Decoder::new(std::io::Cursor::new(out.stdout))
                .read_info()
                .unwrap();
            let mut pixel = [0; 3];
            reader.next_frame(&mut pixel).unwrap();
            if pixel == expected {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "expected {expected:?}, got {pixel:?}"
            );
            thread::sleep(Duration::from_millis(30));
        }
    };
    center([0; 3]);
    let mut settings = xdg_client::XdgClient::new(server.connect(&path.join("picklede-0")));
    settings.discover_globals();
    settings.roundtrip(|| {});
    let native = settings.create_surface();
    let (shell, role) = settings.create_toplevel(&native);
    role.set_app_id("org.picklede.Preferences".into());
    role.set_title("PickleDE Settings".into());
    native.commit();
    settings.roundtrip(|| {});
    shell.ack_configure(settings.configure_serials()[0]);
    native.attach(
        Some(&settings.create_solid_buffer((1280, 720), 0xff337799)),
        0,
        0,
    );
    native.commit();
    settings.roundtrip(|| {});
    let raised = wait_for(|s| s["windows"][0]["maximized"] == true);
    let dialog_id = pair["windows"][1]["id"].to_string();
    let settings_id = raised["windows"][0]["id"].to_string();
    center([0x33, 0x77, 0x99]);
    for recall in [&["preferences"][..], &["focus", "window", &settings_id]] {
        run(&["focus", "window", &dialog_id]);
        center([0; 3]);
        run(recall);
        center([0x33, 0x77, 0x99]);
    }
    // Giving a tile keyboard focus must not raise it through either floating layer.
    let tile_id = pair["windows"][0]["id"].to_string();
    run(&["focus", "window", &tile_id]);
    center([0x33, 0x77, 0x99]);
    settings.disconnect();
    center([0; 3]);
    x.destroy_window(dialog).unwrap();
    x.flush().unwrap();
    wait_for(|s| s["windows"].as_array().unwrap().len() == 1);
    run(&["workspace", "2"]);
    let attention = |urgent| {
        x11rb::properties::WmHints {
            urgent,
            ..Default::default()
        }
        .set(&x, wid)
        .unwrap()
        .check()
        .unwrap();
    };
    attention(true);
    let alert = wait_for(|s| s["workspaces"][0]["urgent"] == true);
    assert_eq!(alert["active"], 2);
    attention(false);
    wait_for(|s| s["workspaces"][0]["urgent"].is_null());
    attention(true);
    wait_for(|s| s["workspaces"][0]["urgent"] == true);
    run(&["workspace", "1"]);
    wait_for(|s| s["active"] == 1 && s["workspaces"][0]["urgent"].is_null());
    run(&["layout", "tabbed"]);
    let label = || {
        let out = ctl(path, &["screenshot", "0", "0", "1280", "18"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        out.stdout
    };
    let before = label();
    x.change_property8(
        PropMode::REPLACE,
        wid,
        AtomEnum::WM_NAME,
        AtomEnum::STRING,
        b"Private game library",
    )
    .unwrap();
    x.flush().unwrap();
    wait_for(|s| s["windows"][0]["title"] == "Private game library");
    assert_ne!(before, label());
    run(&["layout", "horizontal"]);
    let mut c = xdg_client::XdgClient::new(connection);
    c.discover_globals();
    c.roundtrip(|| {});
    let surface = c.create_surface();
    let (shell, role) = c.create_toplevel(&surface);
    role.set_app_id("steam_app_123".into());
    surface.commit();
    c.roundtrip(|| {});
    shell.ack_configure(c.configure_serials()[0]);
    let buffer = c.create_buffer();
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    c.roundtrip(|| {});
    let both = wait_for(|s| s["windows"][1]["rect"][2] == 640);
    assert_eq!(both["windows"][0]["group"], both["windows"][1]["group"]);
    run(&["focus", "left"]);
    wait_for(|s| s["workspaces"][0]["focus"] == s["windows"][1]["id"]);
    run(&["move", "workspace", "3"]);
    run(&["workspace", "3"]);
    wait_for(|s| s["windows"][1]["workspace"] == 3 && s["windows"][1]["rect"][2] == 1280);
    x.destroy_window(wid).unwrap();
    x.flush().unwrap();
    wait_for(|s| s["windows"].as_array().unwrap().len() == 1);
    drop(x);
    kill_process(Pid::from_child(&server.0), Signal::TERM).unwrap();
    assert!(server.wait().success());
    assert!(!Path::new(&format!("/tmp/.X11-unix/X{}", &name[1..])).exists());
    assert!(!Path::new(&format!("/tmp/.X{}-lock", &name[1..])).exists());
}

#[test]
fn nested_frame_reaches_a_private_parent_and_closes_cleanly() {
    const LOCKER: &str = "PICKLEDE_TEST_LOCKER";
    if std::env::var_os(LOCKER).is_some() {
        let runtime = std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap());
        let socket = runtime.join(std::env::var_os("WAYLAND_DISPLAY").unwrap());
        let connection = Connection::from_socket(display_socket::probe(&socket).unwrap()).unwrap();
        let mut locker = xdg_client::XdgClient::new(connection);
        locker.discover_globals();
        locker.roundtrip(|| {});
        let surface = locker.create_surface();
        let (lock, _role) = locker.lock_desktop(&surface);
        let until = Instant::now() + TIMEOUT;
        while !locker.lock_status().0 {
            assert!(Instant::now() < until);
            locker.roundtrip(|| {});
            thread::sleep(Duration::from_millis(10));
        }
        if !runtime.join("confirmed").exists() {
            // Disconnect without unlocking. The desktop must stay isolated.
            fs::write(runtime.join("confirmed"), []).unwrap();
            return;
        }
        fs::write(runtime.join("replacement"), []).unwrap();
        while !runtime.join("allow-unlock").exists() {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(10));
        }
        lock.unlock_and_destroy();
        locker.roundtrip(|| {});
        fs::write(runtime.join("unlocked"), []).unwrap();
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path();
    let locker = runtime.join("picklede-lock");
    fs::write(
        &locker,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$XDG_RUNTIME_DIR/lock-args\"\nexec \"$PICKLEDE_TEST_LOCKER\" --exact nested_frame_reaches_a_private_parent_and_closes_cleanly\n",
    ).unwrap();
    fs::set_permissions(&locker, fs::Permissions::from_mode(0o700)).unwrap();
    let mut parent = Server::start(Some(runtime));
    let _connection = parent.connect(&runtime.join("picklede-0"));
    let mut child = Server(
        attached_child::command(env!("CARGO_BIN_EXE_picklede"))
            .args(["--serve", "--nested"])
            .env("PATH", runtime)
            .env(LOCKER, std::env::current_exe().unwrap())
            .env("XDG_RUNTIME_DIR", runtime)
            .env("XDG_CONFIG_HOME", runtime)
            .env("WAYLAND_DISPLAY", "picklede-0")
            .env_remove("WAYLAND_SOCKET")
            .env_remove("DISPLAY")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let mut c = xdg_client::XdgClient::new(child.connect(&runtime.join("picklede-1")));
    c.discover_globals();
    c.roundtrip(|| {});
    let surface = c.create_surface();
    let (shell, _role) = c.create_toplevel(&surface);
    surface.commit();
    c.roundtrip(|| {});
    shell.ack_configure(c.configure_serials()[0]);
    for color in [0xff882233, 0xff115533, 0xff33aa77] {
        let buffer = c.create_solid_buffer((8, 8), color);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage(0, 0, 8, 8);
        surface.commit();
        c.roundtrip(|| {});
        let until = Instant::now() + TIMEOUT;
        loop {
            let out = ctl(runtime, &["screenshot", "1", "1", "1", "1"])
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            let mut reader = png::Decoder::new(std::io::Cursor::new(out.stdout))
                .read_info()
                .unwrap();
            let mut pixel = [0; 3];
            reader.next_frame(&mut pixel).unwrap();
            if pixel == color.to_be_bytes()[1..] {
                break;
            }
            assert!(Instant::now() < until, "parent pixel: {pixel:?}");
            thread::sleep(Duration::from_millis(40));
        }
    }
    // Alternate narrow changes across one row. Each parent frame must retain
    // the previous slot's updates, including the untouched pixels in between.
    let mut pixels = [0xff33aa77u32; 64];
    for (index, columns) in [&[0][..], &[7], &[0, 7], &[2], &[5], &[1, 6]]
        .into_iter()
        .enumerate()
    {
        for &x in columns {
            pixels[40 + x] = 0xff445500 + index as u32;
            surface.damage(x as i32, 5, 1, 1);
        }
        let buffer = c.create_pixels_buffer((8, 8), &pixels);
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        c.roundtrip(|| {});
        let expected: Vec<_> = pixels
            .iter()
            .flat_map(|value| value.to_be_bytes().into_iter().skip(1))
            .collect();
        let until = Instant::now() + TIMEOUT;
        loop {
            let out = ctl(runtime, &["screenshot", "0", "0", "8", "8"])
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            let mut reader = png::Decoder::new(std::io::Cursor::new(out.stdout))
                .read_info()
                .unwrap();
            let mut actual = [0; 8 * 8 * 3];
            reader.next_frame(&mut actual).unwrap();
            if actual.as_slice() == expected {
                break;
            }
            assert!(Instant::now() < until, "lost narrow update {index}");
            thread::sleep(Duration::from_millis(10));
        }
    }
    // Cursor-only commits should deliver animation frames without a desktop redraw.
    let cursor = c.create_surface();
    c.set_cursor(Some(&cursor));
    for frame in 1..=6 {
        let buffer = c.create_solid_buffer((12, 9), 0xff112200 + frame);
        cursor.attach(Some(&buffer), 0, 0);
        cursor.damage(0, 0, 12, 9);
        c.request_frame(&cursor);
        cursor.commit();
        c.roundtrip(|| {});
        assert_eq!(c.frames(), frame as usize);
    }
    c.set_cursor(None);
    cursor.destroy();
    c.roundtrip(|| {});
    // A hidden parent surface cannot acknowledge the child's lock frame.
    let control = |socket: &str, args: &[&str]| {
        let out = ctl(runtime, args)
            .env("WAYLAND_DISPLAY", socket)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        out.stdout
    };
    let wait_for_lock = |confirmed: bool| {
        let until = Instant::now() + TIMEOUT;
        loop {
            let snapshot: serde_json::Value =
                serde_json::from_slice(&control("picklede-1", &["query"])).unwrap();
            if snapshot["lock_confirmed"] == confirmed
                && runtime.join("confirmed").exists() == confirmed
            {
                assert_eq!(snapshot["locked"], true);
                assert!(snapshot.get("windows").is_none());
                break;
            }
            assert!(Instant::now() < until, "lock state: {snapshot}");
            thread::sleep(Duration::from_millis(20));
        }
    };
    control("picklede-0", &["workspace", "2"]);
    control("picklede-1", &["lock-session"]);
    wait_for_lock(false);
    assert_eq!(
        fs::read_to_string(runtime.join("lock-args")).unwrap(),
        "-c\n1c1a19\n"
    );
    for args in [
        &["input-status"][..],
        &["clipboard", "search", "example"],
        &["clipboard", "usage"],
        &["clipboard", "clear"],
    ] {
        let denied = ctl(runtime, args)
            .env("WAYLAND_DISPLAY", "picklede-1")
            .output()
            .unwrap();
        assert!(!denied.status.success());
        assert!(String::from_utf8_lossy(&denied.stderr).contains("session locked"));
    }
    control("picklede-0", &["workspace", "1"]);
    wait_for_lock(true);
    let until = Instant::now() + TIMEOUT;
    while !runtime.join("replacement").exists() {
        let snapshot: serde_json::Value =
            serde_json::from_slice(&control("picklede-1", &["query"])).unwrap();
        assert_eq!(snapshot["locked"], true);
        assert!(snapshot.get("windows").is_none());
        assert!(Instant::now() < until, "missing replacement locker");
        thread::sleep(Duration::from_millis(40));
    }
    wait_for_lock(true);
    assert!(
        !ctl(runtime, &["screenshot"])
            .env("WAYLAND_DISPLAY", "picklede-1")
            .output()
            .unwrap()
            .status
            .success()
    );
    fs::write(runtime.join("allow-unlock"), []).unwrap();
    while !runtime.join("unlocked").exists() {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(10));
    }
    let unlocked: serde_json::Value =
        serde_json::from_slice(&control("picklede-1", &["query"])).unwrap();
    assert_eq!(unlocked["windows"].as_array().unwrap().len(), 1);
    assert_eq!(control("picklede-1", &["clipboard"]), b"[]\n");
    assert!(ctl(runtime, &["close"]).output().unwrap().status.success());
    assert!(child.wait().success());
    assert!(!runtime.join("picklede-1").exists());
    kill_process(Pid::from_child(&parent.0), Signal::TERM).unwrap();
    assert!(parent.wait().success());
}

#[cfg(target_os = "linux")]
#[test]
fn headless_workload_switch_and_query_with_full_subscriber() {
    use std::io::{BufRead, BufReader, Write};

    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(Some(dir.path()));
    let mut client = xdg_client::XdgClient::new(server.connect(&dir.path().join("picklede-0")));
    client.discover_globals();
    client.roundtrip(|| {});
    for n in 1..=12 {
        let surface = client.create_surface();
        let (xdg, role) = client.create_toplevel(&surface);
        role.set_title(format!("Window {n}"));
        surface.commit();
        client.roundtrip(|| {});
        xdg.ack_configure(*client.configure_serials().last().unwrap());
        surface.attach(Some(&client.create_buffer()), 0, 0);
        surface.commit();
        client.roundtrip(|| {});
    }
    let request = |command: &str| {
        let mut socket = display_socket::probe(&dir.path().join("picklede-0.ctl")).unwrap();
        socket.set_read_timeout(Some(TIMEOUT)).unwrap();
        socket.set_write_timeout(Some(TIMEOUT)).unwrap();
        writeln!(socket, "{command}").unwrap();
        BufReader::new(socket).lines()
    };
    let mut watch = request("watch");
    let mut next = || watch.next().unwrap().unwrap();
    let initial: serde_json::Value = serde_json::from_str(&next()).unwrap();
    assert_eq!(initial["windows"].as_array().unwrap().len(), 12);
    let cpu_ns = || {
        fs::read_to_string(format!("/proc/{}/schedstat", server.0.id()))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    let before = cpu_ns();
    for n in 0..64 {
        assert_eq!(request("switch next").next().unwrap().unwrap(), "ok");
        let event = next();
        assert_eq!(request("query").next().unwrap().unwrap(), event);
        let snapshot: serde_json::Value = serde_json::from_str(&event).unwrap();
        assert_eq!(snapshot["workspaces"][0]["focus"], 11 + n % 2);
    }
    println!(
        "headless full watch: 64 switch/query pairs, server main thread CPU {:.2} ms",
        cpu_ns().saturating_sub(before) as f64 / 1e6
    );
}

#[cfg(target_os = "linux")]
#[test]
fn headless_workload_continuous_frame_requests() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(Some(dir.path()));
    let connection = server.connect(&dir.path().join("picklede-0"));
    let mut client = xdg_client::XdgClient::new(connection);
    client.discover_globals();
    client.roundtrip(|| {});
    let surface = client.create_surface();
    let (xdg, _toplevel) = client.create_toplevel(&surface);
    surface.commit();
    client.roundtrip(|| {});
    xdg.ack_configure(client.configure_serials()[0]);
    let buffer = client.create_buffer();
    surface.attach(Some(&buffer), 0, 0);
    surface.damage_buffer(0, 0, xdg_client::WINDOW_SIZE.0, xdg_client::WINDOW_SIZE.1);
    client.request_frame(&surface);
    surface.commit();
    client.roundtrip(|| {});
    let cpu_ns = || {
        fs::read_to_string(format!("/proc/{}/schedstat", server.0.id()))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    let before = cpu_ns();
    let start = Instant::now();
    let mut commits = 0;
    // A client that requests another frame immediately should still yield to the display.
    while start.elapsed() < Duration::from_millis(500) {
        client.request_frame(&surface);
        surface.commit();
        client.roundtrip(|| {});
        commits += 1;
    }
    let elapsed = start.elapsed();
    let cost = cpu_ns().saturating_sub(before);
    assert_eq!(client.frames(), commits + 1);
    assert!(
        commits > 0 && commits as f64 <= elapsed.as_secs_f64() * 60.0 + 1.0,
        "{commits} callbacks in {elapsed:?}"
    );
    println!(
        "headless frame requests: {commits} callbacks in {:.1} ms, {:.1} Hz, server CPU {:.2} ms",
        elapsed.as_secs_f64() * 1000.,
        commits as f64 / elapsed.as_secs_f64(),
        cost as f64 / 1e6
    );
    // Multiple requests on one commit must all complete.
    for _ in 0..3 {
        client.request_frame(&surface);
    }
    surface.commit();
    client.roundtrip(|| {});
    assert_eq!(client.frames(), commits + 4);
}

#[cfg(target_os = "linux")]
#[test]
fn headless_workload_idle_server() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(Some(dir.path()));
    let _client = server.connect(&dir.path().join("picklede-0"));
    let root = format!("/proc/{}", server.0.id());
    let sample = || {
        let stat = fs::read_to_string(format!("{root}/stat")).unwrap();
        let cpu: u64 = stat
            .rsplit_once(") ")
            .unwrap()
            .1
            .split_whitespace()
            .skip(11)
            .take(2)
            .map(|s| s.parse::<u64>().unwrap())
            .sum();
        let status = fs::read_to_string(format!("{root}/status")).unwrap();
        let rss = status
            .lines()
            .find_map(|line| line.strip_prefix("VmRSS:"))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap();
        let fds = fs::read_dir(format!("{root}/fd")).unwrap().count();
        (cpu, rss, fds)
    };
    thread::sleep(Duration::from_millis(180));
    let a = sample();
    let start = Instant::now();
    thread::sleep(Duration::from_secs(2));
    let b = sample();
    let elapsed = start.elapsed().as_secs_f64();
    let clock = Command::new("getconf").arg("CLK_TCK").output().unwrap();
    let hz: f64 = std::str::from_utf8(&clock.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    println!(
        "headless idle: {elapsed:.3} s, {} ticks at {hz} Hz, {:.2}% of one CPU, RSS {} to {} KiB, {} to {} file descriptors",
        b.0 - a.0,
        100. * (b.0 - a.0) as f64 / hz / elapsed,
        a.1,
        b.1,
        a.2,
        b.2
    );
    assert_eq!(a.2, b.2);
    kill_process(Pid::from_child(&server.0), Signal::TERM).unwrap();
    assert!(server.wait().success());
}

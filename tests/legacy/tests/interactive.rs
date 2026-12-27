//! Real desktop tools with input confined to a fresh, software-only Sway child.
#![cfg(target_os = "linux")]

use smithay::{input::keyboard::xkb, reexports::rustix::net::sockopt::socket_peercred};
use std::{
    fs,
    io::{Read, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    path::Path,
    process::{Child, Stdio},
    thread,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_pointer::{Axis, AxisSource, ButtonState},
        wl_registry,
        wl_seat::WlSeat,
    },
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

#[path = "support/attached_child.rs"]
mod attached_child;
#[path = "support/display_socket.rs"]
mod display_socket;
#[path = "../src/seat_timeout.rs"]
mod seat_timeout;

const ROUNDTRIP_TIMEOUT: Duration = Duration::from_secs(8);

struct PrivateSeat;
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for PrivateSeat {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(PrivateSeat: ignore WlSeat);
delegate_noop!(PrivateSeat: ignore ZwpVirtualKeyboardManagerV1);
delegate_noop!(PrivateSeat: ignore ZwpVirtualKeyboardV1);
delegate_noop!(PrivateSeat: ignore ZwlrVirtualPointerManagerV1);
delegate_noop!(PrivateSeat: ignore ZwlrVirtualPointerV1);

struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        use smithay::reexports::rustix::process::{Pid, Signal, kill_process_group};
        // Each guard owns a private group. Killing just timeout can orphan its helpers.
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = kill_process_group(Pid::from_child(&self.0), Signal::KILL);
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn aborted_driver_does_not_leave_a_session_helper_waiting() {
    let (mut parent, child) = UnixStream::pair().unwrap();
    parent
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut command = attached_child::command("/usr/bin/timeout");
    command
        .env_clear()
        .process_group(0)
        .args(["6s", "/bin/sh", "-c", "printf R; read -r finish"])
        .stdin(Stdio::from(OwnedFd::from(child.try_clone().unwrap())))
        .stdout(Stdio::from(OwnedFd::from(child)));
    let driver = Guard(command.spawn().unwrap());
    drop(command);
    let mut reply = [0];
    parent.read_exact(&mut reply).unwrap();
    assert_eq!(reply, [b'R']);
    drop(driver);
    let result = parent.read(&mut reply);
    drop(parent);
    assert!(
        matches!(result, Ok(0)),
        "session helper retained the socket: {result:?}"
    );
}

fn run_case(test: &str, expected: &[u8]) {
    if !Path::new("/usr/bin/sway").is_file() {
        eprintln!("Skipping private seat: Sway unavailable");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let private = |program: &str| {
        let mut cmd = attached_child::command(program);
        let absent = format!("unix:path={}/absent", home.display());
        cmd.process_group(0)
            .env_clear()
            .env("HOME", home)
            .env("PATH", "/usr/bin:/bin")
            .env("TMPDIR", home)
            .env("XDG_RUNTIME_DIR", home)
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("DBUS_SYSTEM_BUS_ADDRESS", &absent)
            .env("DBUS_SESSION_BUS_ADDRESS", &absent)
            .env("LIBGL_ALWAYS_SOFTWARE", "1")
            .env("GSETTINGS_BACKEND", "memory")
            .stdin(Stdio::null());
        cmd
    };
    let config = home.join("host.conf");
    fs::write(
        &config,
        "xwayland disable\ndefault_border none\noutput HEADLESS-1 mode 1280x720\n",
    )
    .unwrap();
    let log = home.join("host.log");
    let mut host = Guard(
        private("/usr/bin/sway")
            .arg("--config")
            .arg(config)
            .env("WLR_BACKENDS", "headless")
            .env("WLR_HEADLESS_OUTPUTS", "1")
            .env("WLR_RENDERER", "pixman")
            .env("WLR_LIBINPUT_NO_DEVICES", "1")
            .stderr(fs::File::create(&log).unwrap())
            .spawn()
            .unwrap(),
    );
    let start = Instant::now();
    let mut last_probe = start;
    let mut longest_gap = Duration::ZERO;
    let mut probes = 0;
    let (stream, name) = loop {
        if let Some(status) = host.0.try_wait().unwrap() {
            panic!(
                "Private Sway exited with {status} after {:?}: {}",
                start.elapsed(),
                fs::read_to_string(&log).unwrap()
            );
        }
        let now = Instant::now();
        longest_gap = longest_gap.max(now.duration_since(last_probe));
        last_probe = now;
        probes += 1;
        // Always check the socket on waking, even if the idle task missed its last poll.
        if let Some(found) = (0..8).find_map(|i| {
            let name = format!("wayland-{i}");
            display_socket::probe(&home.join(&name))
                .ok()
                .map(|s| (s, name))
        }) {
            break found;
        }
        let remaining = Duration::from_secs(8).saturating_sub(start.elapsed());
        if remaining.is_zero() {
            let stats =
                fs::read_to_string(format!("/proc/{}/schedstat", host.0.id())).unwrap_or_default();
            panic!(
                "Private Sway socket unavailable after {:?} ({probes} probes, longest gap {longest_gap:?}, child schedstat {stats:?}): {}",
                start.elapsed(),
                fs::read_to_string(&log).unwrap()
            );
        }
        thread::sleep(remaining.min(Duration::from_millis(20)));
    };
    // Never connect to the ambient display or accept a socket owned by another process.
    assert_eq!(
        socket_peercred(&stream).unwrap().pid,
        smithay::reexports::rustix::process::Pid::from_child(&host.0)
    );
    let conn = Connection::from_socket(stream).unwrap();
    let (globals, mut queue) =
        seat_timeout::request(&conn, "private registry", ROUNDTRIP_TIMEOUT, || {
            registry_queue_init::<PrivateSeat>(&conn)
        })
        .unwrap();
    let q = queue.handle();
    let seat: WlSeat = globals.bind(&q, 1..=1, ()).unwrap();
    let keyboards: ZwpVirtualKeyboardManagerV1 = globals.bind(&q, 1..=1, ()).unwrap();
    let pointers: ZwlrVirtualPointerManagerV1 = globals.bind(&q, 1..=1, ()).unwrap();
    let keyboard = keyboards.create_virtual_keyboard(&seat, &q, ());
    let pointer = pointers.create_virtual_pointer(Some(&seat), &q, ());
    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let map = xkb::Keymap::new_from_names(
        &ctx,
        "evdev",
        "pc105",
        "us",
        "",
        None,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
    .unwrap();
    let text = map.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
    let mut keymap = tempfile::tempfile_in(home).unwrap();
    keymap.write_all(text.as_bytes()).unwrap();
    keymap.write_all(&[0]).unwrap();
    keyboard.keymap(1, keymap.as_fd(), text.len() as u32 + 1);
    seat_timeout::request(&conn, "virtual keymap", ROUNDTRIP_TIMEOUT, || {
        queue.roundtrip(&mut PrivateSeat)
    })
    .unwrap();

    // The test sends a single action only after observing the corresponding surface.
    let (mut control, child) = UnixStream::pair().unwrap();
    control.set_nonblocking(true).unwrap();
    let report = home.join("report");
    let mut driver = Guard(
        private("timeout")
            .args([
                "--kill-after=3s",
                "60s",
                "dbus-run-session",
                "--config-file=tests/session-bus.conf",
                "--",
                "/usr/bin/python3",
                "-B",
                "tests/session.py",
                "-v",
                test,
            ])
            .env("DESTDIR", home)
            .env("PICKLEDE_TEST_HOST", name)
            .env(
                "PICKLEDE_TEST_PACKAGE",
                std::env::var_os("PICKLEDE_TEST_PACKAGE").unwrap_or_default(),
            )
            .env("PICKLEDE_BIN", env!("CARGO_BIN_EXE_picklede"))
            .stdin(Stdio::from(OwnedFd::from(child)))
            .stdout(Stdio::null())
            .stderr(fs::File::create(&report).unwrap())
            .spawn()
            .unwrap(),
    );
    let mut actions = Vec::new();
    let mut input_times = Vec::new();
    loop {
        if let Some(status) = driver.0.try_wait().unwrap() {
            let trace = fs::read_to_string(&report).unwrap();
            assert!(
                status.success(),
                "actions: {actions:?}\ninput (key, start, roundtrip): {input_times:?}\n{trace}\n{}",
                fs::read_to_string(&log).unwrap()
            );
            if trace.contains("OK (skipped=1)") {
                eprintln!("{trace}");
            } else {
                assert!(
                    actions.starts_with(expected),
                    "missing input actions: {actions:?}"
                );
            }
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(75));
        let mut byte = [0];
        match control.read(&mut byte) {
            Ok(1) => {
                actions.push(byte[0]);
                let sent = start.elapsed();
                let time = sent.as_millis() as u32;
                match byte[0] {
                    b'T' => {
                        for (i, (code, down)) in [
                            (125, 1),
                            (29, 1),
                            (42, 1),
                            (57, 1),
                            (57, 0),
                            (42, 0),
                            (29, 0),
                            (125, 0),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            keyboard.key(time + i as u32, code, down);
                        }
                    }
                    b'C' => {
                        for (i, (code, down)) in
                            [(125, 1), (29, 1), (57, 1), (57, 0), (29, 0), (125, 0)]
                                .into_iter()
                                .enumerate()
                        {
                            keyboard.key(time + i as u32, code, down);
                        }
                    }
                    b'i' => {
                        // Open PickleDE Settings with Super+Alt+Space.
                        for (i, (code, down)) in
                            [(125, 1), (56, 1), (57, 1), (57, 0), (56, 0), (125, 0)]
                                .into_iter()
                                .enumerate()
                        {
                            keyboard.key(time + i as u32, code, down);
                        }
                    }
                    b'I' => {
                        // Toggle the private Fcitx5 input method with Ctrl+Space.
                        keyboard.key(time, 29, 1);
                        keyboard.key(time + 1, 57, 1);
                        keyboard.key(time + 2, 57, 0);
                        keyboard.key(time + 3, 29, 0);
                    }
                    b'K' | b'N' | b'O' => {
                        let code = match byte[0] {
                            b'K' => 45, // x
                            b'N' => 30, // a
                            _ => 57,    // Space
                        };
                        keyboard.key(time, code, 1);
                        keyboard.key(time + 1, code, 0);
                    }
                    b'k' => {
                        keyboard.key(time, 29, 1);
                        keyboard.key(time + 1, 28, 1);
                        keyboard.key(time + 2, 28, 0);
                        keyboard.key(time + 3, 29, 0);
                    }
                    b'e' => {
                        keyboard.key(time, 1, 1);
                        keyboard.key(time + 1, 1, 0);
                    }
                    b'j' => {
                        // Type "touch ready" into the shell in the disposable preview home.
                        let mut t = time;
                        for code in [20, 24, 22, 46, 35, 57, 19, 18, 30, 32, 21, 28] {
                            keyboard.key(t, code, 1);
                            keyboard.key(t + 1, code, 0);
                            t += 2;
                        }
                    }
                    b'f' => {
                        // Search for "picklede settings" in the private application launcher.
                        let mut t = time;
                        for code in [
                            25, 23, 46, 37, 38, 18, 32, 18, 57, 31, 18, 20, 20, 23, 49, 34, 31, 28,
                        ] {
                            keyboard.key(t, code, 1);
                            keyboard.key(t + 1, code, 0);
                            t += 2;
                        }
                    }
                    b'n' => {
                        // Type the suffix "needle" and confirm the search.
                        let mut t = time;
                        for code in [49, 18, 18, 32, 38, 18, 28] {
                            keyboard.key(t, code, 1);
                            keyboard.key(t + 1, code, 0);
                            t += 2;
                        }
                    }
                    b'p' | b'r' => {
                        // Print, with Shift for region selection.
                        if byte[0] == b'r' {
                            keyboard.key(time, 42, 1);
                        }
                        keyboard.key(time + 1, 99, 1);
                        keyboard.key(time + 2, 99, 0);
                        if byte[0] == b'r' {
                            keyboard.key(time + 3, 42, 0);
                        }
                    }
                    b'g' => {
                        pointer.motion_absolute(time, 300, 200, 1280, 720);
                        pointer.frame();
                        pointer.axis_source(AxisSource::Wheel);
                        pointer.axis_discrete(time + 1, Axis::VerticalScroll, 15.0, 1);
                        pointer.frame();
                        pointer.axis_source(AxisSource::Finger);
                        pointer.axis(time + 2, Axis::HorizontalScroll, -5.0);
                        pointer.frame();
                        pointer.axis_source(AxisSource::Finger);
                        pointer.axis_stop(time + 3, Axis::HorizontalScroll);
                        pointer.frame();
                    }
                    b'd' => {
                        // Drag across the midpoint of the 1280-pixel parent.
                        pointer.motion_absolute(time, 600, 100, 1280, 720);
                        pointer.frame();
                        pointer.button(time + 1, 0x110, ButtonState::Pressed);
                        pointer.frame();
                        pointer.motion_absolute(time + 2, 700, 180, 1280, 720);
                        pointer.frame();
                        pointer.button(time + 3, 0x110, ButtonState::Released);
                        pointer.frame();
                    }
                    // Select a menu row using Down followed by Return.
                    row @ b'0'..=b'9' => {
                        let mut t = time;
                        for _ in 0..row - b'0' {
                            keyboard.key(t, 108, 1);
                            keyboard.key(t + 1, 108, 0);
                            t += 2;
                        }
                        keyboard.key(t, 28, 1);
                        keyboard.key(t + 1, 28, 0);
                    }
                    b'a' | b'b' | b'A' | b'B' | b'[' | b']' | b'X' | b'H' | b'V' | b'U' | b'Z'
                    | b'Y' | b'D' | b'R' | b'(' | b'=' | b')' | b'%' => {
                        let (x, y) = match byte[0] {
                            // The previous left close target now belongs to the message.
                            b'D' => (925, 64),
                            b'R' => (1252, 58),
                            // Vertical menu targets on the 1920x1080 nested XWayland output.
                            b'(' => (640, 80),
                            b'=' | b'%' => (640, 360),
                            b')' => (640, 640),
                            // Desktop shortcuts on the 1920x1080 preview, scaled to 1280x720.
                            b'H' => (563, 686),
                            b'V' => (601, 686),
                            b'U' => (640, 686),
                            b'Z' => (679, 686),
                            b'Y' => (717, 686),
                            b'a' => (320, 360),
                            b'b' => (960, 360),
                            // Open Session on the preview's Waybar without a Super shortcut.
                            b'X' => (1266, 10),
                            // Hit the lower part of a 28-pixel tab on the scaled 1080p output.
                            b'A' => (320, 36),
                            b'B' => (960, 36),
                            // Tile centers in a 960x540 preview at (160, 90).
                            b'[' => (400, 360),
                            _ => (880, 360),
                        };
                        // A stationary click after a mode change must use the new origin.
                        if byte[0] != b'%' {
                            pointer.motion_absolute(time, x, y, 1280, 720);
                            pointer.frame();
                        }
                        pointer.button(time + 1, 0x110, ButtonState::Pressed);
                        pointer.frame();
                        pointer.button(time + 2, 0x110, ButtonState::Released);
                        pointer.frame();
                    }
                    b'{' | b'}' | b'^' | b'_' => {
                        // Move a focused Waybar widget with Alt and the arrow keys.
                        let arrow = match byte[0] {
                            b'{' => 105,
                            b'}' => 106,
                            b'^' => 103,
                            _ => 108,
                        };
                        keyboard.key(time, 56, 1);
                        keyboard.key(time + 1, arrow, 1);
                        keyboard.key(time + 2, arrow, 0);
                        keyboard.key(time + 3, 56, 0);
                    }
                    b'@' => {
                        // GTK reports the current chip positions on this private 1280x720 seat.
                        let mut coords = [0; 8];
                        control
                            .set_read_timeout(Some(Duration::from_secs(2)))
                            .unwrap();
                        control.set_nonblocking(false).unwrap();
                        control.read_exact(&mut coords).unwrap();
                        control.set_nonblocking(true).unwrap();
                        let [x, y, dest_x, dest_y] = [0, 2, 4, 6]
                            .map(|i| u32::from(u16::from_le_bytes([coords[i], coords[i + 1]])));
                        assert!(x < 1280 && y < 720 && dest_x < 1280 && dest_y < 720);
                        pointer.motion_absolute(time, x, y, 1280, 720);
                        pointer.frame();
                        pointer.button(time + 1, 0x110, ButtonState::Pressed);
                        pointer.frame();
                        for i in 1..=8 {
                            conn.flush().unwrap();
                            thread::sleep(Duration::from_millis(35));
                            pointer.motion_absolute(
                                time + 35 * i,
                                (x * (8 - i) + dest_x * i) / 8,
                                (y * (8 - i) + dest_y * i) / 8,
                                1280,
                                720,
                            );
                            pointer.frame();
                        }
                        conn.flush().unwrap();
                        thread::sleep(Duration::from_millis(70));
                        pointer.button(time + 350, 0x110, ButtonState::Released);
                        pointer.frame();
                    }
                    b'?' | b'!' => {
                        // Enter or leave the volume widget without pressing a button.
                        let y = if byte[0] == b'!' { 14 } else { 160 };
                        pointer.motion_absolute(time, 640, y, 1280, 720);
                        pointer.frame();
                    }
                    b'+' | b'-' | b'<' | b'>' => {
                        // Click and scroll the monitor double at the centre of the private bar.
                        pointer.motion_absolute(time, 640, 14, 1280, 720);
                        pointer.frame();
                        if matches!(byte[0], b'+' | b'-') {
                            let step = if byte[0] == b'+' { -1 } else { 1 };
                            pointer.axis_source(AxisSource::Wheel);
                            pointer.axis_discrete(
                                time + 1,
                                Axis::VerticalScroll,
                                15.0 * f64::from(step),
                                step,
                            );
                        } else {
                            let button = if byte[0] == b'>' { 0x111 } else { 0x110 };
                            pointer.button(time + 1, button, ButtonState::Pressed);
                            pointer.frame();
                            pointer.button(time + 2, button, ButtonState::Released);
                        }
                        pointer.frame();
                    }
                    b'~' => {
                        // Scroll over the workspace buttons, entirely inside the private seat.
                        pointer.motion_absolute(time, 14, 14, 1280, 720);
                        pointer.frame();
                        pointer.axis_source(AxisSource::Wheel);
                        pointer.axis_discrete(time + 1, Axis::VerticalScroll, 15.0, 1);
                        pointer.frame();
                    }
                    b'w' | b'q' => {
                        // Click the first module of the private Waybar fixture.
                        let button = if byte[0] == b'q' { 0x111 } else { 0x110 };
                        pointer.motion_absolute(time, 14, 14, 1280, 720);
                        pointer.frame();
                        pointer.button(time + 1, button, ButtonState::Pressed);
                        pointer.frame();
                        pointer.button(time + 2, button, ButtonState::Released);
                        pointer.frame();
                    }
                    b't' | b'h' | b'v' | b'l' | b'W' => {
                        // Super+0, Super+1, Super+C, Super+D and Super+Tab.
                        let code = match byte[0] {
                            b't' => 11,
                            b'h' => 2,
                            b'v' => 46,
                            b'W' => 15,
                            _ => 32,
                        };
                        keyboard.key(time, 125, 1);
                        keyboard.key(time + 1, code, 1);
                        keyboard.key(time + 2, code, 0);
                        keyboard.key(time + 3, 125, 0);
                    }
                    b's' | b'm' | b'L' | b'Q' => {
                        // Super+Shift+P, Super+Shift+Escape, Super+Shift+D and preview exit.
                        let code = match byte[0] {
                            b's' => 25,
                            b'm' => 1,
                            b'Q' => 16,
                            _ => 32,
                        };
                        keyboard.key(time, 125, 1);
                        keyboard.key(time + 1, 42, 1);
                        keyboard.key(time + 2, code, 1);
                        keyboard.key(time + 3, code, 0);
                        keyboard.key(time + 4, 42, 0);
                        keyboard.key(time + 5, 125, 0);
                    }
                    b'c' => {
                        // Leave the pointer stationary for later requests, including after output removal.
                        if actions.len() == 2 {
                            pointer.motion_absolute(time, 960, 320, 1280, 720);
                            pointer.frame();
                        }
                        pointer.button(time + 1, 0x110, ButtonState::Pressed);
                        pointer.frame();
                        pointer.button(time + 2, 0x110, ButtonState::Released);
                        pointer.frame();
                    }
                    _ => panic!("unexpected private input request"),
                }
                seat_timeout::request(&conn, "virtual input", ROUNDTRIP_TIMEOUT, || {
                    queue.roundtrip(&mut PrivateSeat)
                })
                .unwrap_or_else(|error| {
                    panic!(
                        "{error}, actions {actions:?}, previous input {input_times:?}\n{}\n{}",
                        fs::read_to_string(&report).unwrap_or_default(),
                        fs::read_to_string(&log).unwrap_or_default()
                    )
                });
                input_times.push((byte[0] as char, sent, start.elapsed() - sent));
            }
            Ok(0) => (),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => (),
            other => panic!("control read: {other:?}"),
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn fcitx5_cangjie_commits_text_and_switches_back_to_english() {
    run_case("Session.check_cangjie_input", b"KINOIK");
}

#[test]
fn notifications_close_without_opening_the_default_action() {
    if ["mako", "notify-send", "waybar"]
        .iter()
        .all(|name| Path::new("/usr/bin").join(name).is_file())
    {
        run_case("Session.check_notification_actions", b"DR@D");
    }
}

#[test]
fn desktop_preferences_open_and_save_on_a_private_seat() {
    run_case("Session.check_preferences_window", b"CkTelfewewewe@@@}{_^{");
}

#[test]
fn nested_cursor_matches_the_focused_client_on_the_private_host() {
    run_case("Session.check_pointer_cursor", b"a");
}

#[test]
fn nested_wheel_and_finger_scroll_reach_a_wayland_client() {
    run_case("Session.check_pointer_scroll", b"g");
}

#[test]
fn terminal_clicks_route_keys_on_a_scaled_1080p_desktop() {
    run_case("Session.check_terminal_focus", b"a0b0");
}

#[test]
fn terminal_and_editor_tabs_above_wallpaper_on_a_private_seat() {
    run_case("Session.check_preview_tabs", b"0AB0w0");
}

#[test]
fn preview_script_focuses_terminal_and_cleans_up_on_a_private_seat() {
    let expected: &[u8] = if Path::new("/usr/bin/grim").is_file() {
        b"j[]jikeQ"
    } else {
        b"jabjikeQ"
    };
    run_case("Session.check_private_preview", expected);
}

#[test]
fn preview_script_routes_all_desktop_shortcuts_on_a_private_seat() {
    run_case("Session.check_private_desktop_preview", b"HeZeYeUVjYjQ");
}

#[test]
fn workspace_input_reaches_visible_x11_and_wayland_clients() {
    run_case("Session.check_workspace_input", b"=%Nd%Nd%Nd%Nd%Nd%Nd");
}

#[test]
fn fullscreen_xwayland_clicks_follow_resize_events_and_restored_offsets() {
    run_case(
        "Session.check_fullscreen_clicks",
        b"(ab)=%(ab)=%(ab)=%(ab)=%(ab)=",
    );
}

#[test]
fn preview_script_can_still_request_fullscreen() {
    run_case("Session.check_private_fullscreen_preview", b"jabjikeX1jX0");
}

#[test]
fn portal_chooser_on_a_private_seat() {
    let expected: &[u8] = if Path::new("/usr/bin/fuzzel").is_file() {
        b"ecsmem1c"
    } else {
        b"ecsc"
    };
    run_case("Session.test_private_portal_stream", expected);
}

#[test]
fn fuzzel_tracks_a_detached_wayland_application() {
    run_case("Session.check_detached_launcher", b"leLee21200");
}

#[test]
fn fuzzel_searches_text_beyond_the_clipboard_preview() {
    run_case("Session.test_wayland_clipboard_tools", b"ve2e2n0");
}

#[test]
fn fuzzel_restores_an_x11_copy_from_the_clipboard_shortcut() {
    run_case("Session.check_x11_clipboard_menu", b"v1");
}

#[test]
fn print_shortcuts_capture_only_the_selected_pixels() {
    run_case("Session.check_screenshot_shortcuts", b"rerdp");
}

#[test]
fn waybar_switches_workspaces_with_the_private_keyboard_and_pointer() {
    run_case("Session.test_layer_clients", b"w2th");
}

#[test]
fn waybar_workspace_buttons_and_optional_monitors_follow_the_private_session() {
    run_case("Session.check_waybar_widgets", b"w~w<>+-");
}

#[test]
fn window_switcher_recalls_a_hidden_terminal_by_title() {
    run_case("Session.check_window_switcher", b"Weqn0");
}

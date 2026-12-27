//! Input is confined to a child test binary. Production builds have no seat injection API.
#![cfg(target_os = "linux")]
use runtime::attached_child;
use std::{
    io::Read,
    os::{
        fd::OwnedFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    process::{Child, Stdio},
    time::Duration,
};
#[path = "support/runtime.rs"]
mod runtime;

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

fn run_case(case: &str) {
    if std::env::var_os("PICKLEDE_PRIVATE_SEAT_DRIVER").is_none() {
        // A direct cargo invocation does not know the unit test executable.
        // Locate it via Cargo's machine-readable build output.
        let mut cmd = attached_child::command(env!("CARGO"));
        let build = cmd
            .args([
                "test",
                "--bin",
                "picklede",
                "--offline",
                "--locked",
                "--no-run",
                "--message-format=json",
            ])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let executable = std::str::from_utf8(&build.stdout)
            .unwrap()
            .lines()
            .find_map(|line| {
                let message: serde_json::Value = serde_json::from_str(line).ok()?;
                message["executable"].as_str().map(String::from)
            })
            .unwrap();
        let status = attached_child::command(std::env::current_exe().unwrap())
            .args(["--exact", case, "--nocapture"])
            .env("PICKLEDE_PRIVATE_SEAT_DRIVER", executable)
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    runtime::run(
        "tests/interactive.py",
        Some(&format!("Desktop.test_{case}")),
    );
}

macro_rules! seat_tests {
    ($($case:ident),* $(,)?) => {$(
        #[test]
        fn $case() {
            run_case(stringify!($case));
        }
    )*};
}
seat_tests!(
    native_desktop,
    panel_calendar,
    cangjie_input,
    pointer_scroll,
    workspace_input,
    window_borders,
    x11_popup,
    fullscreen_clicks
);

#[test]
#[ignore = "Private X11 client driven by Desktop.test_x11_popup"]
fn popup_client() {
    use smithay::reexports::x11rb::{
        connection::Connection,
        properties::WmHints,
        protocol::{Event, xproto::*},
        rust_connection::{DefaultStream, RustConnection},
        wrapper::ConnectionExt as _,
    };
    use std::{
        env, fs,
        path::{Path, PathBuf},
    };

    let home = PathBuf::from(env::var_os("HOME").unwrap())
        .canonicalize()
        .unwrap();
    assert!(home.starts_with("/tmp") && home != Path::new("/tmp"));
    for key in ["XDG_RUNTIME_DIR", "PICKLEDE_PREVIEW_DIR", "DESTDIR"] {
        assert_eq!(home, fs::canonicalize(env::var_os(key).unwrap()).unwrap());
    }
    assert!(home.join("picklede-0.ctl").exists());
    let display = env::var("DISPLAY").unwrap();
    let number: u32 = display.strip_prefix(':').unwrap().parse().unwrap();
    assert!((1000..=21062).contains(&number));
    // Connect only to the filesystem socket created by the nested compositor.
    let socket = UnixStream::connect(format!("/tmp/.X11-unix/X{number}")).unwrap();
    let (stream, _) = DefaultStream::from_unix_stream(socket).unwrap();
    let x = RustConnection::connect_to_stream(stream, 0).unwrap();
    let screen = &x.setup().roots[0];
    let atom = |name: &str| {
        x.intern_atom(false, name.as_bytes())
            .unwrap()
            .reply()
            .unwrap()
            .atom
    };
    let create = |parent: Option<Window>, kind: &str, color| {
        let id = x.generate_id().unwrap();
        let attrs = CreateWindowAux::new()
            .override_redirect(u32::from(parent.is_some()))
            .background_pixel(color)
            .event_mask(
                EventMask::KEY_PRESS
                    | EventMask::KEY_RELEASE
                    | EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE,
            );
        x.create_window(
            screen.root_depth,
            id,
            screen.root,
            464,
            224,
            320,
            208,
            0,
            WindowClass::INPUT_OUTPUT,
            screen.root_visual,
            &attrs,
        )
        .unwrap();
        x.change_property32(
            PropMode::REPLACE,
            id,
            atom("_NET_WM_WINDOW_TYPE"),
            AtomEnum::ATOM,
            &[atom(&format!("_NET_WM_WINDOW_TYPE_{kind}"))],
        )
        .unwrap();
        if let Some(owner) = parent {
            x.change_property32(
                PropMode::REPLACE,
                id,
                AtomEnum::WM_TRANSIENT_FOR,
                AtomEnum::WINDOW,
                &[owner],
            )
            .unwrap();
        }
        if kind == "DIALOG" {
            WmHints {
                input: Some(true),
                ..Default::default()
            }
            .set(&x, id)
            .unwrap();
        }
        x.map_window(id).unwrap().check().unwrap();
        id
    };
    let expect = |target, button| {
        for pressed in [true, false] {
            loop {
                let event = match x.wait_for_event().unwrap() {
                    Event::ButtonPress(e) => (e.event, true, true, e.detail),
                    Event::ButtonRelease(e) => (e.event, true, false, e.detail),
                    Event::KeyPress(e) => (e.event, false, true, e.detail),
                    Event::KeyRelease(e) => (e.event, false, false, e.detail),
                    Event::Error(e) => panic!("X11 fixture error {e:?}"),
                    _ => continue,
                };
                assert_eq!(
                    event,
                    (target, button, pressed, if button { 1 } else { 38 })
                );
                break;
            }
        }
    };
    let owner = create(None, "NORMAL", 0x294561);
    expect(owner, true);
    fs::write(home.join("popup-state"), "owner").unwrap();
    expect(owner, false);
    for (kind, color) in [("POPUP_MENU", 0x1fb883), ("DIALOG", 0xc95387)] {
        let popup = create(Some(owner), kind, color);
        expect(popup, true);
        fs::write(home.join("popup-state"), kind).unwrap();
        expect(if kind == "DIALOG" { popup } else { owner }, false);
        x.destroy_window(popup).unwrap();
        x.flush().unwrap();
    }
    // The last surface disappears before XWayland necessarily sees SetInputFocus.
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        let focused = x.get_input_focus().unwrap().reply().unwrap().focus;
        if focused == owner {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Closing the dialog left input focus on {focused:#x}, expected {owner:#x}"
        );
        std::thread::sleep(Duration::from_millis(8));
    }
    fs::write(home.join("popup-state"), "restored").unwrap();
    expect(owner, false);
}

//! A private session bus, compositor socket and login1 double. No hardware access.
use gio::{DBusCallFlags, DBusConnection, DBusConnectionFlags, DBusNodeInfo, UnixFDList};
use glib::{MainContext, Variant, prelude::*, variant::Handle};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    process::{Child, Command, Stdio},
    rc::Rc,
    time::{Duration, Instant},
};

const SERVICE: &str = "org.gnome.Mutter.DisplayConfig";
const PATH: &str = "/org/gnome/Mutter/DisplayConfig";
const LOGIN: &str = "org.freedesktop.login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const LOGIN_PATH: &str = "/org/freedesktop/login1";

struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Seat {
    endpoint: UnixListener,
    watch: Option<UnixStream>,
    state: Value,
    prefs: Value,
    bus: DBusConnection,
}

impl Seat {
    fn wait(&mut self, mut test: impl FnMut(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !test(self) {
            assert!(
                Instant::now() < deadline,
                "Timeout on fake desktop: {:?} {:?}",
                self.state,
                self.prefs
            );
            if let Ok((mut stream, _)) = self.endpoint.accept() {
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut command = String::new();
                BufReader::new(&stream).read_line(&mut command).unwrap();
                let reply = match command.trim_end() {
                    "watch desktop" => {
                        self.watch = Some(stream.try_clone().unwrap());
                        self.state.to_string()
                    }
                    "query" => self.state.to_string(),
                    "lock-session" => {
                        self.state = json!({"locked":true,"lock_confirmed":false});
                        "ok".into()
                    }
                    "outputs 2 vertical" => {
                        self.state["outputs"] = json!([{"x":0,"y":0},{"x":0,"y":720}]);
                        "ok".into()
                    }
                    line if line.starts_with("settings ") => {
                        self.prefs = serde_json::from_str(&line[9..]).unwrap();
                        "ok".into()
                    }
                    other => panic!("Unexpected {other}"),
                };
                writeln!(stream, "{reply}").unwrap();
            }
            while MainContext::default().iteration(false) {}
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    fn call(&mut self, method: &str, args: Option<&Variant>) -> Result<Variant, glib::Error> {
        let result = Rc::new(RefCell::new(None));
        let reply = result.clone();
        self.bus.call(
            Some(SERVICE),
            PATH,
            SERVICE,
            method,
            args,
            None,
            DBusCallFlags::NONE,
            2500,
            gio::Cancellable::NONE,
            move |value| {
                reply.replace(Some(value));
            },
        );
        self.wait(|_| result.borrow().is_some());
        result.take().unwrap()
    }
    fn sleep(&self, active: bool) {
        self.bus
            .emit_signal(
                None,
                LOGIN_PATH,
                MANAGER,
                "PrepareForSleep",
                Some(&(active,).to_variant()),
            )
            .unwrap();
    }
}

#[test]
fn monitor_settings_and_sleep_use_private_connections() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let endpoint = UnixListener::bind(root.join("picklede-0.ctl")).unwrap();
    endpoint.set_nonblocking(true).unwrap();
    let mut server = Guard(
        Command::new("dbus-daemon")
            .env_clear()
            .env("HOME", root)
            .args([
                "--nofork",
                "--print-address=1",
                "--config-file=../../tests/session-bus.conf",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut address = String::new();
    BufReader::new(server.0.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    let address = address.trim();
    assert!(address.starts_with("unix:"));
    let bus = DBusConnection::for_address_sync(
        address,
        DBusConnectionFlags::AUTHENTICATION_CLIENT | DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
        None,
        gio::Cancellable::NONE,
    )
    .unwrap();
    let login = DBusNodeInfo::for_xml(
        r#"<node><interface name="org.freedesktop.login1.Manager">
       <method name="Inhibit"><arg type="s"/><arg type="s"/><arg type="s"/><arg type="s"/>
       <arg direction="out" type="h"/></method></interface></node>"#,
    )
    .unwrap();
    let readers = Rc::new(RefCell::new(Vec::new()));
    let send = readers.clone();
    bus.register_object(LOGIN_PATH, &login.lookup_interface(MANAGER).unwrap())
        .method_call(move |_, _, _, _, _, _, call| {
            let (read, fd) = UnixStream::pair().unwrap();
            read.set_nonblocking(true).unwrap();
            send.borrow_mut().push(read);
            call.return_value_with_unix_fd_list(
                Some(&(Handle(0),).to_variant()),
                Some(&UnixFDList::from_array([fd])),
            );
        })
        .build()
        .unwrap();
    let dbus = |method: &str, name: &str| {
        bus.call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            method,
            Some(&if method == "RequestName" {
                (name, 4_u32).to_variant()
            } else {
                (name,).to_variant()
            }),
            None,
            DBusCallFlags::NONE,
            1000,
            gio::Cancellable::NONE,
        )
        .unwrap()
    };
    assert_eq!(dbus("RequestName", LOGIN).get::<(u32,)>(), Some((1,)));
    let systemd = DBusNodeInfo::for_xml(
        r#"<node><interface name="org.freedesktop.systemd1.Manager">
           <method name="SetEnvironment"><arg type="as"/></method>
           <method name="UnsetEnvironment"><arg type="as"/></method>
           </interface></node>"#,
    )
    .unwrap();
    let changes = Rc::new(RefCell::new(Vec::new()));
    let record = changes.clone();
    bus.register_object(
        "/org/freedesktop/systemd1",
        &systemd
            .lookup_interface("org.freedesktop.systemd1.Manager")
            .unwrap(),
    )
    .method_call(move |_, _, _, _, method, args, call| {
        for value in args.child_get::<Vec<String>>(0) {
            record.borrow_mut().push(format!("{method} {value}"));
        }
        call.return_value(None);
    })
    .build()
    .unwrap();
    assert_eq!(
        dbus("RequestName", "org.freedesktop.systemd1").get::<(u32,)>(),
        Some((1,))
    );
    let mut seat = Seat {
        endpoint,
        watch: None,
        state: json!({"outputs":[{"x":0,"y":0}],"x11_display":":51"}),
        prefs: Value::Null,
        bus: bus.clone(),
    };
    let mut command = Command::new(env!("CARGO_BIN_EXE_picklede-settings"));
    command
        .env_clear()
        .env("HOME", root)
        .env("XDG_RUNTIME_DIR", root)
        .env("XDG_CONFIG_HOME", root)
        .env("WAYLAND_DISPLAY", "picklede-0")
        .env("DISPLAY", ":73")
        .env("SWAYSOCK", "/ignored/desktop")
        .env("PICKLEDE_SESSION", "1")
        .env("G_DEBUG", "fatal-warnings")
        .env("GSETTINGS_BACKEND", "keyfile")
        .env("DBUS_SYSTEM_BUS_ADDRESS", address)
        .env("DBUS_SESSION_BUS_ADDRESS", address);
    let mut child = Guard(command.spawn().unwrap());
    seat.wait(|s| {
        !readers.borrow().is_empty()
            && s.watch.is_some()
            && s.prefs["layout"].is_string()
            && dbus("NameHasOwner", SERVICE).get::<(bool,)>() == Some((true,))
    });
    let observed = |name: &str| changes.borrow().iter().any(|item| item == name);
    seat.wait(|_| {
        observed("SetEnvironment WAYLAND_DISPLAY=picklede-0")
            && observed("SetEnvironment DISPLAY=:51")
    });
    for event in [
        json!({"x11_display":":51"}),
        json!({"locked":true}),
        json!({"x11_display":"host:12"}),
        json!({"x11_display":null}),
    ] {
        writeln!(seat.watch.as_mut().unwrap(), "{event}").unwrap();
    }
    seat.wait(|_| observed("UnsetEnvironment DISPLAY"));
    writeln!(
        seat.watch.as_mut().unwrap(),
        "{}",
        json!({"x11_display":":52"})
    )
    .unwrap();
    seat.wait(|_| observed("SetEnvironment DISPLAY=:52"));
    assert_eq!(
        changes.borrow().len(),
        4,
        "unexpected activation changes: {changes:?}"
    );
    assert!(
        Command::new("gsettings")
            .env_clear()
            .env("HOME", root)
            .env("XDG_CONFIG_HOME", root)
            .env("GSETTINGS_BACKEND", "keyfile")
            .args([
                "set",
                "org.gnome.desktop.peripherals.mouse",
                "speed",
                "0.35"
            ])
            .status()
            .unwrap()
            .success()
    );
    seat.wait(|s| s.prefs["mouse"]["speed"] == 0.35);
    for (device, key, value) in [
        ("mouse", "left-handed", "true"),
        ("touchpad", "left-handed", "'right'"),
        ("touchpad", "natural-scroll", "true"),
        ("touchpad", "speed", "-0.45"),
        ("touchpad", "tap-to-click", "true"),
    ] {
        assert!(
            Command::new("gsettings")
                .env_clear()
                .env("HOME", root)
                .env("XDG_CONFIG_HOME", root)
                .env("GSETTINGS_BACKEND", "keyfile")
                .args([
                    "set",
                    &format!("org.gnome.desktop.peripherals.{device}"),
                    key,
                    value
                ])
                .status()
                .unwrap()
                .success()
        );
    }
    seat.wait(|s| {
        s.prefs["mouse"]["left_handed"] == true
            && s.prefs["touchpad"]["left_handed"] == false
            && s.prefs["touchpad"]["speed"] == -0.45
            && s.prefs["touchpad"]["natural_scroll"] == true
            && s.prefs["touchpad"]["tap_to_click"] == true
    });
    for (source, key, value) in [
        (
            "input-sources",
            "sources",
            "[('ibus', 'cangjie'), ('xkb', 'us+intl')]",
        ),
        ("peripherals.keyboard", "repeat", "true"),
        ("peripherals.keyboard", "delay", "420"),
        ("peripherals.keyboard", "repeat-interval", "20"),
        ("session", "idle-delay", "360"),
        ("screensaver", "lock-enabled", "true"),
        ("screensaver", "lock-delay", "60"),
    ] {
        assert!(
            Command::new("gsettings")
                .env_clear()
                .env("HOME", root)
                .env("XDG_CONFIG_HOME", root)
                .env("GSETTINGS_BACKEND", "keyfile")
                .args(["set", &format!("org.gnome.desktop.{source}"), key, value])
                .status()
                .unwrap()
                .success()
        );
    }
    seat.wait(|s| {
        s.prefs["layout"] == "us"
            && s.prefs["variant"] == "intl"
            && s.prefs["delay"] == 420
            && s.prefs["rate"] == 50
            && s.prefs["idle_lock"] == 420
            && s.prefs["idle_blank"] == 450
    });
    let before = seat.call("GetCurrentState", None).unwrap();
    let serial = before.child_get::<u32>(0);
    let heads = [1, 2]
        .into_iter()
        .map(|n| {
            (
                0,
                (n - 1) * 720,
                1.,
                0_u32,
                n == 1,
                vec![(
                    format!("HEADLESS-{n}"),
                    "1280x720@60",
                    BTreeMap::<String, Variant>::new(),
                )],
            )
        })
        .collect::<Vec<_>>();
    let args = (serial, 2_u32, heads, BTreeMap::<String, Variant>::new()).to_variant();
    seat.call("ApplyMonitorsConfig", Some(&args)).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("picklede/outputs.json")).unwrap(),
        "[2,\"vertical\"]"
    );
    assert!(seat.call("ApplyMonitorsConfig", Some(&args)).is_err());
    seat.sleep(true);
    seat.wait(|s| s.state["locked"] == true);
    assert!(readers.borrow_mut()[0].read(&mut [0]).is_err());
    seat.state["lock_confirmed"] = true.into();
    seat.wait(|_| matches!(readers.borrow_mut()[0].read(&mut [0]), Ok(0)));
    assert!(
        seat.call("GetCurrentState", None)
            .unwrap_err()
            .to_string()
            .contains("AccessDenied")
    );
    seat.sleep(false);
    seat.wait(|_| readers.borrow().len() == 2);
    // An idle watch must stop if another compositor replaces its endpoint.
    fs::remove_file(root.join("picklede-0.ctl")).unwrap();
    let _replacement = UnixListener::bind(root.join("picklede-0.ctl")).unwrap();
    seat.wait(|_| {
        child
            .0
            .try_wait()
            .unwrap()
            .is_some_and(|status| status.success())
    });
}

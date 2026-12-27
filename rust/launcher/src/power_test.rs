//! This test requires the disposable bus, compositor and home from tests/headless.py.
use super::{named, pump};
use crate::{
    ID,
    menu::Screen,
    picker,
    power::{self, Access, Operation, Power},
};
use gio::{
    DBusCallFlags, DBusConnection, DBusConnectionFlags, DBusMessageFlags, DBusNodeInfo,
    SocketService,
};
use gtk::prelude::*;
use serde_json::json;
use std::{cell::RefCell, collections::BTreeMap, env, fs, path::Path, rc::Rc};

const LOGIN: &str = "org.freedesktop.login1";
const POLKIT: &str = "org.freedesktop.PolicyKit1";
const DIRECT: &str = r#"{"backend":"direct"}"#;

#[derive(Default)]
struct Scenario {
    events: Vec<String>,
    suspend: &'static str,
    restart: &'static str,
    shutdown: &'static str,
    auth: &'static str,
    lock: &'static str,
    confirmed: bool,
}

type Shared = Rc<RefCell<Scenario>>;

fn own(bus: &DBusConnection, name: &str) {
    let result = bus
        .call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "RequestName",
            Some(&(name, 4u32).to_variant()),
            None,
            DBusCallFlags::NONE,
            1500,
            gio::Cancellable::NONE,
        )
        .unwrap();
    assert_eq!(result.get::<(u32,)>(), Some((1,)));
}

fn mock_services(address: &str, model: &Shared) -> DBusConnection {
    let bus = DBusConnection::for_address_sync(
        address,
        DBusConnectionFlags::AUTHENTICATION_CLIENT | DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
        None,
        gio::Cancellable::NONE,
    )
    .unwrap();
    let info = DBusNodeInfo::for_xml(
        r#"<node><interface name="org.freedesktop.login1.Manager">
        <method name="CanSuspend"><arg type="s" direction="out"/></method>
        <method name="CanReboot"><arg type="s" direction="out"/></method>
        <method name="CanPowerOff"><arg type="s" direction="out"/></method>
        <method name="Suspend"><arg type="b"/></method>
        <method name="Reboot"><arg type="b"/></method>
        <method name="PowerOff"><arg type="b"/></method>
    </interface></node>"#,
    )
    .unwrap();
    let data = model.clone();
    bus.register_object("/org/freedesktop/login1", &info.interfaces()[0])
        .method_call(move |_, _, _, _, method, args, reply| {
            let mut m = data.borrow_mut();
            let answer = match method {
                "CanSuspend" => m.suspend,
                "CanReboot" => m.restart,
                "CanPowerOff" => m.shutdown,
                _ => {
                    let interactive = args.get::<(bool,)>().unwrap().0;
                    let flag = reply
                        .message()
                        .flags()
                        .contains(DBusMessageFlags::ALLOW_INTERACTIVE_AUTHORIZATION);
                    m.events.push(format!("{method}({interactive},{flag})"));
                    reply.return_value(None);
                    return;
                }
            };
            m.events.push(method.into());
            reply.return_value(Some(&(answer,).to_variant()));
        })
        .build()
        .unwrap();
    let info = DBusNodeInfo::for_xml(
        r#"<node><interface name="org.freedesktop.PolicyKit1.Authority">
        <method name="CheckAuthorization">
            <arg type="(sa{sv})"/><arg type="s"/><arg type="a{ss}"/><arg type="u"/><arg type="s"/>
            <arg type="(bba{ss})" direction="out"/>
        </method>
    </interface></node>"#,
    )
    .unwrap();
    let data = model.clone();
    bus.register_object(
        "/org/freedesktop/PolicyKit1/Authority",
        &info.interfaces()[0],
    )
    .method_call(move |_, sender, _, _, _, args, reply| {
        let mut m = data.borrow_mut();
        let subject = args.child_value(0);
        let fields = subject
            .child_value(1)
            .get::<BTreeMap<String, glib::Variant>>()
            .unwrap();
        let valid = subject.child_value(0).str() == Some("system-bus-name")
            && fields.get("name").and_then(|v| v.str()) == sender
            && args.child_value(1).str() == Some("org.freedesktop.login1.suspend")
            && args.child_value(3).get::<u32>() == Some(1)
            && reply
                .message()
                .flags()
                .contains(DBusMessageFlags::ALLOW_INTERACTIVE_AUTHORIZATION);
        m.events
            .push(if valid { "auth" } else { "invalid auth" }.into());
        let allowed = valid && m.auth != "denied";
        if allowed && m.auth == "retain" {
            m.suspend = "yes";
        }
        let result = ((allowed, false, BTreeMap::<String, String>::new()),).to_variant();
        reply.return_value(Some(&result));
    })
    .build()
    .unwrap();
    own(&bus, LOGIN);
    own(&bus, POLKIT);
    bus
}

fn mock_compositor(path: &Path, model: &Shared) -> SocketService {
    let service = SocketService::new();
    service
        .add_address(
            &gio::UnixSocketAddress::new(path),
            gio::SocketType::Stream,
            gio::SocketProtocol::Default,
            None::<&glib::Object>,
        )
        .unwrap();
    let data = model.clone();
    service.connect_incoming(move |_, conn, _| {
        let conn = conn.clone();
        let model = data.clone();
        glib::spawn_future_local(async move {
            let input = gio::DataInputStream::new(&conn.input_stream());
            let Some(line) = input
                .read_line_future(glib::Priority::DEFAULT)
                .await
                .unwrap()
            else {
                return;
            };
            let reply = {
                let mut m = model.borrow_mut();
                match line.as_ref() {
                    b"query" if m.lock == "started" => {
                        m.events.push("locking".into());
                        m.lock = if m.confirmed {
                            "confirmed"
                        } else {
                            "cancelled"
                        };
                        r#"{"locked":true,"lock_confirmed":false}"#
                    }
                    b"query" if m.lock == "confirmed" => {
                        m.events.push("locked".into());
                        r#"{"locked":true,"lock_confirmed":true}"#
                    }
                    b"query" if m.lock == "headless" => r#"{"backend":"headless"}"#,
                    b"query" if m.lock == "waiting" => r#"{"locked":true,"lock_confirmed":false}"#,
                    b"query" => DIRECT,
                    b"lock-session" => {
                        m.events.push("lock-session".into());
                        m.lock = if m.lock == "timeout" {
                            "waiting"
                        } else {
                            "started"
                        };
                        "ok"
                    }
                    _ => "error unexpected command",
                }
            };
            let _ = conn
                .output_stream()
                .write_all_future(format!("{reply}\n").into_bytes(), glib::Priority::DEFAULT)
                .await;
        });
        true
    });
    service.start();
    service
}

fn confirmation_ui(model: &Shared) {
    gtk::init().unwrap();
    let app = gtk::Application::builder()
        .application_id(ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    picker::show(&app, json!({"backend":"direct"}), Screen::Power, true);
    pump();
    let win = app.active_window().unwrap();
    let search = named(win.upcast_ref(), "launcher-search")
        .unwrap()
        .downcast::<gtk::Entry>()
        .unwrap();
    let list = named(win.upcast_ref(), "launcher-list")
        .unwrap()
        .downcast::<gtk::ListView>()
        .unwrap();
    let selected = list.model().and_downcast::<gtk::SingleSelection>().unwrap();
    for _ in 0..10 {
        if selected.n_items() == 7 {
            break;
        }
        pump();
    }
    assert_eq!(selected.n_items(), 7);
    let keys = win.observe_controllers();
    let press = |key: gtk::gdk::Key| {
        assert!(
            (0..keys.n_items())
                .filter_map(|i| keys.item(i).and_downcast::<gtk::EventControllerKey>())
                .any(|controller| controller.emit_by_name::<bool>(
                    "key-pressed",
                    &[&key, &0u32, &gtk::gdk::ModifierType::empty()]
                ))
        );
    };
    model.borrow_mut().events.clear();
    for label in ["Suspend", "Restart", "Shut Down"] {
        search.set_text(label);
        assert_eq!(selected.n_items(), 1);
        search.emit_activate();
        assert_eq!(selected.n_items(), 2);
        assert_eq!(selected.selected(), 0);
        assert!(!search.is_editable());
        press(gtk::gdk::Key::Return);
        assert_eq!(selected.n_items(), 7);
        assert!(search.is_editable());
        assert!(model.borrow().events.is_empty());
    }
    model.borrow_mut().auth = "denied";
    search.set_text("Suspend");
    search.emit_activate();
    press(gtk::gdk::Key::Down);
    press(gtk::gdk::Key::Return);
    for _ in 0..10 {
        pump();
        if win.is_visible() {
            break;
        }
    }
    assert!(win.is_visible());
    assert_eq!(selected.selected(), 0);
    assert_eq!(model.borrow().events, ["CanSuspend", "auth"]);
    press(gtk::gdk::Key::Return);
    model.borrow_mut().events.clear();
    model.borrow_mut().auth = "retain";
    search.set_text("Restart");
    search.emit_activate();
    selected.set_selected(1);
    search.emit_activate();
    search.emit_activate();
    for _ in 0..10 {
        pump();
        if model.borrow().events.len() >= 2 {
            break;
        }
    }
    assert_eq!(model.borrow().events, ["CanReboot", "Reboot(true,true)"]);
    assert!(!win.is_visible());
}

#[test]
#[ignore = "Run rust/launcher/tests/headless.py with a disposable mock bus"]
fn isolated_power() {
    let home = env::var("HOME").unwrap();
    assert!(
        home.starts_with("/tmp/picklede-power.")
            && Path::new(&home).canonicalize().unwrap() == Path::new(&home)
    );
    assert_eq!(env::var("XDG_RUNTIME_DIR").unwrap(), home);
    assert!(env::var_os("DISPLAY").is_none() && env::var_os("PICKLEDE_PREVIEW_DIR").is_none());
    assert_eq!(env::var("WAYLAND_DISPLAY").unwrap(), "picklede-power");
    let address = format!("unix:path={home}/mock-bus");
    for key in ["DBUS_SESSION_BUS_ADDRESS", "DBUS_SYSTEM_BUS_ADDRESS"] {
        assert_eq!(env::var(key).unwrap(), address);
    }
    let model = Rc::new(RefCell::new(Scenario {
        suspend: "challenge",
        restart: "challenge",
        shutdown: "yes",
        auth: "retain",
        confirmed: true,
        ..Default::default()
    }));
    let endpoint = Path::new(&home).join("picklede-power.ctl");
    let _mock = mock_services(&address, &model);
    let _seat = mock_compositor(&endpoint, &model);
    let ctx = glib::MainContext::default();
    for other in ["headless", "nested", "lease"] {
        assert!(
            ctx.block_on(Power::discover(&json!({"backend":other})))
                .is_err()
        );
    }
    assert!(model.borrow().events.is_empty());
    let initial = json!({"backend":"direct"});
    let service = ctx.block_on(Power::discover(&initial)).unwrap();
    assert_eq!(
        service.available,
        [
            (Operation::Suspend, Access::Challenge),
            (Operation::Restart, Access::Challenge),
            (Operation::ShutDown, Access::Allowed)
        ]
    );
    confirmation_ui(&model);
    let run = |op| {
        model.borrow_mut().events.clear();
        ctx.block_on(service.execute(op))
    };
    run(Operation::ShutDown).unwrap();
    assert_eq!(
        model.borrow().events,
        ["CanPowerOff", "PowerOff(true,true)"]
    );
    model.borrow_mut().restart = "no";
    assert!(run(Operation::Restart).is_err());
    assert_eq!(model.borrow().events, ["CanReboot"]);
    model.borrow_mut().shutdown = "na";
    assert_eq!(
        ctx.block_on(Power::discover(&initial)).unwrap().available,
        [(Operation::Suspend, Access::Challenge)]
    );
    model.borrow_mut().auth = "denied";
    assert!(run(Operation::Suspend).is_err());
    assert_eq!(model.borrow().events, ["CanSuspend", "auth"]);
    model.borrow_mut().auth = "once";
    assert!(run(Operation::Suspend).is_err());
    assert_eq!(model.borrow().events, ["CanSuspend", "auth", "CanSuspend"]);
    model.borrow_mut().auth = "retain";
    run(Operation::Suspend).unwrap();
    assert_eq!(
        model.borrow().events,
        [
            "CanSuspend",
            "auth",
            "CanSuspend",
            "lock-session",
            "locking",
            "locked",
            "Suspend(false,false)"
        ]
    );
    assert!(run(Operation::Suspend).is_err());
    assert_eq!(model.borrow().events, ["locked"]);
    model.borrow_mut().lock = "";
    model.borrow_mut().confirmed = false;
    assert!(run(Operation::Suspend).is_err());
    assert_eq!(
        model.borrow().events,
        ["CanSuspend", "lock-session", "locking"]
    );
    model.borrow_mut().lock = "timeout";
    assert!(
        run(Operation::Suspend)
            .unwrap_err()
            .to_string()
            .contains("timed out")
    );
    assert_eq!(model.borrow().events, ["CanSuspend", "lock-session"]);
    model.borrow_mut().lock = "headless";
    assert!(run(Operation::Suspend).is_err());
    assert!(model.borrow().events.is_empty());
    fs::remove_file(endpoint).unwrap();
    assert!(run(Operation::Restart).is_err());
    assert!(model.borrow().events.is_empty());
    assert!(!power::login(&json!({"backend":"direct","locked":true})));
}

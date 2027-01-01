//! Integration checks require a dedicated software compositor and disposable XDG directories.
use super::*;
mod access_service;
mod address_service;
mod associations;
mod card_service;
mod color_service;
mod microphone_service;
mod online_service;
mod pairing_service;
mod portal_service;
mod printer_service;
mod providers;
mod screenshot_actions;
mod sharing_service;
mod system_clock;
mod tunnels_service;
mod users_service;
mod wireless_service;
use gtk::glib;
use serde_json::json;
use std::time::{Duration, Instant};

fn pump() {
    let context = glib::MainContext::default();
    let end = Instant::now() + Duration::from_millis(100);
    while Instant::now() < end {
        context.iteration(false);
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn child(parent: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    if parent.widget_name() == name {
        return Some(parent.clone());
    }
    let mut next = parent.first_child();
    while let Some(w) = next {
        if let Some(found) = child(&w, name) {
            return Some(found);
        }
        next = w.next_sibling();
    }
    None
}

fn find<T: IsA<gtk::Widget>>(win: &gtk::ApplicationWindow, name: &str) -> T {
    child(win.upcast_ref(), name)
        .unwrap_or_else(|| panic!("missing {name}"))
        .downcast::<T>()
        .unwrap()
}

fn pointer_controls(editor: &ui::Model, win: &gtk::ApplicationWindow) {
    assert!(shared::Field::read(editor, "org.picklede.TestMissingSchema", "speed").is_none());
    assert!(
        shared::Field::read(
            editor,
            "org.gnome.desktop.peripherals.mouse",
            "test-missing-key"
        )
        .is_none()
    );
    let mouse = gio::Settings::new("org.gnome.desktop.peripherals.mouse");
    let pad = gio::Settings::new("org.gnome.desktop.peripherals.touchpad");
    mouse.set_double("speed", 0.).unwrap();
    pad.set_double("speed", 0.).unwrap();
    mouse.set_boolean("natural-scroll", false).unwrap();
    pad.set_boolean("natural-scroll", true).unwrap();
    mouse.set_boolean("left-handed", false).unwrap();
    pad.set_boolean("tap-to-click", false).unwrap();
    pad.set_string("left-handed", "mouse").unwrap();
    let file = config::root().join("desktop.json");
    let original = std::fs::read(&file).unwrap();
    editor.go("Mouse & Touchpad");
    let speed = find::<gtk::SpinButton>(win, "mouse-speed");
    speed.set_value(0.4);
    find::<gtk::SpinButton>(win, "touchpad-speed").set_value(-0.25);
    find::<gtk::Switch>(win, "mouse-natural-scroll").set_active(true);
    find::<gtk::Switch>(win, "touchpad-natural-scroll").set_active(false);
    find::<gtk::Switch>(win, "mouse-left-handed").set_active(true);
    find::<gtk::Switch>(win, "touchpad-tap-to-click").set_active(true);
    find::<gtk::DropDown>(win, "touchpad-left-handed").set_selected(2);
    let weak = speed.downgrade();
    drop(speed);
    editor.go("Desktop");
    pump();
    assert!(weak.upgrade().is_none());
    assert!(child(win.upcast_ref(), "touchpad-tap-to-click").is_none());
    assert_eq!(mouse.double("speed"), 0.);
    assert!(!pad.boolean("tap-to-click"));
    assert_eq!(pad.string("left-handed"), "mouse");
    editor.go("Mouse & Touchpad");
    assert_eq!(find::<gtk::SpinButton>(win, "mouse-speed").value(), 0.4);
    assert!(find::<gtk::Switch>(win, "touchpad-tap-to-click").is_active());
    assert_eq!(
        find::<gtk::DropDown>(win, "touchpad-left-handed").selected(),
        2
    );

    // A change from another editor must not partially apply a different schema.
    pad.set_string("left-handed", "left").unwrap();
    editor.save();
    assert!(
        find::<gtk::Label>(win, "settings-message")
            .text()
            .contains("changed elsewhere")
    );
    assert_eq!(mouse.double("speed"), 0.);
    assert_eq!(pad.string("left-handed"), "left");
    assert_eq!(std::fs::read(&file).unwrap(), original);
    pad.set_string("left-handed", "mouse").unwrap();

    // Rejected desktop changes also leave pending shared settings untouched.
    let profile = config::root().join("config.toml");
    let valid = std::fs::read(&profile).unwrap();
    std::fs::write(&profile, "[bad config").unwrap();
    editor.save();
    std::fs::write(&profile, valid).unwrap();
    assert_eq!(mouse.double("speed"), 0.);
    assert!(!pad.boolean("tap-to-click"));
    assert_eq!(std::fs::read(&file).unwrap(), original);
    assert_eq!(editor.shared.borrow().len(), 7);
    assert_eq!(pad.double("speed"), 0.);
    assert!(!mouse.boolean("natural-scroll"));
    assert!(pad.boolean("natural-scroll"));
    gtk::prelude::WidgetExt::activate_action(win, "win.apply", None).unwrap();
    assert_eq!(mouse.double("speed"), 0.4);
    assert!(mouse.boolean("left-handed"));
    assert_eq!(pad.double("speed"), -0.25);
    assert!(mouse.boolean("natural-scroll"));
    assert!(!pad.boolean("natural-scroll"));
    assert!(pad.boolean("tap-to-click"));
    assert_eq!(pad.string("left-handed"), "right");
    assert!(editor.shared.borrow().is_empty());
    assert_eq!(config::read().unwrap(), *editor.saved.borrow());
    let speed = find::<gtk::SpinButton>(win, "mouse-speed");
    speed.set_value(-0.1);
    speed.set_value(0.4);
    assert!(editor.shared.borrow().is_empty());
}

#[test]
#[ignore = "Requires two isolated keyfile sessions and the real settings bridge"]
fn persist_pointer() {
    let home = PathBuf::from(env::var_os("PICKLEDE_PREVIEW_DIR").unwrap())
        .canonicalize()
        .unwrap();
    assert_eq!(home.parent(), Some(std::path::Path::new("/tmp")));
    assert!(
        home.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("picklede-devices.")
    );
    assert_eq!(env::var("GSETTINGS_BACKEND").unwrap(), "keyfile");
    assert_eq!(glib::user_config_dir(), home.join("home/config"));
    assert_eq!(glib::user_runtime_dir(), home);
    assert_eq!(env::var("WAYLAND_DISPLAY").unwrap(), "picklede-0");
    assert!(env::var_os("DISPLAY").is_none());
    assert!(
        env::var("DBUS_SESSION_BUS_ADDRESS")
            .unwrap()
            .starts_with(&format!("unix:path={}/bus,guid=", home.display()))
    );
    let step = env::var("PICKLEDE_SCROLL").unwrap();
    let (initial, edit) = match step.as_str() {
        "enable" => (false, true),
        "check-enable" => (true, false),
        "disable" => (true, true),
        "check-disable" => (false, false),
        _ => panic!("Unexpected scroll test"),
    };
    let wait_for = |wanted: bool| {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let status = config::query(&["input-status"]).unwrap();
            assert!(status["devices"].is_null());
            let keys = if wanted {
                json!({"layout":"us","variant":"intl","delay":420,"rate":50})
            } else {
                json!({"layout":"gb","variant":"","delay":300,"rate":0})
            };
            if status["mouse"]["natural_scroll"] == wanted && status["keyboard"] == keys {
                break;
            }
            assert!(
                Instant::now() < end,
                "{step} expected {wanted}, got {status}"
            );
            pump();
        }
    };
    gtk::init().unwrap();
    wait_for(initial);
    let state = config::query(&["query"]).unwrap();
    assert_eq!(state["xwayland"], false);
    assert_eq!(state["plugins"], json!(["settings"]));
    let app = gtk::Application::builder()
        .application_id(APP)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let editor = ui::show(
        &app,
        state,
        config::read().unwrap(),
        "Mouse & Touchpad",
        "picklede-0",
    );
    let window = editor.window.upgrade().unwrap();
    let toggle = find::<gtk::Switch>(&window, "mouse-natural-scroll");
    assert_eq!(toggle.is_active(), initial);
    if edit {
        toggle.set_active(!initial);
    }
    editor.go("Keyboard");
    let menu = find::<gtk::DropDown>(&window, "keyboard-layout");
    let items = menu.model().unwrap().downcast::<gtk::StringList>().unwrap();
    let layout = |on: bool| if on { "·  us+intl" } else { "·  gb" };
    assert!(
        items
            .string(menu.selected())
            .unwrap()
            .ends_with(layout(initial))
    );
    assert_eq!(find::<gtk::Switch>(&window, "repeat").is_active(), initial);
    if edit {
        let target = (0..items.n_items())
            .find(|&i| items.string(i).unwrap().ends_with(layout(!initial)))
            .unwrap();
        menu.set_selected(target);
        find::<gtk::Switch>(&window, "repeat").set_active(!initial);
        find::<gtk::SpinButton>(&window, "delay").set_value(if initial { 300. } else { 420. });
        find::<gtk::SpinButton>(&window, "repeat-interval").set_value(if initial {
            40.
        } else {
            20.
        });
        wait_for(initial);
        gtk::prelude::WidgetExt::activate_action(&window, "win.apply", None).unwrap();
        assert!(editor.shared.borrow().is_empty());
        wait_for(!initial);
    }
    let sources = gio::Settings::new("org.gnome.desktop.input-sources");
    assert_eq!(
        sources.value("sources").child_value(0),
        ("ibus", "cangjie").to_variant()
    );
    window.close();
}

fn keyboard_controls(editor: &ui::Model, win: &gtk::ApplicationWindow) {
    let sources = gio::Settings::new("org.gnome.desktop.input-sources");
    let keyboard = gio::Settings::new("org.gnome.desktop.peripherals.keyboard");
    let initial = [("xkb", "gb"), ("ibus", "cangjie"), ("xkb", "us")].to_vec();
    sources.set_value("sources", &initial.to_variant()).unwrap();
    sources.set_uint("current", 1).unwrap();
    sources.set_strv("xkb-options", ["caps:escape"]).unwrap();
    keyboard.set_boolean("repeat", false).unwrap();
    keyboard.set_uint("delay", 300).unwrap();
    keyboard.set_uint("repeat-interval", 40).unwrap();
    let shortcuts = editor.draft.borrow()["keyboard_shortcuts"].clone();
    editor.go("Input Method");
    find::<gtk::Button>(win, "edit-keyboard").emit_clicked();
    let menu = find::<gtk::DropDown>(win, "keyboard-layout");
    let items = menu.model().unwrap().downcast::<gtk::StringList>().unwrap();
    let index = |name: &str| {
        (0..items.n_items())
            .find(|&i| items.string(i).unwrap().ends_with(name))
            .unwrap()
    };
    assert_eq!(menu.selected(), index("·  us"));
    menu.set_selected(index("·  gb"));
    menu.set_selected(index("·  us"));
    assert!(editor.shared.borrow().is_empty());
    let variant = index("·  us+intl");
    menu.set_selected(variant);
    find::<gtk::Switch>(win, "repeat").set_active(true);
    find::<gtk::SpinButton>(win, "delay").set_value(420.);
    find::<gtk::SpinButton>(win, "repeat-interval").set_value(20.);
    let weak = menu.downgrade();
    drop(menu);
    editor.go("Desktop");
    pump();
    assert!(weak.upgrade().is_none());
    assert_eq!(sources.value("sources"), initial.to_variant());
    assert!(!keyboard.boolean("repeat"));
    editor.go("Keyboard");
    assert_eq!(
        find::<gtk::DropDown>(win, "keyboard-layout").selected(),
        variant
    );
    editor.go("Input Method");
    editor.save();
    assert!(editor.shared.borrow().is_empty());
    assert_eq!(
        sources.value("sources"),
        vec![("xkb", "gb"), ("ibus", "cangjie"), ("xkb", "us+intl")].to_variant()
    );
    assert_eq!(sources.uint("current"), 1);
    assert_eq!(sources.strv("xkb-options")[0], "caps:escape");
    assert!(keyboard.boolean("repeat"));
    assert_eq!(keyboard.uint("delay"), 420);
    assert_eq!(keyboard.uint("repeat-interval"), 20);
    assert_eq!(editor.draft.borrow()["keyboard_shortcuts"], shortcuts);
}

#[test]
#[ignore = "Requires a dedicated preview with virtual outputs"]
fn display_confirmation() {
    let dir = PathBuf::from(env::var_os("PICKLEDE_PREVIEW_DIR").unwrap())
        .canonicalize()
        .unwrap();
    assert_eq!(dir.parent(), Some(std::path::Path::new("/tmp")));
    assert_eq!(glib::user_config_dir(), dir.join("config"));
    assert_eq!(glib::user_runtime_dir(), dir);
    assert_eq!(env::var("GSETTINGS_BACKEND").unwrap(), "memory");
    assert_eq!(env::var("WAYLAND_DISPLAY").unwrap(), "picklede-0");
    assert!(env::var_os("DISPLAY").is_none());
    let state = config::query(&["query"]).unwrap();
    assert_eq!(state["backend"], "headless");
    assert_eq!(state["xwayland"], false);
    gtk::init().unwrap();
    let app = gtk::Application::builder()
        .application_id(APP)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let editor = ui::show(
        &app,
        state,
        config::read().unwrap(),
        "Displays",
        "picklede-0",
    );
    let win = editor.window.upgrade().unwrap();
    pump();
    assert!(child(win.upcast_ref(), "display-preview").is_none());
    let press = |button| find::<gtk::Button>(&win, button).emit_clicked();
    let vertical = || {
        config::query(&["query"]).unwrap()["outputs"][1]["y"]
            .as_i64()
            .unwrap()
            > 0
    };
    let path = config::root().join("outputs.json");
    config::ctl(&["outputs", "2", "horizontal"]).unwrap();
    press("display-refresh");
    pump();
    press("display-preview");
    assert!(vertical() && !path.exists());
    press("display-revert");
    assert!(!vertical() && !path.exists());
    press("display-preview");
    editor.go("Keyboard");
    pump();
    assert!(!vertical() && !path.exists());
    editor.go("Displays");
    pump();
    press("display-preview");
    std::fs::write(&path, "[2,\"horizontal\"]").unwrap();
    press("display-keep");
    assert!(!vertical());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "[2,\"horizontal\"]"
    );
    assert!(
        find::<gtk::Label>(&win, "settings-message")
            .text()
            .contains("another editor")
    );
    press("display-preview");
    press("display-keep");
    assert!(vertical());
    let saved = std::fs::read(&path).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&saved).unwrap(),
        json!([2, "vertical"])
    );
    press("display-preview");
    assert!(!vertical());
    config::ctl(&["outputs", "2", "vertical"]).unwrap();
    press("display-keep");
    assert!(vertical());
    assert_eq!(std::fs::read(&path).unwrap(), saved);
    press("display-preview");
    assert!(!vertical());
    win.close();
    pump();
    assert!(vertical());
    // A client that never confirms cannot strand an unreadable screen.
    config::ctl(&["outputs", "preview", "2", "horizontal", "917"]).unwrap();
    let start = Instant::now();
    assert!(!vertical());
    while start.elapsed() < Duration::from_secs(19) && !vertical() {
        pump();
    }
    assert!(start.elapsed() >= Duration::from_secs(14));
    assert!(vertical());
    assert_eq!(std::fs::read(&path).unwrap(), saved);
}

// Device doubles are registered only on the verified private bus below.
fn claim(bus: &gio::DBusConnection, name: &str) {
    let reply = bus
        .call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "RequestName",
            Some(&(name, 4u32).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            1500,
            gio::Cancellable::NONE,
        )
        .unwrap();
    assert_eq!(reply.get::<(u32,)>(), Some((1,)));
}

fn properties(
    bus: &gio::DBusConnection,
    path: &str,
    interface: &'static str,
    read: impl Fn() -> services::Properties + 'static,
    write: impl Fn(&str, &glib::Variant) -> bool + 'static,
) -> gio::RegistrationId {
    let xml = gio::DBusNodeInfo::for_xml(r#"<node><interface name="org.freedesktop.DBus.Properties">
      <method name="GetAll"><arg type="s" direction="in"/><arg type="a{sv}" direction="out"/></method>
      <method name="Set"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="in"/></method>
    </interface></node>"#).unwrap();
    bus.register_object(
        path,
        &xml.lookup_interface("org.freedesktop.DBus.Properties")
            .unwrap(),
    )
    .method_call(move |_, _, _, _, method, args, call| {
        assert_eq!(args.child_get::<String>(0), interface);
        if method == "GetAll" {
            call.return_value(Some(&(read(),).to_variant()));
        } else if write(
            &args.child_get::<String>(1),
            &args.child_get::<glib::Variant>(2),
        ) {
            call.return_value(None);
        } else {
            call.return_dbus_error(
                "org.freedesktop.DBus.Error.AccessDenied",
                "Private permission denied",
            );
        }
    })
    .build()
    .unwrap()
}

fn wait_until(predicate: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(4);
    while !predicate() {
        assert!(
            Instant::now() < end,
            "Private service did not reach the requested state"
        );
        pump();
    }
}

fn power_services(bus: &gio::DBusConnection, ui: &ui::Model, win: &gtk::ApplicationWindow) {
    use std::{cell::Cell, rc::Rc};
    ui.go("Power & Lock");
    wait_until(|| {
        find::<gtk::Label>(win, "power-battery")
            .text()
            .contains("unavailable")
    });
    assert!(child(win.upcast_ref(), "power-profile").is_none());
    claim(bus, "org.freedesktop.UPower");
    claim(bus, "net.hadess.PowerProfiles");
    let battery = properties(
        bus,
        "/org/freedesktop/UPower/devices/DisplayDevice",
        "org.freedesktop.UPower.Device",
        || {
            services::Properties::from([
                ("Percentage".into(), 66_f64.to_variant()),
                ("State".into(), 1u32.to_variant()),
                ("IsPresent".into(), true.to_variant()),
            ])
        },
        |_, _| false,
    );
    let mode = Rc::new(Cell::new("balanced"));
    let deny = Rc::new(Cell::new(false));
    let cur = mode.clone();
    let next = mode.clone();
    let forbid = deny.clone();
    let profiles = properties(
        bus,
        "/net/hadess/PowerProfiles",
        "net.hadess.PowerProfiles",
        move || {
            services::Properties::from([
                ("ActiveProfile".into(), cur.get().to_variant()),
                (
                    "Profiles".into(),
                    ["power-saver", "balanced"]
                        .map(|s| services::Properties::from([("Profile".into(), s.to_variant())]))
                        .to_vec()
                        .to_variant(),
                ),
            ])
        },
        move |key, value| {
            assert_eq!(key, "ActiveProfile");
            if forbid.get() {
                return false;
            }
            next.set(if value.str() == Some("balanced") {
                "balanced"
            } else {
                "power-saver"
            });
            true
        },
    );
    find::<gtk::Button>(win, "power-refresh").emit_clicked();
    let ready = || child(win.upcast_ref(), "power-use").is_some();
    wait_until(ready);
    assert!(
        find::<gtk::Label>(win, "power-battery")
            .text()
            .contains("66%")
    );
    assert!(!find::<gtk::Button>(win, "power-use").is_sensitive());
    let choose = |index| {
        find::<gtk::DropDown>(win, "power-profile").set_selected(index);
        find::<gtk::Button>(win, "power-use").emit_clicked();
    };
    choose(0);
    wait_until(|| {
        mode.get() == "power-saver"
            && find::<gtk::Label>(win, "settings-message")
                .text()
                .contains("updated")
    });
    wait_until(ready);
    deny.set(true);
    choose(1);
    wait_until(|| {
        find::<gtk::Label>(win, "settings-message")
            .text()
            .contains("permissions")
    });
    assert_eq!(mode.get(), "power-saver");
    wait_until(ready);
    deny.set(false);
    mode.set("balanced");
    choose(1);
    wait_until(|| {
        find::<gtk::Label>(win, "settings-message")
            .text()
            .contains("Profiles changed")
    });
    ui.go("Keyboard");
    pump();
    assert!(child(win.upcast_ref(), "power-use").is_none());
    bus.unregister_object(profiles).unwrap();
    bus.unregister_object(battery).unwrap();
}

fn region_controls(editor: &ui::Model, win: &gtk::ApplicationWindow) {
    let ready = || child(win.upcast_ref(), "language_locale").is_some();
    editor.go("Region & Language");
    wait_until(ready);
    for key in ["language_locale", "formats_locale"] {
        let menu = find::<gtk::DropDown>(win, key);
        assert_eq!(menu.selected(), 0);
        let names = menu.model().unwrap().downcast::<gtk::StringList>().unwrap();
        let index = (1..names.n_items())
            .find(|i| names.string(*i).as_deref() == Some("C.UTF-8"))
            .unwrap();
        menu.set_selected(index);
    }
    editor.go("Desktop");
    editor.go("Region & Language");
    wait_until(ready);
    assert!(find::<gtk::DropDown>(win, "formats_locale").selected() > 0);
    assert!(config::read().unwrap().get("language_locale").is_none());
    editor.save();
    wait_until(ready);
    assert_eq!(config::read().unwrap()["language_locale"], "C.UTF-8");
    assert_eq!(config::read().unwrap()["formats_locale"], "C.UTF-8");
    find::<gtk::Button>(win, "region-reset").emit_clicked();
    wait_until(ready);
    editor.save();
    assert!(config::read().unwrap().get("language_locale").is_none());
    assert!(config::read().unwrap().get("formats_locale").is_none());
}

fn proxy_controls(editor: &ui::Model, win: &gtk::ApplicationWindow) {
    let root = gio::Settings::new("org.gnome.system.proxy");
    let http = gio::Settings::new("org.gnome.system.proxy.http");
    http.set_boolean("use-authentication", false).unwrap();
    root.set_string("mode", "none").unwrap();
    http.set_string("host", "").unwrap();
    editor.go("Network");
    find::<gtk::Button>(win, "open-proxy").emit_clicked();
    let mode = || find::<gtk::DropDown>(win, "proxy-mode");
    let server = || find::<gtk::Entry>(win, "proxy-HTTP-host");
    let address = || find::<gtk::Entry>(win, "autoconfig-url");
    mode().set_selected(2);
    server().set_text("user@host");
    editor.save();
    assert_eq!(root.string("mode"), "none");
    assert_eq!(http.string("host"), "");
    server().set_text("private.example");
    find::<gtk::SpinButton>(win, "proxy-HTTP-port").set_value(3128.);
    find::<gtk::Entry>(win, "ignore-hosts").set_text("localhost, *.example.org, 192.0.2.0/24");
    editor.go("System");
    editor.go("Proxy");
    assert_eq!(server().text(), "private.example");
    assert_eq!(root.string("mode"), "none");
    editor.save();
    assert!(editor.shared.borrow().is_empty());
    assert_eq!(root.string("mode"), "manual");
    assert_eq!(http.int("port"), 3128);
    assert_eq!(http.string("host"), "private.example");
    assert_eq!(root.strv("ignore-hosts").len(), 3);
    mode().set_selected(1);
    address().set_text("https://user:secret@example.org/sample.pac");
    editor.save();
    assert_eq!(root.string("mode"), "manual");
    assert!(
        !find::<gtk::Label>(win, "settings-message")
            .text()
            .contains("secret")
    );
    find::<gtk::Button>(win, "proxy-discard").emit_clicked();
    assert_eq!(mode().selected(), 2);
    mode().set_selected(1);
    address().set_text("https://example.org/sample.pac");
    editor.save();
    assert_eq!(root.string("mode"), "auto");
    assert_eq!(
        root.string("autoconfig-url"),
        "https://example.org/sample.pac"
    );
    server().set_text("changed.example");
    http.set_boolean("use-authentication", true).unwrap();
    editor.save();
    assert_eq!(http.string("host"), "private.example");
    find::<gtk::Button>(win, "proxy-discard").emit_clicked();
    assert!(child(win.upcast_ref(), "proxy-HTTP-host").is_none());
    mode().set_selected(0);
    editor.save();
    assert_eq!(root.string("mode"), "none");
    assert!(editor.shared.borrow().is_empty());
}

fn idle_controls(editor: &ui::Model, win: &gtk::ApplicationWindow) {
    let session = gio::Settings::new("org.gnome.desktop.session");
    let screen = gio::Settings::new("org.gnome.desktop.screensaver");
    session.set_uint("idle-delay", 300).unwrap();
    screen.set_boolean("lock-enabled", false).unwrap();
    screen.set_uint("lock-delay", 0).unwrap();
    editor.go("Power & Lock");
    assert!(child(win.upcast_ref(), "power-refresh").is_none());
    find::<gtk::SpinButton>(win, "idle-delay").set_value(360.);
    find::<gtk::Switch>(win, "lock-enabled").set_active(true);
    find::<gtk::SpinButton>(win, "lock-delay").set_value(60.);
    editor.go("Desktop");
    assert_eq!(session.uint("idle-delay"), 300);
    assert!(!screen.boolean("lock-enabled"));
    editor.go("Power & Lock");
    assert_eq!(find::<gtk::SpinButton>(win, "lock-delay").value(), 60.);
    editor.save();
    assert_eq!(session.uint("idle-delay"), 360);
    assert!(screen.boolean("lock-enabled"));
    assert_eq!(screen.uint("lock-delay"), 60);
}

fn desktop_controls(editor: &ui::Model, win: &gtk::ApplicationWindow) {
    let original = editor.draft.borrow().clone();
    editor.go("Desktop");
    pump();
    for name in ["window-borders", "window-spacing"] {
        let card = find::<gtk::Box>(win, name);
        let minimum = card.measure(gtk::Orientation::Horizontal, -1).0;
        let compact = card.measure(gtk::Orientation::Vertical, 320).0;
        let wide = card.measure(gtk::Orientation::Vertical, 800).0;
        assert!(minimum <= 320, "{name} needs {minimum} px");
        assert!(compact > wide, "{name} must stack at 320 px");
    }
    let borders = find::<gtk::Box>(win, "window-borders")
        .compute_bounds(win)
        .unwrap();
    for name in ["preview-single", "preview-opening", "reset-windows"] {
        let button = child(win.upcast_ref(), name).unwrap();
        let bounds = button.compute_bounds(win).unwrap();
        assert!(bounds.width() > 0. && bounds.x() >= 0.);
        assert!(
            bounds.x() + bounds.width() <= win.width() as f32,
            "{name} clipped"
        );
        assert!(
            bounds.y() + bounds.height() < borders.y(),
            "{name} overlaps window controls"
        );
    }
    let menu = |key| find::<gtk::DropDown>(win, key);
    let number = |key| find::<gtk::SpinButton>(win, key);
    let style = menu("effects/border_style");
    let width = number("effects/border");
    assert_eq!(style.selected(), 0);
    assert!(!width.is_sensitive());
    assert_eq!(width.range(), (1., 6.));
    style.set_selected(1);
    assert!(width.is_sensitive());
    assert_eq!(editor.draft.borrow()["effects"]["border"], 1);
    width.set_value(4.);
    style.set_selected(0);
    assert!(!width.is_sensitive());
    assert_eq!(editor.draft.borrow()["effects"]["border"], 4);
    assert_eq!(editor.draft.borrow()["effects"]["border_style"], "none");
    style.set_selected(2);
    assert_eq!(editor.draft.borrow()["effects"]["border_style"], "all");
    style.set_selected(3);
    assert_eq!(width.value_as_int(), 4);
    number("effects/inner_gap").set_value(7.);
    number("effects/outer_gap").set_value(12.);
    find::<gtk::Switch>(win, "effects/smart_gaps").set_active(true);
    find::<gtk::ToggleButton>(win, "preview-single").set_active(true);
    let play = find::<gtk::Button>(win, "preview-opening");
    assert!(!play.is_sensitive());
    menu("effects/animation").set_selected(2);
    menu("effects/duration_ms").set_selected(0);
    assert!(play.is_sensitive());
    play.emit_clicked();
    assert!(!play.is_sensitive());
    let until = Instant::now() + Duration::from_secs(2);
    while !play.is_sensitive() && Instant::now() < until {
        pump();
    }
    assert!(play.is_sensitive());
    assert_eq!(
        editor.draft.borrow()["effects"],
        json!({
            "border_style":"thin_3d","border":4,"inner_gap":7,"outer_gap":12,"smart_gaps":true,
            "animation":"slide_up","duration_ms":80
        })
    );
    menu("title_bar").set_selected(2);
    find::<gtk::Button>(win, "reset-windows").emit_clicked();
    assert_eq!(*editor.draft.borrow(), original);
    assert_eq!(menu("effects/border_style").selected(), 0);
    assert!(!number("effects/border").is_sensitive());
    assert_eq!(number("effects/inner_gap").value_as_int(), 0);
    assert_eq!(number("effects/outer_gap").value_as_int(), 0);
    assert!(!find::<gtk::Button>(win, "preview-opening").is_sensitive());
    editor.set("/effects/border", json!(5));
    editor.refresh();
    assert_eq!(menu("effects/border_style").selected(), 1);
    assert_eq!(number("effects/border").value_as_int(), 5);
    assert_eq!(editor.draft.borrow()["effects"], json!({"border":5}));
    find::<gtk::Button>(win, "reset-windows").emit_clicked();
    assert_eq!(*editor.draft.borrow(), original);
    assert_eq!(config::read().unwrap(), original);
}

#[test]
#[ignore = "Run only inside a disposable PickleDE preview with the memory GSettings backend"]
fn isolated_settings_and_welcome() {
    let dir = PathBuf::from(env::var_os("PICKLEDE_PREVIEW_DIR").unwrap())
        .canonicalize()
        .unwrap();
    assert!(dir.starts_with("/tmp") && dir != std::path::Path::new("/tmp"));
    for name in [
        "HOME",
        "XDG_RUNTIME_DIR",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
    ] {
        assert!(
            PathBuf::from(env::var_os(name).unwrap())
                .canonicalize()
                .unwrap()
                .starts_with(&dir)
        );
    }
    assert!(env::var_os("DISPLAY").is_none());
    assert_eq!(env::var("GSETTINGS_BACKEND").unwrap(), "memory");
    let display = env::var("WAYLAND_DISPLAY").unwrap();
    assert_eq!(display, "picklede-0");
    assert!(dir.join("picklede-0.ctl").exists());
    assert!(
        env::var("DBUS_SESSION_BUS_ADDRESS")
            .unwrap()
            .starts_with(&format!("unix:path={}", dir.display()))
    );
    let state = config::query(&["query"]).unwrap();
    assert_eq!(state["windows"], json!([]));
    let opts = config::read().unwrap();
    assert_eq!(opts, json!({"theme":"Cinder"}));
    gtk::init().unwrap();
    let app = gtk::Application::builder()
        .application_id(APP)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let editor = ui::show(&app, state, opts.clone(), "Layout", &display);
    let win = editor.window.upgrade().unwrap();
    let monitor = find::<gtk::DropDown>(&win, "workspace-monitor");
    let workspace = find::<gtk::DropDown>(&win, "workspace-target");
    let app_id = find::<gtk::Entry>(&win, "workspace-id");
    let set = find::<gtk::Button>(&win, "workspace-set");
    app_id.set_text("org.example.Test");
    workspace.set_selected(10);
    set.emit_clicked();
    assert!(editor.draft.borrow().get("app_workspaces").is_none());
    monitor.set_selected(1);
    find::<gtk::CheckButton>(&win, "workspace-lock").set_active(true);
    set.emit_clicked();
    editor.save();
    assert_eq!(
        config::read().unwrap()["app_workspaces"]["org.example.Test"],
        json!({"monitor":"HEADLESS-1","children":true,"lock":true})
    );
    find::<gtk::Button>(&win, "workspace-remove").emit_clicked();
    editor.save();
    assert_eq!(config::read().unwrap(), opts);
    let stack = find::<gtk::Stack>(&win, "section-stack");
    let search = find::<gtk::SearchEntry>(&win, "section-filter");
    let empty = find::<gtk::Label>(&win, "section-empty");
    wait_until(|| search.is_mapped());
    for (word, target) in [
        ("  TrAcKPad ", "Mouse & Touchpad"),
        ("no such item", "Mouse & Touchpad"),
        ("print cups", "Printers"),
        ("WiFi", "Wi-Fi"),
    ] {
        search.set_text(word);
        assert_eq!(empty.is_visible(), word == "no such item");
        search.emit_by_name::<()>("activate", &[]);
        assert_eq!(stack.visible_child_name().as_deref(), Some(target));
    }
    assert_eq!(search.text(), "");
    let mut opened = Vec::new();
    // The preview omits the direct session's Login Screen page.
    assert!(stack.child_by_name("Login Screen").is_none());
    let pages = ui::SECTIONS
        .iter()
        .filter(|(name, _)| *name != "Login Screen");
    for &(name, _) in pages.clone() {
        editor.go(name);
        for &(page, _) in pages.clone() {
            let child = stack
                .child_by_name(page)
                .unwrap()
                .downcast::<gtk::ScrolledWindow>()
                .unwrap();
            assert_eq!(
                child.child().is_some(),
                page == name,
                "Unexpected page mounted: {page}"
            );
            if page == name {
                let child = child.child().unwrap();
                let content = child
                    .downcast_ref::<gtk::Viewport>()
                    .and_then(|viewport| viewport.child())
                    .unwrap_or(child);
                opened.push((page, content.downgrade()));
            }
        }
        pump();
        assert!(win.is_visible());
        assert_eq!(
            *editor.draft.borrow(),
            opts,
            "Opening {name} must not edit the user's preferences"
        );
    }
    editor.go("Layout");
    pump();
    for (name, page) in opened {
        assert!(page.upgrade().is_none(), "Retained settings page: {name}");
    }
    pointer_controls(&editor, &win);
    keyboard_controls(&editor, &win);
    idle_controls(&editor, &win);
    proxy_controls(&editor, &win);
    region_controls(&editor, &win);
    editor.go("Privacy");
    let privacy = gio::Settings::new("org.gnome.desktop.privacy");
    let initial = privacy.boolean("disable-camera");
    find::<gtk::Switch>(&win, "disable-camera").set_active(!initial);
    assert!(!find::<gtk::Button>(&win, "open-permissions").is_sensitive());
    search.set_text("trackpad");
    search.emit_by_name::<()>("activate", &[]);
    assert_eq!(
        stack.visible_child_name().as_deref(),
        Some("Mouse & Touchpad")
    );
    assert_eq!(privacy.boolean("disable-camera"), initial);
    editor.go("Privacy");
    assert_eq!(
        find::<gtk::Switch>(&win, "disable-camera").is_active(),
        !initial
    );
    editor.save();
    assert_eq!(privacy.boolean("disable-camera"), !initial);
    find::<gtk::Switch>(&win, "disable-camera").set_active(initial);
    editor.save();
    assert_eq!(privacy.boolean("disable-camera"), initial);
    editor.go("Wallpaper");
    for key in [
        "starlight",
        "milkyway",
        "aurora",
        "moonlight",
        "chillhills",
        "oceanbreeze",
    ] {
        find::<gtk::CheckButton>(&win, key).set_active(true);
        assert_eq!(editor.draft.borrow()["wallpaper"], key);
    }
    editor.go("Themes");
    assert!(
        find::<gtk::Picture>(&win, "oceanbreeze")
            .paintable()
            .is_some()
    );
    editor.set("/wallpaper", Value::Null);
    desktop_controls(&editor, &win);
    editor.go("Shortcuts");
    find::<gtk::Button>(&win, "shortcut-Super+return").emit_clicked();
    pump();
    find::<gtk::ToggleButton>(&win, "shortcut-ctrl").set_active(true);
    editor.go("Panel");
    let holidays = find::<gtk::Switch>(&win, "hk_holidays");
    assert!(!holidays.is_active());
    holidays.set_active(true);
    assert_eq!(editor.draft.borrow()["hk_holidays"], true);
    assert!(config::read().unwrap().get("hk_holidays").is_none());
    find::<gtk::Button>(&win, "arrange-widgets").emit_clicked();
    pump();
    let lane = find::<gtk::Box>(&win, "modules-left");
    let controls = lane.observe_controllers();
    let target = (0..controls.n_items())
        .find_map(|i| controls.item(i).and_downcast::<gtk::DropTarget>())
        .unwrap();
    let clock = glib::BoxedValue("clock".to_value());
    assert!(target.emit_by_name::<bool>("drop", &[&clock, &5f64, &5f64]));
    pump();
    assert!(
        editor.draft.borrow()["panel"]["positions"]["modules-left"]
            .as_array()
            .unwrap()
            .contains(&json!("clock"))
    );
    editor.go("Sound");
    find::<gtk::Switch>(&win, "follow-output").set_active(true);
    let settings = gio::Settings::new("org.gnome.desktop.interface");
    let previous = settings.string("gtk-theme");
    editor.go("Themes");
    let follow = find::<gtk::Switch>(&win, "follow-gtk");
    assert!(follow.is_sensitive());
    follow.set_active(true);
    let gtk_settings = gtk::Settings::default().unwrap();
    assert_eq!(theme::builtin().len(), 48);
    for (name, colors) in theme::builtin() {
        let tile = find::<gtk::CheckButton>(&win, &format!("theme-{name}"));
        tile.set_active(true);
        assert_eq!(editor.draft.borrow()["theme"], *name);
        assert_eq!(editor.colors(), *colors);
    }
    for (palette, slot) in [("Cinder", "PickleDE-A"), ("Paper", "PickleDE-B")] {
        find::<gtk::CheckButton>(&win, &format!("theme-{palette}")).set_active(true);
        editor.save();
        let saved = config::read().unwrap();
        assert_eq!(saved["gtk_palette"], true);
        assert_eq!(saved["follow_output"], true);
        assert_eq!(saved["hk_holidays"], true);
        assert_eq!(saved["theme"], palette);
        assert_eq!(settings.string("gtk-theme"), slot);
        gtk_settings.set_gtk_theme_name(Some(slot));
        pump();
    }
    // Recover an external reset, a missing stylesheet and a changed brightness on Apply.
    editor.save();
    assert_eq!(settings.string("gtk-theme"), "PickleDE-B");
    assert_eq!(settings.string("color-scheme"), "prefer-light");
    settings.set_string("gtk-theme", &previous).unwrap();
    settings.set_string("color-scheme", "prefer-dark").unwrap();
    editor.save();
    assert_eq!(settings.string("gtk-theme"), "PickleDE-A");
    assert_eq!(settings.string("color-scheme"), "prefer-light");
    std::fs::remove_file(glib::user_data_dir().join("themes/PickleDE-A/gtk-4.0/gtk.css")).unwrap();
    editor.save();
    assert_eq!(settings.string("gtk-theme"), "PickleDE-B");
    follow.set_active(false);
    editor.go("GTK & GNOME");
    let restored = find::<gtk::DropDown>(&win, "gtk-theme")
        .selected_item()
        .and_downcast::<gtk::StringObject>()
        .unwrap();
    assert_eq!(restored.string(), previous);
    assert_eq!(settings.string("gtk-theme"), "PickleDE-B");
    editor.save();
    assert_eq!(settings.string("gtk-theme"), previous);
    assert!(config::read().unwrap().get("gtk_palette").is_none());
    // Selecting Follow in GTK & GNOME must persist even without a palette change.
    find::<gtk::DropDown>(&win, "gtk-theme").set_selected(0);
    pump();
    editor.save();
    assert_eq!(config::read().unwrap()["gtk_palette"], true);
    assert_eq!(settings.string("gtk-theme"), "PickleDE-A");
    editor.go("Themes");
    let toggle = find::<gtk::Switch>(&win, "follow-gtk");
    assert!(toggle.is_active());
    toggle.set_active(false);
    editor.save();
    assert_eq!(settings.string("gtk-theme"), previous);
    gtk_settings.set_gtk_theme_name(Some(previous.as_str()));
    win.close();
    pump();
    welcome::show(&app, &config::read().unwrap(), true);
    pump();
    let guide = app
        .active_window()
        .unwrap()
        .downcast::<gtk::ApplicationWindow>()
        .unwrap();
    let next = find::<gtk::Button>(&guide, "welcome-next");
    next.emit_clicked();
    next.emit_clicked();
    pump();
    assert_eq!(next.label().unwrap(), "Configure shortcuts");
    find::<gtk::Button>(&guide, "welcome-finish").emit_clicked();
    pump();
    assert!(config::root().join("welcome-v1").is_file());
}

#[test]
#[ignore = "Requires a private PickleDE display, bus and directory for simulated devices"]
fn isolated_device_controls() {
    use gtk::glib::variant::ObjectPath;
    use std::{cell::Cell, collections::HashMap, fs, os::unix::fs::PermissionsExt, rc::Rc};

    let dir = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap())
        .canonicalize()
        .unwrap();
    assert!(
        dir.parent() == Some(std::path::Path::new("/tmp"))
            && dir
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("picklede-devices.")
    );
    for name in ["HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"] {
        assert!(
            PathBuf::from(env::var_os(name).unwrap())
                .canonicalize()
                .unwrap()
                .starts_with(&dir)
        );
    }
    assert!(!config::preview() && env::var_os("DISPLAY").is_none());
    assert_eq!(env::var("GSETTINGS_BACKEND").unwrap(), "memory");
    assert_eq!(env::var("GDK_BACKEND").unwrap(), "wayland");
    let display = env::var("WAYLAND_DISPLAY").unwrap();
    assert_eq!(display, "picklede-0");
    assert!(dir.join("picklede-0.ctl").exists());
    for var in ["DBUS_SYSTEM_BUS_ADDRESS", "DBUS_SESSION_BUS_ADDRESS"] {
        assert!(
            env::var(var)
                .unwrap()
                .starts_with(&format!("unix:path={}/bus,", dir.display()))
        );
    }
    assert_eq!(PathBuf::from(env::var_os("PATH").unwrap()), dir.join("bin"));
    let nm = dir.join("bin/nmcli");
    assert!(!nm.exists());
    fs::write(&nm,r#"#!/bin/sh
set -eu
case "$*" in
    *"device show")
        if [ -f "$HOME/delay-read" ]; then
            echo $$ >"$HOME/read-pid"
            exec /bin/sleep 12
        fi
        printf 'GENERAL.DEVICE:wlp2s0\nGENERAL.TYPE:wifi\nIP4.ADDRESS[1]:192.0.2.8/24\n' ;;
    *"general permissions")
        perm=yes
        if [ -f "$HOME/denied" ]; then perm=no; fi
        echo org.freedesktop.NetworkManager.network-control:$perm ;;
    *"connection show")
        current=:
        if [ -f "$HOME/active" ]; then current=/org/freedesktop/NetworkManager/ActiveConnection/9:wlp2s0; fi
        printf '12345678-abcd-1234-5678-abcdef012345:wifi:%s:Fixture\\:Wi-Fi\n' "$current" ;;
    *"connection up uuid 12345678-abcd-1234-5678-abcdef012345")
        echo up >>"$HOME/actions"
        if [ -f "$HOME/fail" ]; then echo 'Permission denied' >&2; exit 1; fi
        echo active >"$HOME/active" ;;
    *"connection down apath /org/freedesktop/NetworkManager/ActiveConnection/9")
        echo down >>"$HOME/actions"
        /bin/rm -f -- "$HOME/active" ;;
    *) exit 2 ;;
esac
"#).unwrap();
    fs::set_permissions(&nm, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(glib::find_program_in_path("nmcli").unwrap(), nm);

    let bus = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).unwrap();
    let name = bus
        .call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "RequestName",
            Some(&("org.bluez", 4u32).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            1000,
            gio::Cancellable::NONE,
        )
        .unwrap();
    assert_eq!(name.get::<(u32,)>(), Some((1,)));
    let info = gio::DBusNodeInfo::for_xml(r#"<node>
      <interface name="org.freedesktop.DBus.ObjectManager">
        <method name="GetManagedObjects"><arg type="a{oa{sa{sv}}}" direction="out"/></method>
      </interface>
      <interface name="org.bluez.Device1"><method name="Connect"/><method name="Disconnect"/></interface>
    </node>"#).unwrap();
    let connected = Rc::new(Cell::new(false));
    let denied = Rc::new(Cell::new(false));
    let active = connected.clone();
    let device = "/org/bluez/hci0/dev_02_00_00_00_00_01";
    let manager = bus
        .register_object(
            "/",
            &info
                .lookup_interface("org.freedesktop.DBus.ObjectManager")
                .unwrap(),
        )
        .method_call(move |_, _, _, _, _, _, call| {
            let adapter = ObjectPath::try_from("/org/bluez/hci0").unwrap();
            let items = HashMap::from([
                (
                    adapter.clone(),
                    HashMap::from([(
                        "org.bluez.Adapter1",
                        HashMap::from([("Powered", true.to_variant())]),
                    )]),
                ),
                (
                    ObjectPath::try_from(device).unwrap(),
                    HashMap::from([(
                        "org.bluez.Device1",
                        HashMap::from([
                            ("Adapter", adapter.to_variant()),
                            ("Alias", "Test headset".to_variant()),
                            ("Address", "02:00:00:00:00:01".to_variant()),
                            ("Paired", true.to_variant()),
                            ("Connected", active.get().to_variant()),
                        ]),
                    )]),
                ),
            ]);
            call.return_value(Some(&(items,).to_variant()));
        })
        .build()
        .unwrap();
    let device_id = bus
        .register_object(device, &info.lookup_interface("org.bluez.Device1").unwrap())
        .method_call(glib::clone!(
            #[strong]
            connected,
            #[strong]
            denied,
            move |_, _, _, _, method, _, call| {
                if denied.get() {
                    call.return_dbus_error(
                        "org.bluez.Error.NotAuthorized",
                        "Denied by private device",
                    );
                    return;
                }
                connected.set(method == "Connect");
                call.return_value(None);
            }
        ))
        .build()
        .unwrap();
    gtk::init().unwrap();
    let app = gtk::Application::builder()
        .application_id(APP)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let state = config::query(&["query"]).unwrap();
    assert_eq!(state["windows"], json!([]));
    let ui = ui::show(&app, state, json!({}), "Network", &display);
    let win = ui.window.upgrade().unwrap();
    let button = |id: &str| {
        for _ in 0..35 {
            pump();
            if let Some(w) = child(win.upcast_ref(), id) {
                return w.downcast::<gtk::Button>().unwrap();
            }
        }
        panic!("Missing control {id}");
    };
    let message = || {
        for _ in 0..35 {
            pump();
            let text = find::<gtk::Label>(&win, "settings-message").text();
            if text.contains("permission") {
                return;
            }
        }
        panic!("Expected a permission error");
    };
    let connect = button("network-connect");
    assert!(!dir.join("actions").exists());
    connect.emit_clicked();
    let disconnect = button("network-disconnect");
    assert_eq!(fs::read_to_string(dir.join("actions")).unwrap(), "up\n");
    disconnect.emit_clicked();
    let connect = button("network-connect");
    assert_eq!(
        fs::read_to_string(dir.join("actions")).unwrap(),
        "up\ndown\n"
    );
    fs::write(dir.join("fail"), "").unwrap();
    connect.emit_clicked();
    message();
    fs::write(dir.join("denied"), "").unwrap();
    button("network-refresh").emit_clicked();
    assert!(!button("network-connect").is_sensitive());
    fs::write(dir.join("delay-read"), "").unwrap();
    button("network-refresh").emit_clicked();
    let marker = dir.join("read-pid");
    wait_until(|| marker.metadata().is_ok_and(|m| m.len() > 1));
    let pid: u32 = fs::read_to_string(marker).unwrap().trim().parse().unwrap();
    let reader = PathBuf::from(format!("/proc/{pid}"));
    assert!(reader.exists());
    ui.go("Layout");
    wait_until(|| !reader.exists());
    fs::remove_file(dir.join("delay-read")).unwrap();
    assert!(
        focus(
            &config::query(&["query"]).unwrap(),
            APP,
            &display,
            "--bluetooth"
        )
        .unwrap()
    );
    let connect = button("bluetooth-connect");
    assert!(!connected.get());
    connect.emit_clicked();
    let disconnect = button("bluetooth-disconnect");
    assert!(connected.get());
    disconnect.emit_clicked();
    let connect = button("bluetooth-connect");
    assert!(!connected.get());
    denied.set(true);
    connect.emit_clicked();
    message();
    assert!(!connected.get());
    let state = config::query(&["query"]).unwrap();
    assert_eq!(state["windows"].as_array().unwrap().len(), 1);
    assert!(focus(&state, APP, &display, "--input-method").unwrap());
    pump();
    find::<gtk::Entry>(&win, "input-method-test");
    power_services(&bus, &ui, &win);
    system_clock::check(&bus, &ui, &win);
    wireless_service::check(&bus, &ui, &win);
    address_service::check(&ui, &win);
    tunnels_service::check(&ui, &win);
    assert_eq!(*ui.draft.borrow(), json!({}));
    win.close();
    pump();
    bus.unregister_object(device_id).unwrap();
    bus.unregister_object(manager).unwrap();
}

mod app_workspaces;

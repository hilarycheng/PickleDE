use super::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub(super) fn check(bus: &gio::DBusConnection, ui: &ui::Model, win: &gtk::ApplicationWindow) {
    ui.go("Date & Time");
    wait_until(|| {
        find::<gtk::Label>(win, "time-status")
            .text()
            .contains("unavailable")
    });
    assert!(child(win.upcast_ref(), "time-ntp").is_none());

    claim(bus, "org.freedesktop.hostname1");
    let host = properties(
        bus,
        "/org/freedesktop/hostname1",
        "org.freedesktop.hostname1",
        || {
            services::Properties::from([
                ("PrettyHostname".into(), "Test machine".to_variant()),
                ("KernelRelease".into(), "test-kernel".to_variant()),
                ("HardwareModel".into(), "Virtual".to_variant()),
            ])
        },
        |_, _| false,
    );
    ui.go("System");
    wait_until(|| {
        find::<gtk::Label>(win, "system-host")
            .text()
            .contains("test-kernel")
    });
    assert!(
        find::<gtk::Label>(win, "system-host")
            .text()
            .contains("Test machine")
    );
    assert!(!find::<gtk::Label>(win, "system-os").text().is_empty());

    const SERVICE: &str = "org.freedesktop.timedate1";
    const PATH: &str = "/org/freedesktop/timedate1";
    claim(bus, SERVICE);
    let data = Rc::new(RefCell::new(services::Properties::from([
        ("Timezone".into(), "UTC".to_variant()),
        ("CanNTP".into(), true.to_variant()),
        ("NTP".into(), true.to_variant()),
        ("TimeUSec".into(), 1767225600000000u64.to_variant()),
    ])));
    let state = data.clone();
    let props = properties(
        bus,
        PATH,
        SERVICE,
        move || state.borrow().clone(),
        |_, _| false,
    );
    let xml = gio::DBusNodeInfo::for_xml(r#"<node><interface name="org.freedesktop.timedate1">
      <method name="SetNTP"><arg type="b" direction="in"/><arg type="b" direction="in"/></method>
      <method name="SetTimezone"><arg type="s" direction="in"/><arg type="b" direction="in"/></method>
      <method name="SetTime"><arg type="x" direction="in"/><arg type="b" direction="in"/><arg type="b" direction="in"/></method>
    </interface></node>"#).unwrap();
    let deny = Rc::new(Cell::new(true));
    let blocked = deny.clone();
    let updates = data.clone();
    let clock = bus
        .register_object(PATH, &xml.lookup_interface(SERVICE).unwrap())
        .method_call(move |_, _, _, _, method, args, call| {
            assert!(args.child_get::<bool>(args.n_children() - 1));
            if blocked.get() {
                call.return_dbus_error(
                    "org.freedesktop.DBus.Error.AccessDenied",
                    "Cancelled in fixture",
                );
                return;
            }
            let mut props = updates.borrow_mut();
            match method {
                "SetNTP" => {
                    props.insert("NTP".into(), args.child_value(0));
                }
                "SetTimezone" => {
                    props.insert("Timezone".into(), args.child_value(0));
                }
                "SetTime" => {
                    assert!(!args.child_get::<bool>(1));
                    props.insert(
                        "TimeUSec".into(),
                        (args.child_get::<i64>(0) as u64).to_variant(),
                    );
                }
                _ => unreachable!(),
            }
            call.return_value(None);
        })
        .build()
        .unwrap();
    ui.go("Date & Time");
    let ready = || child(win.upcast_ref(), "time-ntp").is_some_and(|b| b.is_sensitive());
    let press = |id| find::<gtk::Button>(win, id).emit_clicked();
    let message = || find::<gtk::Label>(win, "settings-message").text();
    wait_until(ready);
    assert!(!find::<gtk::Entry>(win, "time-local").is_sensitive());
    press("time-ntp");
    wait_until(|| ready() && message().contains("permissions"));
    assert_eq!(data.borrow()["NTP"].get::<bool>(), Some(true));
    deny.set(false);
    press("time-ntp");
    wait_until(|| ready() && data.borrow()["NTP"].get::<bool>() == Some(false));
    let menu = find::<gtk::DropDown>(win, "time-zone");
    let list = menu.model().unwrap().downcast::<gtk::StringList>().unwrap();
    menu.set_selected(
        (0..list.n_items())
            .find(|&i| list.string(i).unwrap() == "Asia/Hong_Kong")
            .unwrap(),
    );
    press("time-set-zone");
    wait_until(|| ready() && data.borrow()["Timezone"].str() == Some("Asia/Hong_Kong"));
    let time = find::<gtk::Entry>(win, "time-local");
    assert_eq!(time.text(), "2026-01-01 08:00:00");
    time.set_text("bad");
    press("time-set-local");
    assert!(message().contains("valid"));
    assert_eq!(
        data.borrow()["TimeUSec"].get::<u64>(),
        Some(1767225600000000)
    );
    time.set_text("2026-01-01 09:00:00");
    press("time-set-local");
    wait_until(|| ready() && data.borrow()["TimeUSec"].get::<u64>() == Some(1767229200000000));
    assert_eq!(
        find::<gtk::Entry>(win, "time-local").text(),
        "2026-01-01 09:00:00"
    );
    data.borrow_mut()
        .insert("Timezone".into(), "UTC".to_variant());
    press("time-ntp");
    wait_until(|| ready() && message().contains("elsewhere"));
    assert_eq!(data.borrow()["NTP"].get::<bool>(), Some(false));
    ui.go("Keyboard");
    for object in [host, props, clock] {
        bus.unregister_object(object).unwrap();
    }
}

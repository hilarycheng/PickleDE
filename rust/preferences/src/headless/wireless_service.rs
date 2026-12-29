use super::*;
use glib::variant::ObjectPath;
use std::{cell::Cell, collections::BTreeMap, rc::Rc};

fn path(text: &str) -> ObjectPath {
    ObjectPath::try_from(text).unwrap()
}
const NAME: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
const RADIO: &str = "/org/freedesktop/NetworkManager/Devices/3";
const AP: &str = "/org/freedesktop/NetworkManager/AccessPoint/4";
const ACTIVE: &str = "/org/freedesktop/NetworkManager/ActiveConnection/5";

pub(super) fn check(bus: &gio::DBusConnection, ui: &ui::Model, win: &gtk::ApplicationWindow) {
    ui.go("Network");
    let press = |id: &str| find::<gtk::Button>(win, id).emit_clicked();
    let message = || find::<gtk::Label>(win, "settings-message").text();
    press("open-wifi");
    wait_until(|| {
        find::<gtk::Label>(win, "wifi-status")
            .text()
            .contains("unavailable")
    });
    claim(bus, NAME);
    let info = gio::DBusNodeInfo::for_xml(r#"<node>
        <interface name="org.freedesktop.NetworkManager">
          <method name="GetDevices"><arg type="ao" direction="out"/></method>
          <method name="AddAndActivateConnection2"><arg type="a{sa{sv}}" direction="in"/><arg type="o" direction="in"/><arg type="o" direction="in"/><arg type="a{sv}" direction="in"/><arg type="o" direction="out"/><arg type="o" direction="out"/><arg type="a{sv}" direction="out"/></method>
        </interface>
        <interface name="org.freedesktop.NetworkManager.Device.Wireless">
            <method name="RequestScan"><arg type="a{sv}" direction="in"/></method>
        </interface>
        <interface name="org.freedesktop.DBus.Properties">
            <method name="GetAll"><arg type="s" direction="in"/><arg type="a{sv}" direction="out"/></method>
        </interface>
    </node>"#).unwrap();
    let denied = Rc::new(Cell::new(true));
    let blocked = denied.clone();
    let activated = Rc::new(Cell::new(0));
    let count = activated.clone();
    let manager = bus
        .register_object(ROOT, &info.lookup_interface(NAME).unwrap())
        .method_call(move |_, _, _, _, method, args, call| {
            if method == "GetDevices" {
                call.return_value(Some(&(vec![path(RADIO)],).to_variant()));
                return;
            }
            count.set(count.get() + 1);
            let data = args.child_get::<BTreeMap<String, services::Properties>>(0);
            assert_eq!(args.child_get::<ObjectPath>(1), path(RADIO));
            let hidden = data["802-11-wireless"]
                .get("hidden")
                .and_then(|v| v.get::<bool>())
                .unwrap_or_default();
            assert_eq!(
                args.child_get::<ObjectPath>(2),
                path(if hidden { "/" } else { AP })
            );
            assert_eq!(data["connection"]["autoconnect"].get::<bool>(), Some(false));
            assert_eq!(
                data["802-11-wireless-security"]["psk-flags"].get::<u32>(),
                Some(2)
            );
            assert_eq!(
                data["802-11-wireless"]["ssid"].get::<Vec<u8>>().unwrap(),
                if hidden {
                    " 私人網絡 ".as_bytes()
                } else {
                    b"Test network"
                }
            );
            if hidden {
                assert_eq!(
                    data["802-11-wireless-security"]["key-mgmt"].str(),
                    Some("wpa-psk")
                );
                assert_eq!(
                    data["802-11-wireless-security"]["proto"]
                        .get::<Vec<String>>()
                        .unwrap(),
                    ["rsn"]
                );
                assert!(!data["connection"]["id"].str().unwrap().contains("私人"));
            }
            assert_eq!(
                args.child_get::<services::Properties>(3)["persist"].str(),
                Some("volatile")
            );
            if blocked.get() {
                call.return_dbus_error(
                    "org.freedesktop.NetworkManager.PermissionDenied",
                    "fixture-secret",
                );
            } else {
                call.return_value(Some(
                    &(path("/fixture"), path(ACTIVE), services::Properties::new()).to_variant(),
                ));
            }
        })
        .build()
        .unwrap();
    let switches = Rc::new(Cell::new((true, true, true)));
    let refuse = Rc::new(Cell::new(true));
    let unchanged = Rc::new(Cell::new(false));
    let writes = Rc::new(Cell::new(0));
    let read = switches.clone();
    let update = switches.clone();
    let deny = refuse.clone();
    let stall = unchanged.clone();
    let attempts = writes.clone();
    let power = properties(
        bus,
        ROOT,
        NAME,
        move || {
            let (network, hardware, enabled) = read.get();
            services::Properties::from([
                ("NetworkingEnabled".into(), network.to_variant()),
                ("WirelessHardwareEnabled".into(), hardware.to_variant()),
                ("WirelessEnabled".into(), enabled.to_variant()),
            ])
        },
        move |key, value| {
            assert_eq!(key, "WirelessEnabled");
            attempts.set(attempts.get() + 1);
            if deny.get() {
                return false;
            }
            if !stall.get() {
                update.set((true, true, value.get::<bool>().unwrap()));
            }
            true
        },
    );
    let scan = Rc::new(Cell::new(0));
    let requests = scan.clone();
    let wifi = bus
        .register_object(
            RADIO,
            &info
                .lookup_interface("org.freedesktop.NetworkManager.Device.Wireless")
                .unwrap(),
        )
        .method_call(move |_, _, _, _, _, _, call| {
            requests.set(requests.get() + 1);
            call.return_value(None);
        })
        .build()
        .unwrap();
    let visible = Rc::new(Cell::new(true));
    let show = visible.clone();
    let managed = Rc::new(Cell::new(true));
    let owned = managed.clone();
    let dev = bus
        .register_object(
            RADIO,
            &info
                .lookup_interface("org.freedesktop.DBus.Properties")
                .unwrap(),
        )
        .method_call(move |_, _, _, _, _, args, call| {
            let props = if args.child_get::<String>(0).ends_with(".Wireless") {
                let points = if show.get() { vec![path(AP)] } else { vec![] };
                services::Properties::from([
                    ("AccessPoints".into(), points.to_variant()),
                    ("ActiveAccessPoint".into(), path("/").to_variant()),
                ])
            } else {
                services::Properties::from([
                    ("DeviceType".into(), 2u32.to_variant()),
                    ("Interface".into(), "test-wifi".to_variant()),
                    ("Managed".into(), owned.get().to_variant()),
                ])
            };
            call.return_value(Some(&(props,).to_variant()));
        })
        .build()
        .unwrap();
    let moved = Rc::new(Cell::new(false));
    let changed = moved.clone();
    let point = properties(
        bus,
        AP,
        "org.freedesktop.NetworkManager.AccessPoint",
        move || {
            let ssid = if changed.get() {
                "Other"
            } else {
                "Test network"
            };
            services::Properties::from([
                ("Ssid".into(), ssid.as_bytes().to_variant()),
                ("Flags".into(), 1u32.to_variant()),
                ("RsnFlags".into(), 0x100u32.to_variant()),
                ("WpaFlags".into(), 0u32.to_variant()),
                ("Strength".into(), 92u8.to_variant()),
            ])
        },
        |_, _| false,
    );
    let active = properties(
        bus,
        ACTIVE,
        "org.freedesktop.NetworkManager.Connection.Active",
        || {
            services::Properties::from([
                ("State".into(), 2u32.to_variant()),
                ("Devices".into(), vec![path(RADIO)].to_variant()),
            ])
        },
        |_, _| false,
    );
    press("wifi-refresh");
    let loaded = || child(win.upcast_ref(), "wifi-connect").is_some_and(|b| b.is_sensitive());
    wait_until(loaded);
    assert_eq!(scan.get(), 0);
    press("wifi-scan");
    wait_until(|| message().contains("Scan requested"));
    assert_eq!(scan.get(), 1);
    let password = || find::<gtk::PasswordEntry>(win, "wifi-password");
    password().set_text("short");
    press("wifi-connect");
    assert!(message().contains("length"));
    assert!(password().text().is_empty());
    moved.set(true);
    password().set_text("fixture-secret");
    press("wifi-connect");
    wait_until(|| loaded() && message().contains("network changed"));
    assert_eq!(activated.get(), 0);
    moved.set(false);
    press("wifi-refresh");
    wait_until(loaded);
    password().set_text("fixture-secret");
    press("wifi-connect");
    wait_until(|| loaded() && message().contains("permissions"));
    assert!(!message().contains("fixture-secret"));
    assert!(password().text().is_empty());
    denied.set(false);
    password().set_text("fixture-secret");
    press("wifi-connect");
    wait_until(|| loaded() && message().contains("Wi-Fi connected"));
    assert_eq!(activated.get(), 2);
    let menu = find::<gtk::DropDown>(win, "wifi-network");
    password().set_text("fixture-secret");
    menu.set_selected(1);
    assert!(password().text().is_empty());
    let security = find::<gtk::DropDown>(win, "wifi-hidden-security");
    password().set_text("fixture-secret");
    security.set_selected(2);
    assert!(!password().is_visible());
    assert!(password().text().is_empty());
    menu.set_selected(0);
    assert!(password().is_visible());
    visible.set(false);
    press("wifi-refresh");
    wait_until(loaded);
    let name = find::<gtk::Entry>(win, "wifi-hidden-name");
    assert!(gtk::prelude::WidgetExt::is_visible(&name));
    assert!(
        find::<gtk::Label>(win, "wifi-info")
            .text()
            .contains("broadcast")
    );
    name.set_text(&"中".repeat(11));
    press("wifi-connect");
    assert!(message().contains("32 bytes"));
    name.set_text(" 私人網絡 ");
    managed.set(false);
    password().set_text("fixture-secret");
    press("wifi-connect");
    wait_until(|| message().contains("adapter changed"));
    wait_until(|| child(win.upcast_ref(), "wifi-connect").is_none());
    assert_eq!(activated.get(), 2);
    managed.set(true);
    press("wifi-refresh");
    wait_until(loaded);
    find::<gtk::Entry>(win, "wifi-hidden-name").set_text(" 私人網絡 ");
    password().set_text("fixture-secret");
    press("wifi-connect");
    wait_until(|| loaded() && message().contains("Wi-Fi connected"));
    assert_eq!(activated.get(), 3);
    assert_eq!(scan.get(), 1);
    press("wifi-power");
    wait_until(|| loaded() && message().contains("permissions"));
    assert!(switches.get().2);
    assert_eq!(writes.get(), 1);
    refuse.set(false);
    switches.set((true, false, false));
    press("wifi-power");
    let blocked = || child(win.upcast_ref(), "wifi-blocked").is_some();
    wait_until(|| blocked() && message().contains("status changed"));
    assert!(
        find::<gtk::Label>(win, "wifi-blocked")
            .text()
            .contains("hardware")
    );
    assert_eq!(writes.get(), 1);
    assert!(child(win.upcast_ref(), "wifi-scan").is_none());
    switches.set((false, true, true));
    press("wifi-refresh");
    wait_until(|| {
        blocked()
            && find::<gtk::Label>(win, "wifi-blocked")
                .text()
                .contains("networking disabled")
    });
    switches.set((true, true, true));
    press("wifi-refresh");
    wait_until(loaded);
    unchanged.set(true);
    press("wifi-power");
    wait_until(|| loaded() && message().contains("Could not verify"));
    unchanged.set(false);
    press("wifi-power");
    wait_until(|| {
        child(win.upcast_ref(), "wifi-power").is_some() && message().contains("turned off")
    });
    assert!(!switches.get().2);
    assert!(child(win.upcast_ref(), "wifi-scan").is_none());
    assert!(child(win.upcast_ref(), "wifi-connect").is_none());
    press("wifi-power");
    wait_until(|| loaded() && message().contains("turned on"));
    assert!(switches.get().2);
    assert_eq!(writes.get(), 4);
    assert_eq!(scan.get(), 1);
    assert_eq!(activated.get(), 3);
    let draft = ui.draft.borrow().to_string();
    assert!(!draft.contains("fixture-secret") && !draft.contains("私人"));
    ui.go("System");
    for id in [manager, wifi, dev, point, active, power] {
        bus.unregister_object(id).unwrap();
    }
}

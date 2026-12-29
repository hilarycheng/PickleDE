use super::*;
use glib::variant::ObjectPath;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

const ADAPTER: &str = "/org/bluez/hci0";
const DEVICE: &str = "/org/bluez/hci0/dev_02_00_00_00_00_01";
const RADIO: &str = "org.bluez.Adapter1";
const DEV: &str = "org.bluez.Device1";

#[test]
#[ignore = "Requires an isolated compositor and private BlueZ service"]
fn bluetooth_devices() {
    let (_app, bus, ui, win) = providers::session("Bluetooth");
    let press = |id: &str| find::<gtk::Button>(&win, id).emit_clicked();
    let message = || find::<gtk::Label>(&win, "settings-message").text();
    let enabled = |name: &str| child(win.upcast_ref(), name).is_some_and(|w| w.is_sensitive());
    press("open-pairing");
    pump();
    assert!(!enabled("pairing-power"));
    claim(&bus, "org.bluez");
    let paired = Rc::new(Cell::new(true));
    let powered = Rc::new(Cell::new(true));
    let active = Rc::new(Cell::new(false));
    let deny = Rc::new(Cell::new(true));
    let scan = Rc::new(RefCell::new(String::new()));
    let info = gio::DBusNodeInfo::for_xml(
        r#"<node>
      <interface name="org.freedesktop.DBus.ObjectManager">
        <method name="GetManagedObjects"><arg type="a{oa{sa{sv}}}" direction="out"/></method>
      </interface>
      <interface name="org.bluez.Adapter1">
        <method name="StartDiscovery"/><method name="StopDiscovery"/>
        <method name="RemoveDevice"><arg type="o" direction="in"/></method>
      </interface>
    </node>"#,
    )
    .unwrap();
    let manager = bus
        .register_object(
            "/",
            &info
                .lookup_interface("org.freedesktop.DBus.ObjectManager")
                .unwrap(),
        )
        .method_call(glib::clone!(
            #[strong]
            powered,
            #[strong]
            paired,
            #[strong]
            active,
            move |_, _, _, _, _, _, call| {
                let adapter = ObjectPath::try_from(ADAPTER).unwrap();
                let items = BTreeMap::from([
                    (
                        adapter.clone(),
                        BTreeMap::from([(
                            RADIO,
                            BTreeMap::from([("Powered", powered.get().to_variant())]),
                        )]),
                    ),
                    (
                        ObjectPath::try_from(DEVICE).unwrap(),
                        BTreeMap::from([(
                            DEV,
                            BTreeMap::from([
                                ("Adapter", adapter.to_variant()),
                                ("Address", "02:00:00:00:00:01".to_variant()),
                                ("Alias", "Test headset".to_variant()),
                                ("Paired", paired.get().to_variant()),
                                ("Connected", active.get().to_variant()),
                            ]),
                        )]),
                    ),
                ]);
                call.return_value(Some(&(items,).to_variant()));
            }
        ))
        .build()
        .unwrap();
    let prop = properties(
        &bus,
        ADAPTER,
        RADIO,
        services::Properties::new,
        glib::clone!(
            #[strong]
            powered,
            move |name, value| {
                assert_eq!(name, "Powered");
                powered.set(value.get::<bool>().unwrap());
                true
            }
        ),
    );
    let adapter = bus
        .register_object(ADAPTER, &info.lookup_interface(RADIO).unwrap())
        .method_call(glib::clone!(
            #[strong]
            scan,
            #[strong]
            deny,
            #[strong]
            paired,
            move |_, sender, _, _, name, args, call| {
                match name {
                    "StartDiscovery" => *scan.borrow_mut() = sender.unwrap().into(),
                    "StopDiscovery" => scan.borrow_mut().clear(),
                    "RemoveDevice" => {
                        assert_eq!(args.child_get::<ObjectPath>(0).as_str(), DEVICE);
                        if deny.get() {
                            call.return_dbus_error("org.bluez.Error.NotAuthorized", "Rejected");
                            return;
                        }
                        paired.set(false);
                    }
                    _ => panic!("unexpected Bluetooth action"),
                }
                call.return_value(None);
            }
        ))
        .build()
        .unwrap();

    let alive = |owner: &str| {
        bus.call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameHasOwner",
            Some(&(owner,).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            1200,
            gio::Cancellable::NONE,
        )
        .unwrap()
        .child_get::<bool>(0)
    };
    press("pairing-refresh");
    wait_until(|| enabled("pairing-scan"));
    assert!(!enabled("pairing-forget") && scan.borrow().is_empty());
    press("pairing-scan");
    wait_until(|| !scan.borrow().is_empty());
    assert!(alive(&scan.borrow()));
    press("pairing-stop");
    wait_until(|| enabled("pairing-power") && !alive(&scan.borrow()));
    press("pairing-power");
    wait_until(|| enabled("pairing-power") && !powered.get());
    assert!(!enabled("pairing-scan"));
    press("pairing-power");
    wait_until(|| enabled("pairing-scan") && powered.get());
    let forget = || {
        find::<gtk::CheckButton>(&win, "pairing-confirm-forget").set_active(true);
        press("pairing-forget");
    };
    active.set(true);
    forget();
    wait_until(|| message().contains("changed") && enabled("pairing-scan"));
    assert!(paired.get() && !enabled("pairing-power"));
    active.set(false);
    press("pairing-refresh");
    wait_until(|| enabled("pairing-power"));
    forget();
    wait_until(|| message().contains("permissions") && enabled("pairing-power"));
    assert!(paired.get());
    deny.set(false);
    forget();
    wait_until(|| message().contains("forgotten") && enabled("pairing-power"));
    assert!(!paired.get());
    scan.borrow_mut().clear();
    press("pairing-scan");
    wait_until(|| !scan.borrow().is_empty());
    ui.go("Desktop");
    wait_until(|| !alive(&scan.borrow()));
    win.close();
    pump();
    for id in [adapter, manager, prop] {
        bus.unregister_object(id).unwrap();
    }
}

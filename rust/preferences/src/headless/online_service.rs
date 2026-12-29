use super::*;
use glib::variant::ObjectPath;
use std::{cell::Cell, collections::BTreeMap, rc::Rc};

#[test]
#[ignore = "Requires a private account provider double"]
fn provider_inventory() {
    let (_app, bus, ui, win) = providers::session("Online Accounts");
    let value = |id: &str| find::<gtk::Label>(&win, id).text();
    wait_until(|| value("online-status").contains("No compatible"));
    let queries = Rc::new(Cell::new(0u32));
    let total = queries.clone();
    claim(&bus, "org.gnome.OnlineAccounts");
    let info = gio::DBusNodeInfo::for_xml(
        r#"<node><interface name="org.freedesktop.DBus.ObjectManager">
        <method name="GetManagedObjects"><arg type="a{oa{sa{sv}}}" direction="out"/></method>
        </interface></node>"#,
    )
    .unwrap();
    let id = bus
        .register_object(
            "/org/gnome/OnlineAccounts",
            &info
                .lookup_interface("org.freedesktop.DBus.ObjectManager")
                .unwrap(),
        )
        .method_call(move |_, _, _, _, method, _, call| {
            assert_eq!(method, "GetManagedObjects");
            total.set(total.get() + 1);
            let account = services::Properties::from([
                ("Identity".into(), "internal-id".to_variant()),
                ("PresentationIdentity".into(), "Sample".to_variant()),
                ("ProviderName".into(), "Test service".to_variant()),
                ("AttentionNeeded".into(), true.to_variant()),
                ("FilesDisabled".into(), true.to_variant()),
            ]);
            let map = BTreeMap::from([(
                ObjectPath::try_from("/org/gnome/OnlineAccounts/Accounts/1").unwrap(),
                BTreeMap::from([
                    ("org.gnome.OnlineAccounts.Account", account),
                    (
                        "org.gnome.OnlineAccounts.Files",
                        services::Properties::new(),
                    ),
                    (
                        "org.gnome.OnlineAccounts.Calendar",
                        services::Properties::new(),
                    ),
                ]),
            )]);
            call.return_value(Some(&(map,).to_variant()));
        })
        .build()
        .unwrap();
    find::<gtk::Button>(&win, "online-refresh").emit_clicked();
    wait_until(|| child(win.upcast_ref(), "online-name").is_some());
    assert_eq!(value("online-name"), "Test service  ·  Sample");
    let features = value("online-features");
    assert!(
        features.contains("Calendar")
            && features.contains("Sign-in required")
            && !features.contains("Files")
    );
    ui.go("Desktop");
    pump();
    assert_eq!(queries.get(), 1);
    win.close();
    pump();
    bus.unregister_object(id).unwrap();
}

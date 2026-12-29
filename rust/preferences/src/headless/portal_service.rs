use super::*;
use std::collections::BTreeMap;

#[test]
#[ignore = "Requires an actual private portal permission store with a disposable data directory"]
fn permission_store() {
    let (_app, _bus, ui, win) = providers::session("Privacy");
    let home = glib::home_dir();
    assert_eq!(
        env::var_os("XDG_DATA_HOME").unwrap(),
        home.join("data").as_os_str()
    );
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).unwrap();
    let store = "org.freedesktop.impl.portal.PermissionStore";
    let path = "/org/freedesktop/impl/portal/PermissionStore";
    let invoke = |method: &str, args: glib::Variant| {
        bus.call_sync(
            Some(store),
            path,
            store,
            method,
            Some(&args),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            1800,
            gio::Cancellable::NONE,
        )
        .unwrap()
    };
    let set = |item: &str, app: &str, value: &str| {
        invoke(
            "SetPermission",
            ("devices", true, item, app, vec![value]).to_variant(),
        );
    };
    let get = |resource: &str| {
        invoke("Lookup", ("devices", resource).to_variant())
            .child_get::<BTreeMap<String, Vec<String>>>(0)
    };
    let app = "org.picklede.Fixture";
    let other = "org.picklede.Other";
    set("camera", app, "yes");
    set("camera", other, "no");
    set("microphone", app, "no");
    let enabled = |id: &str| child(win.upcast_ref(), id).is_some_and(|w| w.is_sensitive());
    let press = |id: &str| find::<gtk::Button>(&win, id).emit_clicked();
    let message = || find::<gtk::Label>(&win, "settings-message").text();
    let ready = || enabled("confirm-camera-org.picklede.Fixture");
    let reset = || {
        find::<gtk::CheckButton>(&win, "confirm-camera-org.picklede.Fixture").set_active(true);
        press("reset-camera-org.picklede.Fixture");
    };
    press("open-permissions");
    wait_until(ready);
    assert!(!enabled("reset-camera-org.picklede.Fixture"));
    set("camera", app, "ask");
    reset();
    wait_until(|| ready() && message().contains("changed"));
    assert_eq!(get("camera")[app], ["ask"]);
    reset();
    wait_until(|| enabled("confirm-camera-org.picklede.Other") && message().contains("reset"));
    assert!(!get("camera").contains_key(app));
    assert_eq!(get("camera")[other], ["no"]);
    assert_eq!(get("microphone")[app], ["no"]);
    assert!(!ready());
    ui.go("Desktop");
    win.close();
    pump();
}

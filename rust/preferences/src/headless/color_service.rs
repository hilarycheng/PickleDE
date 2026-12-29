use super::*;
use glib::variant::ObjectPath;
use std::{cell::Cell, rc::Rc};

#[test]
#[ignore = "Requires a private color service"]
fn display_profiles() {
    let (_app, bus, ui, win) = providers::session("Color & Tablets");
    let status = || find::<gtk::Label>(&win, "color-status").text();
    let refresh = || find::<gtk::Button>(&win, "color-refresh").emit_clicked();
    wait_until(|| status().contains("No running color service"));
    let present = Rc::new(Cell::new(false));
    let connected = present.clone();
    const ROOT: &str = "/org/freedesktop/ColorManager";
    const DEVICE: &str = "/org/freedesktop/ColorManager/devices/panel1";
    const NAME: &str = "org.freedesktop.ColorManager";
    claim(&bus, NAME);
    let def = gio::DBusNodeInfo::for_xml(r#"<node><interface name="org.freedesktop.ColorManager">
      <method name="GetDevicesByKind"><arg type="s" direction="in"/><arg type="ao" direction="out"/></method>
      </interface></node>"#).unwrap();
    let id = bus
        .register_object(ROOT, &def.lookup_interface(NAME).unwrap())
        .method_call(move |_, _, _, _, method, args, call| {
            assert_eq!(method, "GetDevicesByKind");
            assert_eq!(args.child_get::<String>(0), "display");
            let paths = if connected.get() {
                vec![ObjectPath::try_from(DEVICE).unwrap()]
            } else {
                Vec::new()
            };
            call.return_value(Some(&(paths,).to_variant()));
        })
        .build()
        .unwrap();
    refresh();
    wait_until(|| status().contains("No displays registered"));
    present.set(true);
    let record = properties(
        &bus,
        DEVICE,
        "org.freedesktop.ColorManager.Device",
        || {
            services::Properties::from([
                ("Kind".into(), "display".to_variant()),
                ("Vendor".into(), "Sample".to_variant()),
                ("Model".into(), "Panel".to_variant()),
                ("Enabled".into(), false.to_variant()),
                (
                    "Profiles".into(),
                    vec![ObjectPath::try_from("/profiles/one").unwrap()].to_variant(),
                ),
            ])
        },
        |_, _| panic!("Color inventory must be read-only"),
    );
    refresh();
    wait_until(|| status().contains("Sample Panel"));
    assert!(status().contains("1 registered") && status().contains("disabled in colord"));
    bus.unregister_object(record).unwrap();
    refresh();
    wait_until(|| status().contains("record unavailable"));
    ui.go("Desktop");
    pump();
    win.close();
    pump();
    bus.unregister_object(id).unwrap();
}

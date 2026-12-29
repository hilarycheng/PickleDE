use super::*;

#[test]
#[ignore = "Requires a disposable bus and simulated AT-SPI status"]
fn accessibility() {
    let (_app, bus, ui, win) = providers::session("Accessibility");
    let status = || find::<gtk::Label>(&win, "accessibility-bus").text();
    wait_until(|| status().contains("unavailable"));
    claim(&bus, "org.a11y.Bus");
    let service = properties(
        &bus,
        "/org/a11y/bus",
        "org.a11y.Status",
        || {
            services::Properties::from([
                ("IsEnabled".into(), true.to_variant()),
                ("ScreenReaderEnabled".into(), false.to_variant()),
            ])
        },
        |_, _| false,
    );
    find::<gtk::Button>(&win, "accessibility-refresh").emit_clicked();
    wait_until(|| status().contains("bus enabled") && status().contains("preference disabled"));
    let settings = gio::Settings::new("org.gnome.desktop.a11y.interface");
    let before = settings.boolean("high-contrast");
    let contrast = || find::<gtk::Switch>(&win, "high-contrast");
    contrast().set_active(!before);
    find::<gtk::Button>(&win, "accessibility-appearance").emit_clicked();
    assert_eq!(settings.boolean("high-contrast"), before);
    ui.go("Accessibility");
    assert_eq!(contrast().is_active(), !before);
    ui.save();
    assert_eq!(settings.boolean("high-contrast"), !before);
    contrast().set_active(before);
    ui.save();
    assert_eq!(settings.boolean("high-contrast"), before);
    ui.go("Desktop");
    win.close();
    pump();
    bus.unregister_object(service).unwrap();
}

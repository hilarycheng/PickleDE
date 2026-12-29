use super::*;

#[test]
#[ignore = "Requires the virtual compositor and disposable screencast backend"]
fn scoped_sharing() {
    let (_app, _bus, ui, win) = providers::session("Sharing");
    let press = |name: &str| find::<gtk::Button>(&win, name).emit_clicked();
    let toggle = || find::<gtk::Button>(&win, "sharing-change");
    let granted = || config::query(&["query"]).unwrap()["sharing"] == true;
    let consent = || find::<gtk::CheckButton>(&win, "sharing-consent").set_active(true);
    let info = config::query(&["query"]).unwrap();
    assert_eq!(info["backend"], "headless");
    assert_eq!(info["xwayland"], false);
    assert!(!granted() && !toggle().is_sensitive());
    consent();
    assert!(!granted() && toggle().is_sensitive());
    press("sharing-change");
    assert!(granted());
    assert!(
        find::<gtk::Label>(&win, "sharing-status")
            .text()
            .contains("allowed")
    );
    press("sharing-change");
    assert!(!granted());
    consent();
    config::ctl(&["share", "start"]).unwrap();
    press("sharing-change");
    assert!(
        find::<gtk::Label>(&win, "settings-message")
            .text()
            .contains("changed elsewhere")
    );
    assert!(granted());
    press("sharing-change");
    assert!(!granted());
    let path = glib::home_dir().join("config/picklede/config.toml");
    let profile = std::fs::read_to_string(&path).unwrap();
    assert!(profile.contains("/usr/bin/sleep") && profile.contains("screencast ="));
    std::fs::write(path, "xwayland = false\n").unwrap();
    config::ctl(&["reload"]).unwrap();
    press("sharing-refresh");
    assert!(child(win.upcast_ref(), "sharing-consent").is_none());
    assert!(!toggle().is_sensitive() && !granted());
    ui.go("Desktop");
    win.close();
    pump();
}

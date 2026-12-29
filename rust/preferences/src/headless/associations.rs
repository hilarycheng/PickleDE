use super::*;

#[test]
#[ignore = "Requires a private catalog, home and Wayland display"]
fn reversible_handlers() {
    let dir = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap())
        .canonicalize()
        .unwrap();
    assert_eq!(dir.parent(), Some(std::path::Path::new("/tmp")));
    assert_eq!(glib::user_config_dir(), dir.join("config"));
    assert_eq!(glib::user_data_dir(), dir.join("data"));
    assert_eq!(env::var("GSETTINGS_BACKEND").unwrap(), "memory");
    assert_eq!(env::var("WAYLAND_DISPLAY").unwrap(), "picklede-0");
    assert_eq!(env::var("XDG_CURRENT_DESKTOP").unwrap(), "PickleDE");
    assert!(env::var_os("DISPLAY").is_none());
    let global = dir.join("config/mimeapps.list");
    let original = std::fs::read(&global).unwrap();
    let local = dir.join("config/picklede-mimeapps.list");
    let effective = |mime: &str| {
        let result = std::process::Command::new("/usr/bin/gio")
            .args(["mime", mime])
            .output()
            .unwrap();
        assert!(result.status.success());
        String::from_utf8(result.stdout)
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .to_owned()
    };
    let state = config::query(&["query"]).unwrap();
    assert_eq!(state["backend"], "headless");
    gtk::init().unwrap();
    let app = gtk::Application::builder()
        .application_id(APP)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let editor = ui::show(&app, state, json!({}), "Default Apps", "picklede-0");
    let win = editor.window.upgrade().unwrap();
    pump();
    assert!(!local.exists());
    let calculator = || find::<gtk::DropDown>(&win, "calculator");
    assert_eq!(calculator().selected(), 0);
    calculator().set_selected(2);
    assert!(config::read().unwrap().get("calculator").is_none());
    editor.go("Desktop");
    editor.go("Default Apps");
    assert_eq!(calculator().selected(), 2);
    editor.save();
    assert_eq!(config::read().unwrap()["calculator"], "gnome-calculator");
    calculator().set_selected(0);
    editor.save();
    assert!(config::read().unwrap().get("calculator").is_none());
    assert!(!local.exists());
    editor.go("Search");
    let include = || find::<gtk::Switch>(&win, "search-include");
    assert!(include().is_active());
    include().set_active(false);
    find::<gtk::Switch>(&win, "search_keywords").set_active(false);
    editor.go("Desktop");
    assert!(config::read().unwrap().get("search_hidden").is_none());
    editor.go("Search");
    assert!(!include().is_active());
    editor.save();
    let prefs = config::read().unwrap();
    assert_eq!(prefs["search_keywords"], false);
    assert_eq!(prefs["search_hidden"], json!(["Fixture.desktop"]));
    find::<gtk::Button>(&win, "search-restore").emit_clicked();
    editor.save();
    assert!(config::read().unwrap().get("search_hidden").is_none());
    editor.go("Default Apps");
    assert!(!local.exists());
    let pick = |i| find::<gtk::DropDown>(&win, "default-type").set_selected(i as u32);
    let choose = || {
        let menu = find::<gtk::DropDown>(&win, "default-provider");
        let items = menu.model().unwrap().downcast::<gtk::StringList>().unwrap();
        let index = (0..items.n_items())
            .find(|&i| items.string(i).unwrap().ends_with("Fixture.desktop"))
            .unwrap();
        menu.set_selected(index);
        let confirm = find::<gtk::CheckButton>(&win, "default-wine");
        let apply = find::<gtk::Button>(&win, "default-use");
        assert!(confirm.is_visible());
        assert!(!apply.is_sensitive());
        confirm.set_active(true);
        assert!(apply.is_sensitive());
        apply
    };
    for (i, (_, mime)) in defaults::TYPES.iter().enumerate() {
        pick(i);
        assert!(effective(mime).ends_with("wine-extension-fixture.desktop"));
        choose().emit_clicked();
        assert!(
            effective(mime).ends_with("Fixture.desktop"),
            "handler for {mime}"
        );
        assert_eq!(std::fs::read(&global).unwrap(), original);
    }
    editor.go("System");
    editor.go("Default Apps");
    for (i, (_, mime)) in defaults::TYPES.iter().enumerate() {
        pick(i);
        let reset = find::<gtk::Button>(&win, "default-restore");
        assert!(reset.is_sensitive());
        reset.emit_clicked();
        assert!(
            effective(mime).ends_with("wine-extension-fixture.desktop"),
            "restore {mime}"
        );
    }
    assert_eq!(std::fs::read(&global).unwrap(), original);
    let apply = choose();
    std::fs::write(&local, "# other tool\n").unwrap();
    apply.emit_clicked();
    assert!(
        find::<gtk::Label>(&win, "settings-message")
            .text()
            .contains("changed")
    );
    assert_eq!(std::fs::read_to_string(&local).unwrap(), "# other tool\n");
    win.close();
}

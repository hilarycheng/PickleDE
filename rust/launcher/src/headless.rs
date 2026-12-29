//! Exercise the live widget, key handlers and compositor command boundary in a disposable preview.
#[path = "power_test.rs"]
mod power_test;
use super::*;
use gtk::{gdk, glib};
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

fn pump() {
    let context = glib::MainContext::default();
    let stop = Instant::now() + Duration::from_millis(110);
    while Instant::now() < stop {
        context.iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn named(parent: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    if parent.widget_name() == name {
        return Some(parent.clone());
    }
    let mut next = parent.first_child();
    while let Some(widget) = next {
        if let Some(found) = named(&widget, name) {
            return Some(found);
        }
        next = widget.next_sibling();
    }
    None
}

fn open(
    app: &gtk::Application,
    screen: Screen,
) -> (gtk::ApplicationWindow, gtk::Entry, gtk::SingleSelection) {
    picker::show(app, query(&["query"]).unwrap(), screen, false);
    pump();
    let win = app
        .active_window()
        .unwrap()
        .downcast::<gtk::ApplicationWindow>()
        .unwrap();
    let input = named(win.upcast_ref(), "launcher-search")
        .unwrap()
        .downcast::<gtk::Entry>()
        .unwrap();
    let list = named(win.upcast_ref(), "launcher-list")
        .unwrap()
        .downcast::<gtk::ListView>()
        .unwrap();
    let selected = list.model().and_downcast::<gtk::SingleSelection>().unwrap();
    (win, input, selected)
}

#[test]
#[ignore = "Run only with a disposable home and private software compositor"]
fn isolated_picker() {
    let dir = PathBuf::from(env::var_os("PICKLEDE_PREVIEW_DIR").unwrap())
        .canonicalize()
        .unwrap();
    assert!(dir.starts_with("/tmp") && dir != std::path::Path::new("/tmp"));
    for key in [
        "XDG_RUNTIME_DIR",
        "HOME",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
    ] {
        assert!(
            PathBuf::from(env::var_os(key).unwrap())
                .canonicalize()
                .unwrap()
                .starts_with(&dir)
        );
    }
    assert_eq!(env::var("GSETTINGS_BACKEND").unwrap(), "memory");
    assert!(env::var_os("DISPLAY").is_none());
    assert_eq!(env::var("WAYLAND_DISPLAY").unwrap(), "picklede-0");
    assert!(dir.join("picklede-0.ctl").exists());
    assert!(
        env::var("DBUS_SESSION_BUS_ADDRESS")
            .unwrap()
            .starts_with(&format!("unix:path={}", dir.display()))
    );
    assert_eq!(query(&["query"]).unwrap()["windows"], serde_json::json!([]));
    let data = glib::user_data_dir().join("applications");
    fs::create_dir_all(&data).unwrap();
    assert!(data.canonicalize().unwrap().starts_with(&dir));
    let marker = dir.join("launch ok");
    let path = data.join("org.picklede.TestLauncher.desktop");
    assert!(!marker.exists() && !path.exists());
    fs::write(&path,format!("[Desktop Entry]\nType=Application\nName=PickleDE Launcher Fixture\nComment=picklede-description-test\nKeywords=picklede-keyword-test;\nExec=/usr/bin/touch \"{}\" %U\nIcon=system-run\n",marker.display())).unwrap();
    gtk::init().unwrap();
    let app = gtk::Application::builder()
        .application_id(ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();

    let settings = glib::user_config_dir().join("picklede/desktop.json");
    assert!(!settings.exists());
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let matches = |needle: &str, count: u32| {
        let (window, input, selection) = open(&app, Screen::Apps);
        input.set_text(needle);
        assert_eq!(selection.n_items(), count, "{needle}");
        window.close();
        pump();
    };
    matches("picklede-keyword-test", 1);
    matches("picklede-description-test", 1);
    fs::write(
        &settings,
        r#"{"search_keywords":false,"search_descriptions":false}"#,
    )
    .unwrap();
    matches("picklede-keyword-test", 0);
    matches("picklede-description-test", 0);
    matches("PickleDE Launcher Fixture", 1);
    fs::write(
        &settings,
        r#"{"search_hidden":["org.picklede.TestLauncher.desktop"]}"#,
    )
    .unwrap();
    matches("PickleDE Launcher Fixture", 0);
    fs::remove_file(&settings).unwrap();
    matches("PickleDE Launcher Fixture", 1);
    assert!(!marker.exists());

    let (win, input, selection) = open(&app, Screen::Place(vec![]));
    assert_eq!(selection.n_items(), 10);
    let controls = win.observe_controllers();
    let send = |key: gdk::Key| {
        (0..controls.n_items())
            .filter_map(|i| controls.item(i).and_downcast::<gtk::EventControllerKey>())
            .any(|keys| {
                keys.emit_by_name::<bool>(
                    "key-pressed",
                    &[&key, &0u32, &gdk::ModifierType::empty()],
                )
            })
    };
    assert!(send(gdk::Key::Up));
    assert_eq!(selection.selected(), 9);
    assert!(send(gdk::Key::Down));
    assert_eq!(selection.selected(), 0);
    input.emit_activate();
    assert!(send(gdk::Key::BackSpace));
    assert_eq!(selection.n_items(), 10);
    for expected in [
        "Workspace 1",
        "Keep assignment",
        "Floating",
        "Allow moves",
        "PickleDE Launcher Fixture",
    ] {
        input.set_text(expected);
        assert_eq!(selection.n_items(), 1, "{expected}");
        input.emit_activate();
        pump();
    }
    assert!(!win.is_visible());
    assert!(marker.is_file());
    fs::remove_file(&marker).unwrap();
    fs::remove_file(&path).unwrap();

    let (win, input, selection) = open(&app, Screen::Workspace);
    input.set_text("Workspace 0");
    assert_eq!(selection.n_items(), 1);
    input.emit_activate();
    pump();
    assert!(!win.is_visible());
    assert_eq!(query(&["query"]).unwrap()["active"], 10);
    control(&["workspace", "1"]).unwrap();
}

//! Each test runs in a separate GTK process on a disposable compositor.
use super::*;

fn editor(running: bool) -> (gtk::Application, ui::Model, gtk::ApplicationWindow) {
    let home = PathBuf::from(env::var_os("PICKLEDE_PREVIEW_DIR").unwrap());
    assert_eq!(home.parent(), Some(std::path::Path::new("/tmp")));
    assert_eq!(config::root(), home.join("config/picklede"));
    assert_eq!(env::var("WAYLAND_DISPLAY").unwrap(), "picklede-0");
    let mut state = config::query(&["query"]).unwrap();
    if running {
        state["windows"] =
            json!([{"id":72,"app_id":"org.aw.running","title":"Unsaved note","workspace":1}]);
    }
    gtk::init().unwrap();
    let app = gtk::Application::builder()
        .application_id(APP)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let model = ui::show(&app, state, config::read().unwrap(), "Layout", "picklede-0");
    let win = model.window.upgrade().unwrap();
    pump();
    (app, model, win)
}

// Exercise the existing picker without typing a technical ID.
fn choose(win: &gtk::ApplicationWindow, name: &str) {
    let menu = find::<gtk::DropDown>(win, "workspace-open");
    let items = menu.model().unwrap();
    let matches: Vec<_> = (0..items.n_items())
        .filter(|&i| {
            items
                .item(i)
                .unwrap()
                .downcast::<gtk::StringObject>()
                .unwrap()
                .string()
                .as_str()
                == name
        })
        .collect();
    assert_eq!(matches.len(), 1, "expected one selectable entry for {name}");
    menu.set_selected(matches[0]);
}

fn assign(win: &gtk::ApplicationWindow, ws: u32) {
    find::<gtk::DropDown>(win, "workspace-target").set_selected(ws - 1);
    let set = find::<gtk::Button>(win, "workspace-set");
    assert!(set.is_sensitive());
    set.emit_clicked();
}

fn saved(id: &str, ws: u32) {
    let opts = config::read().unwrap();
    let rule = &opts["app_workspaces"][id];
    assert_eq!(rule.get("workspace").unwrap_or(rule), &json!(ws), "{opts}");
}

#[test]
#[ignore = "Dedicated private Settings seat"]
fn aw01_desktop_catalog_uses_distinct_shortcut_names() {
    let (_app, _model, win) = editor(false);
    for name in ["AW Personal", "AW Work", "AW Notes"] {
        choose(&win, name);
    }
}

#[test]
#[ignore = "Dedicated private Settings seat"]
fn aw02_unopened_shortcuts_sharing_an_executable_save_separately() {
    let (_app, model, win) = editor(false);
    choose(&win, "AW Personal");
    assign(&win, 3);
    choose(&win, "AW Work");
    assign(&win, 4);
    model.save();
    saved("aw-personal.desktop", 3);
    saved("aw-work.desktop", 4);
}

#[test]
#[ignore = "Dedicated private Settings seat"]
fn aw03_manifest_without_shortcut() {
    let (_app, model, win) = editor(false);
    choose(&win, "Brotato");
    assign(&win, 10);
    model.save();
    saved("steam_app_1942280", 10);
}

#[test]
#[ignore = "Dedicated private Settings seat"]
fn aw04_running_only_app_can_be_saved() {
    let (_app, model, win) = editor(true);
    choose(&win, "org.aw.running");
    assign(&win, 7);
    model.save();
    saved("org.aw.running", 7);
}

#[test]
#[ignore = "Dedicated private Settings seat"]
fn aw18_follow_on_launch_defaults_off_and_persists() {
    let (_app, model, win) = editor(true);
    choose(&win, "org.aw.running");
    let follow = find::<gtk::CheckButton>(&win, "workspace-follow-on-launch");
    assert!(!follow.is_active());
    follow.set_active(true);
    assign(&win, 10);
    model.save();
    saved("org.aw.running", 10);
    assert_eq!(
        config::read().unwrap()["app_workspaces"]["org.aw.running"]["follow_on_launch"],
        true
    );
}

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

#[test]
#[ignore = "Dedicated private Settings seat"]
fn ux01_settings_keep_outer_margins() {
    let (_app, model, win) = editor(false);
    for page in ["Layout", "Desktop"] {
        model.go(page);
        pump();
        let body = win.child().unwrap();
        let bar = win.titlebar().unwrap();
        for widget in [&bar, &body] {
            assert!(widget.is_mapped());
            assert!(widget.margin_start() >= 12 && widget.margin_end() >= 12);
            assert!(widget.width() > 0 && widget.width() <= win.width() - 24);
        }
        assert!(bar.margin_top() >= 12 && body.margin_bottom() >= 12);
    }
}

#[test]
#[ignore = "Dedicated private Settings seat"]
fn ux02_apply_saves_workspace_without_set_and_supports_batches() {
    let (_app, model, win) = editor(false);
    choose(&win, "Brotato");
    find::<gtk::DropDown>(&win, "workspace-target").set_selected(9);
    find::<gtk::CheckButton>(&win, "workspace-follow-on-launch").set_active(true);
    assert!(config::read().unwrap().get("app_workspaces").is_none());
    gtk::prelude::WidgetExt::activate_action(&win, "win.apply", None).unwrap();
    saved("steam_app_1942280", 10);
    assert_eq!(
        config::read().unwrap()["app_workspaces"]["steam_app_1942280"]["follow_on_launch"],
        true
    );
    let add = find::<gtk::Button>(&win, "workspace-set");
    assert_eq!(add.label().as_deref(), Some("Add to list"));
    assert!(add.is_mapped());
    choose(&win, "AW Personal");
    assign(&win, 3);
    choose(&win, "AW Work");
    find::<gtk::DropDown>(&win, "workspace-target").set_selected(3);
    assert_eq!(
        config::read().unwrap()["app_workspaces"]
            .as_object()
            .unwrap()
            .len(),
        1
    );
    find::<gtk::Button>(&win, "settings-apply").emit_clicked();
    saved("aw-personal.desktop", 3);
    saved("aw-work.desktop", 4);
    saved("steam_app_1942280", 10);
    assert_eq!(model.draft.borrow().clone(), config::read().unwrap());
}

#[test]
#[ignore = "Dedicated private Settings seat"]
fn gr06_login_screen_selects_only_visible_users() {
    let home = PathBuf::from(env::var_os("HOME").unwrap());
    assert_eq!(home.parent(), Some(std::path::Path::new("/tmp")));
    assert_eq!(env::var("WAYLAND_DISPLAY").unwrap(), "picklede-0");
    assert!(config::in_session());
    let mut state = config::query(&["query"]).unwrap();
    state["backend"] = json!("direct");
    gtk::init().unwrap();
    let app = gtk::Application::builder()
        .application_id(APP)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let model = ui::show(&app, state, config::read().unwrap(), "Login Screen", "picklede-0");
    let win = model.window.upgrade().unwrap();
    pump();
    // Never invoke the privileged save helper in a widget test.
    let one = find::<gtk::CheckButton>(&win, "visible-user-fixture");
    let two = find::<gtk::CheckButton>(&win, "visible-user-second");
    let new = find::<gtk::CheckButton>(&win, "visible-user-new");
    assert!(!new.is_active());
    for (a, b) in [(false, false), (true, false), (true, true), (false, true)] {
        one.set_active(a);
        two.set_active(b);
        pump();
        assert_eq!((one.is_active(), two.is_active(), new.is_active()), (a, b, false));
    }
    win.close();
}

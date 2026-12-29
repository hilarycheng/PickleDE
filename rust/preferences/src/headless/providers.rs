//! Extra device and account pages run on the disposable compositor and bus only.
use super::*;

pub(super) fn session(
    page: &str,
) -> (
    gtk::Application,
    gio::DBusConnection,
    ui::Model,
    gtk::ApplicationWindow,
) {
    let home = glib::home_dir().canonicalize().unwrap();
    assert_eq!(home.parent(), Some(std::path::Path::new("/tmp")));
    assert!(
        home.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("picklede-devices.")
            || home
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("sound-picklede.")
    );
    assert_eq!(env::var_os("XDG_RUNTIME_DIR").unwrap(), home.as_os_str());
    for var in ["XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"] {
        assert!(
            PathBuf::from(env::var_os(var).unwrap())
                .canonicalize()
                .unwrap()
                .starts_with(&home)
        );
    }
    assert_eq!(env::var_os("PATH").unwrap(), home.join("bin").as_os_str());
    assert_eq!(env::var("GSETTINGS_BACKEND").unwrap(), "memory");
    assert_eq!(env::var("GDK_BACKEND").unwrap(), "wayland");
    assert!(env::var_os("DISPLAY").is_none() && config::in_session());
    assert_eq!(env::var("WAYLAND_DISPLAY").unwrap(), "picklede-0");
    assert!(home.join("picklede-0.ctl").exists());
    for var in ["DBUS_SYSTEM_BUS_ADDRESS", "DBUS_SESSION_BUS_ADDRESS"] {
        assert!(
            env::var(var)
                .unwrap()
                .starts_with(&format!("unix:path={}/bus,guid=", home.display()))
        );
    }
    let bus = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).unwrap();
    gtk::init().unwrap();
    let app = gtk::Application::builder()
        .application_id(APP)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let editor = ui::show(
        &app,
        config::query(&["query"]).unwrap(),
        json!({}),
        page,
        "picklede-0",
    );
    let window = editor.window.upgrade().unwrap();
    pump();
    (app, bus, editor, window)
}

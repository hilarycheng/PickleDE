//! Real Settings widgets and notification service on the disposable desktop.
use super::*;

const BUS: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const CENTER: &str = "org.picklede.NotificationCenter";

#[track_caller]
fn until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline {
        pump();
        if ready() {
            return;
        }
    }
    panic!("Screenshot actions did not reach the required state");
}

fn button(parent: &gtk::Widget, text: &str) -> Option<gtk::Button> {
    if let Ok(b) = parent.clone().downcast::<gtk::Button>() {
        if b.label().is_some_and(|label| label == text) {
            return Some(b);
        }
    }
    let mut next = parent.first_child();
    while let Some(widget) = next {
        if let Some(found) = button(&widget, text) {
            return Some(found);
        }
        next = widget.next_sibling();
    }
    None
}

fn dialog_button(text: &str) -> Option<gtk::Button> {
    gtk::Window::list_toplevels()
        .iter()
        .find_map(|w| button(w, text))
}

fn paste(expected: &[u8]) {
    // Read the actual Wayland selection from the focused GTK client.
    // wl-paste needs data-control or its own focused surface; the ordinary
    // Settings client already has keyboard focus in this private compositor.
    let clipboard = gtk::gdk::Display::default().unwrap().clipboard();
    until(|| clipboard.formats().contain_mime_type("image/png"));
    let data = glib::MainContext::default().block_on(async {
        let (input, mime) = clipboard
            .read_future(&["image/png"], glib::Priority::DEFAULT)
            .await
            .unwrap();
        assert_eq!(mime, "image/png");
        let mut bytes = Vec::new();
        while bytes.len() <= 16 << 20 {
            let chunk = input
                .read_bytes_future(32 << 10, glib::Priority::DEFAULT)
                .await
                .unwrap();
            if chunk.is_empty() {
                break;
            }
            bytes.extend_from_slice(&chunk);
        }
        bytes
    });
    assert_eq!(data.len(), expected.len());
    assert!(
        data == expected,
        "Clipboard PNG differs from the selected file"
    );
}

#[test]
#[ignore = "Requires private notification daemon, bus and actual capture"]
fn persistent_screenshot_actions() {
    let (_app, bus, _editor, win) = providers::session("Notifications");
    // A headless test does not click to raise Settings. Use its normal window focus command.
    let mapped = || {
        config::query(&["query"]).ok().and_then(|state| {
            state["windows"]
                .as_array()?
                .iter()
                .find(|w| w["app_id"] == "org.picklede.Preferences" && !w["rect"].is_null())
                .and_then(|w| w["id"].as_u64())
        })
    };
    until(|| mapped().is_some());
    let id_string = mapped().unwrap().to_string();
    config::ctl(&["focus", "window", &id_string]).unwrap();
    until(|| win.is_active());
    let path = glib::home_dir().join("Pictures/Screenshots/PickleDE-20270101-080000-abcdef.png");
    let expected = std::fs::metadata(&path).unwrap().len();
    let original = std::fs::read(&path).unwrap();
    let row_name = format!(
        "saved-capture-{}",
        path.file_name().unwrap().to_str().unwrap()
    );
    let row = || child(win.upcast_ref(), &row_name).unwrap();
    let action = |name: &str| {
        child(&row(), &format!("screenshot-action-{name}"))
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap()
    };
    let args = (
        "PickleDE",
        0u32,
        "camera-photo",
        "Screenshot saved",
        path.file_name().unwrap().to_str().unwrap(),
        vec![
            "default", "Copy", "copy", "Copy", "open", "Open", "markup", "Markup", "folder",
            "Folder",
        ],
        std::collections::BTreeMap::from([
            ("image-path", path.to_str().unwrap().to_variant()),
            ("x-picklede-screenshot", true.to_variant()),
        ]),
        -1i32,
    )
        .to_variant();
    let (id,) = bus
        .call_sync(
            Some(BUS),
            PATH,
            BUS,
            "Notify",
            Some(&args),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            2000,
            gio::Cancellable::NONE,
        )
        .unwrap()
        .get::<(u32,)>()
        .unwrap();
    type Item = (u32, u64, String, String, String, bool, Vec<String>);
    let active = || {
        bus.call_sync(
            Some(BUS),
            PATH,
            CENTER,
            "List",
            None,
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            2000,
            gio::Cancellable::NONE,
        )
        .unwrap()
        .get::<(Vec<Item>,)>()
        .unwrap()
        .0
        .iter()
        .any(|row| row.0 == id)
    };
    until(active);
    until(|| !active());
    assert!(path.is_file(), "Toast expiry must not remove the file");
    find::<gtk::Button>(&win, "saved-screenshot-refresh").emit_clicked();
    until(|| child(win.upcast_ref(), "screenshot-action-copy").is_some());
    for action in ["copy", "open", "markup", "folder", "trash"] {
        assert!(child(win.upcast_ref(), &format!("screenshot-action-{action}")).is_some());
    }
    action("copy").emit_clicked();
    until(|| {
        config::query(&["clipboard"]).is_ok_and(|v| {
            v.as_array().is_some_and(|items| {
                items.first().is_some_and(|entry| {
                    entry["type"] == "image/png" && entry["size"].as_u64() == Some(expected)
                })
            })
        })
    });
    paste(&original);
    until(|| child(win.upcast_ref(), &row_name).is_some());
    // A new, distinct capture must not retarget the earlier file's buttons.
    let second = path.with_file_name("PickleDE-20270101-080001-abcdef.png");
    let capture = std::process::Command::new("picklede")
        .args(["--ctl", "screenshot"])
        .output()
        .unwrap();
    assert!(capture.status.success() && capture.stdout.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_ne!(capture.stdout, original);
    std::fs::write(&second, capture.stdout).unwrap();
    find::<gtk::Button>(&win, "saved-screenshot-refresh").emit_clicked();
    let second_row = format!(
        "saved-capture-{}",
        second.file_name().unwrap().to_str().unwrap()
    );
    until(|| {
        child(win.upcast_ref(), &row_name).is_some()
            && child(win.upcast_ref(), &second_row).is_some()
    });
    child(
        &child(win.upcast_ref(), &second_row).unwrap(),
        "screenshot-action-copy",
    )
    .unwrap()
    .downcast::<gtk::Button>()
    .unwrap()
    .emit_clicked();
    until(|| {
        find::<gtk::Box>(&win, "saved-screenshot-list").is_sensitive()
            && child(win.upcast_ref(), &second_row).is_some()
    });
    paste(&std::fs::read(&second).unwrap());
    action("copy").emit_clicked();
    until(|| {
        find::<gtk::Box>(&win, "saved-screenshot-list").is_sensitive()
            && child(win.upcast_ref(), &row_name).is_some()
    });
    paste(&original);
    until(|| child(win.upcast_ref(), &row_name).is_some());
    assert!(child(&row(), "screenshot-action-open").is_some());
    assert!(child(&row(), "screenshot-action-markup").is_some());
    action("trash").emit_clicked();
    until(|| dialog_button("Cancel").is_some());
    dialog_button("Cancel").unwrap().emit_clicked();
    until(|| find::<gtk::Box>(&win, "saved-screenshot-list").is_sensitive());
    assert!(path.is_file(), "Cancel may not delete the screenshot");
    action("trash").emit_clicked();
    until(|| dialog_button("Move to Trash").is_some());
    dialog_button("Move to Trash").unwrap().emit_clicked();
    until(|| !path.exists());
    until(|| {
        child(win.upcast_ref(), &row_name).is_none()
            && child(win.upcast_ref(), &second_row).is_some()
    });
    assert!(
        second.is_file(),
        "Deleting one capture must not remove the other"
    );
    assert!(
        glib::user_data_dir()
            .join("Trash/files")
            .read_dir()
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| entry
                .file_name()
                .to_string_lossy()
                .contains("PickleDE-20270101-080000-abcdef"))
    );
}

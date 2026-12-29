//! Account-wide systemd lingering is independent of the panel's Apply action.
use crate::{config, services, ui};
use anyhow::{Context, Result, ensure};
use gtk::{gio, glib, prelude::*};
use std::{cell::Cell, rc::Rc};

const LOGIN: services::Service = services::Service {
    name: "org.freedesktop.login1",
    path: "/org/freedesktop/login1",
    interface: "org.freedesktop.login1.Manager",
};

fn uid() -> u32 {
    // Always target this process's own account.
    unsafe { libc::getuid() }
}

async fn status(bus: &gio::DBusConnection) -> Result<bool> {
    let user = bus
        .call_future(
            Some(LOGIN.name),
            LOGIN.path,
            LOGIN.interface,
            "GetUser",
            Some(&(uid(),).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            3000,
        )
        .await?;
    let (path,) = user
        .get::<(glib::variant::ObjectPath,)>()
        .context("Invalid user path.")?;
    let result = bus
        .call_future(
            Some(LOGIN.name),
            &path,
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(&("org.freedesktop.login1.User", "Linger").to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            3000,
        )
        .await?;
    result
        .get::<(glib::Variant,)>()
        .and_then(|(v,)| v.get::<bool>())
        .context("The login manager did not report account lingering.")
}

async fn read_status() -> Option<bool> {
    status(&services::system().await.ok()?).await.ok()
}

async fn change(wanted: bool) -> Result<bool> {
    let bus = services::system().await?;
    if status(&bus).await? != wanted {
        LOGIN
            .request(&bus, "SetUserLinger", &(uid(), wanted, true).to_variant())
            .await?;
    }
    let active = status(&bus).await?;
    ensure!(
        active == wanted,
        "The login manager did not confirm this change."
    );
    Ok(active)
}

fn describe(button: &gtk::Button, text: &gtk::Label, value: Option<bool>) {
    button.set_sensitive(value.is_some());
    button.set_label(if value == Some(true) {
        "Disable…"
    } else {
        "Enable…"
    });
    text.set_label(match value {
        Some(true) => "Account lingering is on. Radio can keep playing after logout if your audio output stays available. Sign in again to change stations or stop.",
        Some(false) => "Account lingering is off. Enable it to keep Radio running after the last logout. It also keeps other user services available.",
        None => "Cannot check account lingering. Playback after logout is unavailable or unverified.",
    });
}

pub(super) fn section(model: &ui::Model, area: &gtk::Box) {
    let button = gtk::Button::with_label("Checking…");
    button.set_widget_name("radio-linger");
    button.set_sensitive(false);
    let row = ui::row(area, "Radio after logout", "", &button);
    let text = ui::label("Checking the login manager…", "muted");
    text.set_max_width_chars(84);
    if let Some(labels) = row.first_child().and_downcast::<gtk::Box>() {
        labels.append(&text);
    } else {
        area.append(&text);
    }
    if !config::in_session() {
        describe(&button, &text, None);
        return;
    }
    let enabled = Rc::new(Cell::new(false));
    let (control, caption, value) = (button.clone(), text.clone(), enabled.clone());
    services::load(area, async move {
        let current = read_status().await;
        value.set(current.unwrap_or(false));
        describe(&control, &caption, current);
    });

    let editor = model.clone();
    button.connect_clicked(move |button| {
        let Some(window) = editor.window.upgrade() else { return };
        if !button.is_sensitive() { return; }
        let wanted = !enabled.get();
        let (question, detail, action) = if wanted {
            ("Enable account lingering?",
             "All your user services can run from boot and after logout. Radio starts only when you select a station. Sound can be heard on the login screen. This change takes effect immediately.",
             "Enable")
        } else {
            ("Disable account lingering?",
             "After the last logout, Radio and other background jobs for this account may stop. This change takes effect immediately.",
             "Disable")
        };
        let dialog = gtk::AlertDialog::builder().message(question).detail(detail)
            .cancel_button(0).default_button(0).build();
        dialog.set_buttons(&["Cancel",action]);
        button.set_sensitive(false);
        let (button, text, enabled, editor) = (button.clone(), text.clone(), enabled.clone(), editor.clone());
        glib::spawn_future_local(async move {
            if matches!(dialog.choose_future(Some(&window)).await, Ok(1)) {
                match change(wanted).await {
                    Ok(now) => {
                        enabled.set(now);
                        editor.note(if now {
                            "Account lingering enabled."
                        } else {
                            "Account lingering disabled."
                        }, false);
                    }
                    Err(error) => {
                        let current = read_status().await;
                        if let Some(now) = current {
                            enabled.set(now);
                        }
                        describe(&button, &text, current);
                        editor.note(&format!("Radio after logout: {error}"), true);
                        return;
                    }
                }
            }
            describe(&button, &text, Some(enabled.get()));
        });
    });
}

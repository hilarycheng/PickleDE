//! Preferences honored by compatible applications and the desktop portals.
use crate::{
    config, shared,
    ui::{self, Model},
};
use gtk::prelude::*;

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Privacy",
        "Apply saves preferences for applications and portals that respect them. Software with direct access can still use a device.",
    );
    const PRIVACY: &str = "org.gnome.desktop.privacy";
    for (key, title, detail) in [
        (
            "disable-camera",
            "Disable camera access",
            "Ask compatible applications to avoid the camera.",
        ),
        (
            "disable-microphone",
            "Disable microphone access",
            "Use Microphones to mute a specific input immediately.",
        ),
        (
            "disable-sound-output",
            "Disable sound output",
            "Use Sound for immediate playback controls.",
        ),
        (
            "remember-recent-files",
            "Remember recent files",
            "Allow compatible applications to remember opened files.",
        ),
        (
            "remember-app-usage",
            "Remember application usage",
            "Allow compatible programs to track usage for suggestions.",
        ),
    ] {
        shared::toggle(ui, area, PRIVACY, key, title, detail);
    }
    for (page, title, detail) in [
        (
            "Power & Lock",
            "Automatic locking",
            "Set the idle and lock delays.",
        ),
        (
            "Clipboard",
            "Clipboard history",
            "Manage history and storage limits.",
        ),
        (
            "Microphones",
            "Input devices",
            "Check the default microphone and mute state.",
        ),
    ] {
        let editor = ui.clone();
        ui::row(
            area,
            title,
            detail,
            &ui::button(page, move || editor.go(page)),
        );
    }
    let editor = ui.clone();
    let review = ui::button("Review permissions", move || editor.go("App Permissions"));
    review.set_widget_name("open-permissions");
    review.set_sensitive(config::in_session());
    ui::row(
        area,
        "Saved portal decisions",
        "Review and reset individual application permissions.",
        &review,
    );
}

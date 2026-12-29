//! The session owns the recorder. This page never starts a background service.
use crate::{config, services, ui};
use gtk::{gio, glib, prelude::*};
use std::{path::PathBuf, time::Duration};

fn directory() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| glib::home_dir().join(".local/state"))
        .join("picklede/gpu-capture")
}

fn describe(state: &str) -> (&'static str, Option<&'static str>) {
    match state {
        "off" => ("Off", None),
        "starting" => ("Checking kernel journal access…", Some("Stop for now")),
        "tracing" => (
            "Watching for faults and resets · Kernel journal and compositor",
            Some("Stop for now"),
        ),
        "journal-only" => (
            "Watching the kernel journal · Compositor trace unavailable or busy",
            Some("Stop for now"),
        ),
        "stopping" => ("Stopping…", None),
        "paused" => ("Stopped until the next sign-in", Some("Resume")),
        "kernel-unavailable" => (
            "Not recording · Cannot read the kernel journal. Access may be restricted or journalctl unavailable.",
            Some("Retry"),
        ),
        "kernel-empty" => (
            "Not recording · No readable kernel entry for this boot after two checks. The journal may be empty or access restricted.",
            Some("Retry"),
        ),
        "kernel-timeout" => (
            "Not recording · The kernel journal check timed out after retrying.",
            Some("Retry"),
        ),
        "busy" => (
            "Another recorder may be using the reports folder.",
            Some("Retry"),
        ),
        "storage-unavailable" => (
            "Cannot save reports. Check that the folder is private, writable and has free space.",
            Some("Retry"),
        ),
        "journal-ended" => (
            "Not recording · The kernel journal stream stopped.",
            Some("Retry"),
        ),
        "failed" => (
            "Recorder stopped unexpectedly or could not start.",
            Some("Retry"),
        ),
        _ => (
            "Recorder status unavailable. Refresh in a PickleDE session.",
            None,
        ),
    }
}

pub fn section(editor: &ui::Model, area: &gtk::Box) {
    let toggle = editor.switch(
        area, "/gpu_recording", "Record GPU resets automatically",
        "Apply once to start at each sign-in. Save AMDGPU fault and reset details locally, including process names and graphics timing. No screen images or uploads.",
        false,
    );
    toggle.set_sensitive(config::in_session());
    if !config::in_session() {
        area.append(&ui::label(
            "Available in a PickleDE login session.",
            "muted",
        ));
        return;
    }

    let line = ui::hbox(10);
    let status = ui::label("Checking recorder…", "muted");
    status.set_widget_name("gpu-recording-status");
    status.set_hexpand(true);
    line.append(&status);
    let action = gtk::Button::new();
    action.set_widget_name("gpu-recording-action");
    action.set_visible(false);
    line.append(&action);
    area.append(&line);

    let path = directory();
    let folder = ui::label(
        &format!("Reports · Up to 8 files · {}", path.display()),
        "muted",
    );
    folder.set_selectable(true);
    folder.set_hexpand(true);
    let files = ui::hbox(10);
    files.append(&folder);
    let model = editor.clone();
    let open = ui::button("Open folder", move || {
        if !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            model.note(
                "The recorder creates a private folder when it starts.",
                true,
            );
            return;
        }
        if let Some(path) = path.to_str() {
            if let Err(err) = config::launch(&["picklede-fm", "--", path]) {
                model.note(&format!("Cannot open reports. {err}"), true);
            }
        } else {
            model.note("Cannot open this folder name.", true);
        }
    });
    open.set_widget_name("gpu-recording-folder");
    files.append(&open);
    area.append(&files);

    let model = editor.clone();
    action.connect_clicked(move |button| {
        let command = if button.label().as_deref() == Some("Stop for now") {
            "stop"
        } else {
            "start"
        };
        button.set_sensitive(false);
        let model = model.clone();
        glib::spawn_future_local(async move {
            let reply = gio::spawn_blocking(move || config::ctl(&["gpu-capture", command])).await;
            model.refresh();
            if !matches!(reply, Ok(Ok(_))) {
                model.note(
                    "Could not update the recorder. Check the saved setting.",
                    true,
                );
            }
        });
    });
    // Query on open, Refresh or Apply. Only startup and shutdown need a short follow-up.
    services::load(area, async move {
        for _ in 0..24 {
            let response = gio::spawn_blocking(|| config::ctl(&["gpu-capture", "status"])).await;
            let state = response.ok().and_then(Result::ok).unwrap_or_default();
            let (message, button) = describe(state.trim());
            status.set_label(message);
            if let Some(label) = button {
                action.set_label(label);
            }
            action.set_visible(button.is_some());
            if !matches!(state.trim(), "starting" | "stopping") {
                break;
            }
            glib::timeout_future(Duration::from_millis(240)).await;
        }
    });
}

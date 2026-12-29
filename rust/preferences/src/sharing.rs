//! Temporary screen-copy access for the configured PickleDE portal backend.
use crate::{
    config,
    ui::{self, Model},
};
use anyhow::{Context, Result, ensure};
use gtk::prelude::*;

fn read() -> Result<(bool, bool)> {
    let state = config::query(&["query"])?;
    ensure!(
        state["locked"] != true,
        "Unlock the session to manage screen sharing."
    );
    let grant = state["sharing"]
        .as_bool()
        .context("Screen sharing status unavailable.")?;
    let backend = state["plugins"]
        .as_array()
        .is_some_and(|plugins| plugins.iter().any(|v| v == "screencast"));
    Ok((grant, backend))
}
fn change(expected: bool) -> Result<()> {
    ensure!(
        config::in_session(),
        "Screen sharing requires a PickleDE login."
    );
    let (enabled, backend) = read()?;
    ensure!(
        enabled == expected,
        "Sharing changed elsewhere. Check the current status."
    );
    ensure!(
        enabled || backend,
        "The screen sharing backend is unavailable."
    );
    config::ctl(&["share", if enabled { "stop" } else { "start" }])?;
    let (now, backend) = read()?;
    ensure!(
        now != enabled && (!now || backend),
        "Check the sharing status. The requested change was not confirmed."
    );
    Ok(())
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Sharing",
        "The configured screencast backend can copy screen frames while permission is enabled. This status indicates permission and cannot confirm an active stream.",
    );
    if !config::in_session() {
        area.append(&ui::label(
            "Screen sharing is unavailable in previews.",
            "muted",
        ));
        return;
    }
    let editor = ui.clone();
    let refresh = ui::button("Refresh", move || editor.refresh());
    refresh.set_widget_name("sharing-refresh");
    area.append(&refresh);
    match read() {
        Ok((enabled, backend)) => {
            let status = ui::label(
                if enabled {
                    "Screen access allowed"
                } else {
                    "Screen access blocked"
                },
                "heading",
            );
            status.set_widget_name("sharing-status");
            area.append(&status);
            let (editor, weak) = (ui.clone(), area.downgrade());
            let toggle = gtk::Button::with_label(if enabled {
                "Stop sharing"
            } else {
                "Allow sharing"
            });
            toggle.set_widget_name("sharing-change");
            toggle.set_sensitive(enabled);
            if !enabled && backend {
                let consent = gtk::CheckButton::with_label(
                    "Allow the configured backend to capture my screen until revoked",
                );
                consent.set_widget_name("sharing-consent");
                let button = toggle.clone();
                consent.connect_toggled(move |b| button.set_sensitive(b.is_active()));
                area.append(&consent);
            }
            toggle.connect_clicked(move |b| {
                if !b.is_sensitive() || weak.upgrade().is_none_or(|a| a.root().is_none()) {
                    return;
                }
                let result = change(enabled);
                editor.refresh();
                match result {
                    Ok(()) => editor.note(
                        if enabled {
                            "Screen permission revoked."
                        } else {
                            "Screen permission enabled. Stop sharing when finished."
                        },
                        false,
                    ),
                    Err(error) => editor.note(&error.to_string(), true),
                }
            });
            area.append(&toggle);
            if !backend {
                area.append(&ui::label("No screencast backend is running. Check the session profile and xdg-desktop-portal-wlr.","muted"));
            }
        }
        Err(error) => area.append(&ui::label(&error.to_string(), "danger")),
    }
    ui::row(
        area,
        "Stop sharing",
        "Use the panel, lock the screen or press Super + Shift + P with the default shortcuts.",
        &ui::label("", "muted"),
    );
    let editor = ui.clone();
    ui::row(
        area,
        "Portal decisions",
        "Review saved permissions separately.",
        &ui::button("App Permissions", move || editor.go("App Permissions")),
    );
    ui.action(area,"Other sharing services","Open the optional system editor for installed providers. Remote desktop hosting is separate.","External editor",&["picklede-tools","system-panel","sharing"]);
}

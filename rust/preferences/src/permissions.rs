//! Inspect a limited set of named portal decisions. Never clear an entire permission table.
use crate::{
    config, services,
    ui::{self, Model},
};
use anyhow::{Context, Result, ensure};
use gtk::{gio, glib, prelude::*};
use std::{collections::BTreeMap, time::Duration};

const STORE: &str = "org.freedesktop.impl.portal.PermissionStore";
const PATH: &str = "/org/freedesktop/impl/portal/PermissionStore";
const KEYS: &[(&str, &str, &str)] = &[
    ("devices", "camera", "Camera"),
    ("devices", "microphone", "Microphone"),
    ("devices", "speakers", "Speakers"),
    ("location", "location", "Location"),
    ("background", "background", "Background"),
    ("notifications", "notification", "Notifications"),
    ("screenshot", "screenshot", "Screenshots"),
    ("wallpaper", "wallpaper", "Wallpaper"),
];
type Grants = BTreeMap<String, Vec<String>>;

#[derive(Clone)]
struct Decision {
    table: &'static str,
    id: &'static str,
    resource: &'static str,
    app: String,
    values: Vec<String>,
}

async fn session() -> Result<gio::DBusConnection> {
    ensure!(
        config::in_session(),
        "Open this page in a PickleDE session."
    );
    let bus = glib::future_with_timeout(
        Duration::from_secs(3),
        gio::bus_get_future(gio::BusType::Session),
    )
    .await
    .context("The session bus timed out.")??;
    bus.set_exit_on_close(false);
    Ok(bus)
}

async fn lookup(bus: &gio::DBusConnection, table: &str, id: &str) -> Result<Grants> {
    let result = bus
        .call_future(
            Some(STORE),
            PATH,
            STORE,
            "Lookup",
            Some(&(table, id).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            2500,
        )
        .await;
    if let Err(error) = &result
        && gio::DBusError::remote_error(error).as_deref()
            == Some("org.freedesktop.portal.Error.NotFound")
    {
        return Ok(Grants::new());
    }
    let (grants, _) = result
        .context("The portal permission store is unavailable. Check xdg-desktop-portal.")?
        .get::<(Grants, glib::Variant)>()
        .context("Unexpected portal permission format.")?;
    Ok(grants)
}

async fn list() -> Result<Vec<Decision>> {
    let bus = session().await?;
    let mut decisions = Vec::new();
    for &(table, id, resource) in KEYS {
        for (app, values) in lookup(&bus, table, id).await? {
            if !app.is_empty() {
                decisions.push(Decision {
                    table,
                    id,
                    resource,
                    app,
                    values,
                });
            }
        }
    }
    decisions.sort_by(|a, b| a.app.cmp(&b.app).then(a.resource.cmp(b.resource)));
    Ok(decisions)
}

impl Decision {
    async fn reset(&self) -> Result<()> {
        let bus = session().await?;
        ensure!(
            lookup(&bus, self.table, self.id).await?.get(&self.app) == Some(&self.values),
            "The permission changed. Refresh before resetting it."
        );
        bus.call_future(
            Some(STORE),
            PATH,
            STORE,
            "DeletePermission",
            Some(&(self.table, self.id, &self.app).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            4000,
        )
        .await
        .context(
            "The permission store denied the request or does not support individual resets.",
        )?;
        ensure!(
            !lookup(&bus, self.table, self.id)
                .await?
                .contains_key(&self.app),
            "The permission reset was not confirmed. Refresh and check."
        );
        Ok(())
    }
}

fn row(ui: &Model, area: &gtk::Box, decision: Decision) {
    let id = format!("{}-{}", decision.id, decision.app);
    let confirm = gtk::CheckButton::with_label("Confirm");
    confirm.set_widget_name(&format!("confirm-{id}"));
    let button = gtk::Button::with_label("Reset");
    button.set_widget_name(&format!("reset-{id}"));
    button.set_sensitive(false);
    let target = button.clone();
    confirm.connect_toggled(move |check| target.set_sensitive(check.is_active()));
    let controls = ui::hbox(6);
    controls.append(&confirm);
    controls.append(&button);
    let value = match decision.values.first().map(String::as_str) {
        Some("yes") => "Allowed",
        Some("no") => "Denied",
        Some("ask") => "Ask",
        Some("NONE") => "No access",
        Some("EXACT") => "Exact location",
        Some("STREET") => "Street",
        Some("CITY") => "City",
        Some("COUNTRY") => "Country",
        _ => "Saved decision",
    };
    ui::row(
        area,
        &decision.app,
        &format!("{}  ·  {value}", decision.resource),
        &controls,
    );
    let (weak, editor) = (area.downgrade(), ui.clone());
    button.connect_clicked(move |b| {
        if !b.is_sensitive() {
            return;
        }
        let Some(area) = weak.upgrade() else { return };
        area.set_sensitive(false);
        let (weak, editor, decision) = (weak.clone(), editor.clone(), decision.clone());
        glib::spawn_future_local(async move {
            let result = decision.reset().await;
            if weak.upgrade().is_some_and(|a| a.root().is_some()) {
                editor.refresh();
                match result {
                    Ok(()) => editor.note(
                        "Permission reset. The portal may ask again on next use.",
                        false,
                    ),
                    Err(error) => editor.note(&error.to_string(), true),
                }
            }
        });
    });
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "App Permissions",
        "Review stored portal decisions. Reset clears only the selected decision immediately, including a previous denial. It cannot end an active stream.",
    );
    let editor = ui.clone();
    ui::row(
        area,
        "Device preferences",
        "Use Privacy for shared camera and microphone settings.",
        &ui::button("Privacy", move || editor.go("Privacy")),
    );
    if !config::in_session() {
        area.append(&ui::label(
            "Saved permissions are unavailable in previews.",
            "muted",
        ));
        return;
    }
    let editor = ui.clone();
    let refresh = ui::button("Refresh", move || editor.refresh());
    refresh.set_widget_name("permissions-refresh");
    area.append(&refresh);
    let status = ui::label("Checking portal decisions…", "muted");
    status.set_widget_name("permissions-status");
    area.append(&status);
    let (weak, editor) = (area.downgrade(), ui.clone());
    services::load(area, async move {
        let result = glib::future_with_timeout(Duration::from_secs(7), list()).await;
        let Some(area) = weak.upgrade().filter(|a| a.root().is_some()) else {
            return;
        };
        match result {
            Ok(Ok(entries)) => {
                status.set_label(if entries.is_empty(){"No saved decisions for the supported categories."}else{"Camera, microphone, speakers, location, background, notifications, screenshots and wallpaper."});
                for item in entries {
                    row(&editor, &area, item);
                }
            }
            Ok(Err(error)) => status.set_label(&error.to_string()),
            Err(_) => status.set_label("The portal store timed out. Refresh to retry."),
        }
    });
}

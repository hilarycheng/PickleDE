//! Display records from colord are informational until the compositor can apply profiles.
use crate::{
    config,
    services::{self, Properties},
    ui::{self, Model},
};
use anyhow::{Context, Result, ensure};
use gtk::{
    gio,
    glib::{self, variant::ObjectPath},
    prelude::*,
};
use std::time::Duration;

const NAME: &str = "org.freedesktop.ColorManager";
const PATH: &str = "/org/freedesktop/ColorManager";
const DEVICE: &str = "org.freedesktop.ColorManager.Device";

fn describe(fields: &Properties) -> Option<String> {
    let string = |name: &str| fields.get(name).and_then(|v| v.str()).unwrap_or("").trim();
    if string("Kind") != "display" {
        return None;
    }
    let model = [string("Vendor"), string("Model")].join(" ");
    let title = if model.trim().is_empty() {
        "Display"
    } else {
        model.trim()
    };
    let title: String = title
        .chars()
        .filter(|c| !c.is_control())
        .take(100)
        .collect();
    let profiles = match fields
        .get("Profiles")
        .and_then(|v| v.get::<Vec<ObjectPath>>())
    {
        Some(paths) => format!("{} registered", paths.len()),
        None => "count unavailable".into(),
    };
    let enabled = match fields.get("Enabled").and_then(|v| v.get::<bool>()) {
        Some(false) => "  ·  disabled in colord",
        Some(true) => "",
        None => "  ·  unknown status",
    };
    Some(format!("{title}  ·  ICC profiles: {profiles}{enabled}"))
}

async fn records() -> Result<String> {
    let bus = services::system().await?;
    let (devices,) = bus.call_future(Some(NAME), PATH, NAME, "GetDevicesByKind",
        Some(&("display",).to_variant()), None, gio::DBusCallFlags::NO_AUTO_START, 2200)
        .await.context("No running color service responded. Install and enable colord to inspect its display records.")?
        .get::<(Vec<ObjectPath>,)>().context("Invalid display list from colord.")?;
    if devices.is_empty() {
        return Ok("No displays registered with colord.".into());
    }
    ensure!(
        devices.len() <= 64,
        "Too many records to show. Use the color profile editor."
    );
    let mut lines = Vec::new();
    for path in devices {
        let result = bus
            .call_future(
                Some(NAME),
                path.as_str(),
                "org.freedesktop.DBus.Properties",
                "GetAll",
                Some(&(DEVICE,).to_variant()),
                None,
                gio::DBusCallFlags::NO_AUTO_START,
                1000,
            )
            .await;
        let description = result
            .ok()
            .and_then(|v| v.get::<(Properties,)>())
            .and_then(|(fields,)| describe(&fields));
        lines.push(
            description.unwrap_or_else(|| {
                "Display record unavailable. Refresh to check for changes.".into()
            }),
        );
    }
    Ok(lines.join("\n"))
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Color & Tablets",
        "PickleDE does not apply ICC profiles to display outputs. A profile listed in colord can still be used by color-aware applications.",
    );
    let status = ui::label("Reading display records…", "muted");
    status.set_widget_name("color-status");
    area.append(&status);
    if config::in_session() {
        let editor = ui.clone();
        let button = ui::button("Refresh", move || editor.refresh());
        button.set_widget_name("color-refresh");
        area.append(&button);
        services::load(area, async move {
            let text = match glib::future_with_timeout(Duration::from_secs(5), records()).await {
                Ok(Ok(records)) => records,
                Ok(Err(error)) => error.to_string(),
                Err(_) => "Color service timed out. Refresh to try again.".into(),
            };
            if status.root().is_some() {
                status.set_label(&text);
            }
        });
    } else {
        status.set_label("Display records are unavailable in previews.");
    }
    ui.action(area,"Profile library","Inspect profiles in an optional external editor. Its settings cannot enable compositor color correction.", "Open editor", &["picklede-tools","system-panel","color"]);
    ui::heading(
        area,
        "Drawing tablets",
        "PickleDE does not support stylus pressure, pad buttons or tablet-to-monitor mapping. A device acting as a mouse may still use ordinary pointer settings.",
    );
    let editor = ui.clone();
    area.append(&ui::button("Mouse & Touchpad", move || {
        editor.go("Mouse & Touchpad")
    }));
    ui.action(area, "Tablet settings", "The optional GNOME editor requires its own tablet service. Its output mapping does not control PickleDE.", "Open editor", &["picklede-tools","system-panel","wacom"]);
}

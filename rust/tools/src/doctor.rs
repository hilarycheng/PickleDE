//! Independent diagnostics with no service activation and a shared deadline.
use super::*;
use std::{collections::BTreeSet, time::Duration};

async fn names(kind: gio::BusType) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    let bus = gio::bus_get_future(kind).await?;
    bus.set_exit_on_close(false);
    for method in ["ListNames", "ListActivatableNames"] {
        let reply = bus
            .call_future(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                method,
                None,
                None,
                gio::DBusCallFlags::NO_AUTO_START,
                2000,
            )
            .await?;
        if let Some((items,)) = reply.get::<(Vec<String>,)>() {
            names.extend(items);
        }
    }
    Ok(names)
}
pub fn panels(panel: &str) -> Result<()> {
    let data: Value = serde_json::from_str(include_str!("../../../session/panels.json"))?;
    let panels = data.as_object().context("Panel manifest")?;
    ensure!(
        panel.is_empty() || panels.contains_key(panel),
        "Unknown settings panel"
    );
    let buses = glib::MainContext::default().block_on(async {
        let query = |kind| async move {
            glib::future_with_timeout(Duration::from_secs(2), names(kind))
                .await
                .map_err(|_| anyhow::anyhow!("D-Bus timeout"))
                .and_then(|r| r)
                .unwrap_or_default()
        };
        let (session, system) =
            futures_util::join!(query(gio::BusType::Session), query(gio::BusType::System));
        [("session", session), ("system", system)]
    });
    let source = gio::SettingsSchemaSource::default();
    for (key, p) in panels {
        if !panel.is_empty() && key != panel {
            continue;
        }
        let mut missing = Vec::new();
        let list = |kind: &str| {
            p[kind]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
        };
        for (kind, names) in &buses {
            for name in list(kind) {
                if !names.contains(name) {
                    missing.push(name.to_owned());
                }
            }
        }
        for cmd in list("commands") {
            if !available(cmd) {
                missing.push(cmd.to_owned());
            }
        }
        for suffix in list("schemas") {
            let schema = format!("org.gnome.{suffix}");
            if source
                .as_ref()
                .and_then(|s| s.lookup(&schema, true))
                .is_none()
            {
                missing.push(schema);
            }
        }
        println!(
            "{}",
            json!({"panel":key,"missing":missing,"providers":p["providers"],"scope":p["scope"].as_str().unwrap_or("")})
        );
    }
    Ok(())
}
pub fn session() -> Result<()> {
    let mut state = env::var("WAYLAND_DISPLAY")
        .ok()
        .filter(|s| s.starts_with("picklede-"))
        .and_then(|_| ctl(&["health"]).ok())
        .unwrap_or_else(|| json!({"services":{}}));
    let mut missing = json!({});
    let mut optional = json!({});
    for (cmd, description) in [
        ("picklede-panel", "Panel"),
        ("picklede-notifications", "Notifications"),
        ("picklede-settings", "Settings bridge"),
        ("picklede-preferences", "Settings"),
        ("picklede-task-manager", "Task Manager"),
        ("picklede-lock", "Screen lock"),
        ("picklede-launcher", "Launcher"),
        ("wpctl", "Audio controls"),
        ("picklede-auth", "Authentication"),
        (
            "/usr/libexec/xdg-desktop-portal-wlr",
            "Screen sharing backend",
        ),
    ] {
        if !available(cmd) {
            missing[cmd.rsplit('/').next().unwrap()] = json!(description);
        }
    }
    if calculator::choose(None, available).is_none() {
        optional["mate-calc"] = json!("Calculator");
    }
    if !available("alacritty")
        && !available("ptyra")
        && !glib::home_dir().join(".local/bin/ptyra").is_file()
    {
        missing["alacritty"] = json!("Terminal");
    }
    if !available("Xwayland") && state["services"]["xwayland"]["status"] != "disabled" {
        missing["Xwayland"] = json!("X11 compatibility");
    }
    for (cmd, description) in [
        ("gnome-control-center", "System control panels"),
        ("playerctl", "Media controls"),
        ("fcitx5", "Input method"),
    ] {
        if !available(cmd) {
            optional[cmd] = json!(description);
        }
    }
    if let Ok(query) = ctl(&["query"]) {
        for k in [
            "renderer",
            "graphics_driver",
            "dmabuf",
            "x11_dri3",
            "backend",
        ] {
            state[k] = query[k].clone();
        }
    }
    state["missing"] = missing;
    state["optional"] = optional;
    println!("{state}");
    Ok(())
}

//! The public login snapshot is independent of the user's desktop.json transaction.
#[allow(dead_code)]
#[path = "../../greeter/src/config.rs"]
mod config;
#[path = "../../greeter/src/sessions.rs"]
mod sessions;
#[allow(dead_code)]
#[path = "../../panel/src/radio/stations.rs"]
mod stations;
use crate::ui::{self, Model};
use anyhow::{Result, ensure};
use gtk::{gio, glib, prelude::*};
use serde_json::json;

// Opt in only this account. Never change login manager lingering or start a player.
async fn bridge(enable: bool) -> Result<()> {
    let manager = crate::services::Service {
        name: "org.freedesktop.systemd1",
        path: "/org/freedesktop/systemd1",
        interface: "org.freedesktop.systemd1.Manager",
    };
    let bus = gio::bus_get_future(gio::BusType::Session).await?;
    let unit = "picklede-radio-bridge.socket";
    if enable {
        manager
            .request(
                &bus,
                "EnableUnitFiles",
                &(vec![unit], false, false).to_variant(),
            )
            .await?;
        manager.request(&bus, "Reload", &().to_variant()).await?;
        manager
            .request(&bus, "StartUnit", &(unit, "replace").to_variant())
            .await?;
    } else {
        manager
            .request(&bus, "StopUnit", &(unit, "replace").to_variant())
            .await?;
        manager
            .request(&bus, "DisableUnitFiles", &(vec![unit], false).to_variant())
            .await?;
    }
    Ok(())
}
async fn publish(data: String) -> Result<()> {
    let child = gio::Subprocess::newv(
        &[
            "/usr/bin/pkexec",
            "--disable-internal-agent",
            "/usr/libexec/picklede/bin/picklede-greeter-config",
        ]
        .map(std::ffi::OsStr::new),
        gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
    )?;
    child.communicate_utf8_future(Some(data)).await?;
    ensure!(
        child.is_successful(),
        "Login settings were not saved. Check administrator authorization."
    );
    Ok(())
}
pub fn page(model: &Model, area: &gtk::Box) {
    if !crate::config::in_session() || model.state.borrow()["backend"] != "direct" {
        return;
    }
    let v = config::load();
    ui::heading(
        area,
        "Login Screen",
        "These settings are public. Save them separately with administrator authorization.",
    );
    let entry = |label: &str, hint: &str, key: &str, max| {
        let e = gtk::Entry::new();
        e.set_max_length(max);
        e.set_text(v[key].as_str().unwrap());
        ui::row(area, label, hint, &e);
        e
    };
    let greeting = entry("Greeting", "Leave blank to hide it.", "greeting", 80);
    ui::heading(
        area,
        "Visible users",
        "Select none for manual login, one for password only, or several for a user list.",
    );
    let accounts = config::accounts();
    #[cfg(test)]
    let accounts = std::env::var("PICKLEDE_TEST_ACCOUNTS")
        .map(|names| names.split(',').map(str::to_owned).collect())
        .unwrap_or(accounts);
    let mut users = Vec::new();
    for name in accounts {
        let check = gtk::CheckButton::with_label(&name);
        check.set_widget_name(&format!("visible-user-{name}"));
        check.set_active(v["visible_users"].as_array().map_or_else(
            || v["account"] == name,
            |names| names.iter().any(|n| n == &name),
        ));
        area.append(&check);
        users.push((name, check));
    }
    let choose = |label: &str, hint: &str, names: &[&str], i: usize| {
        let d = ui::dropdown(names, i);
        ui::row(area, label, hint, &d);
        d
    };
    let index = |list: &[&str], key: &str| list.iter().position(|s| *s == v[key]).unwrap_or(0);
    let clock = choose(
        "Clock",
        "Follow desktop copies the saved panel format when you publish.",
        &[
            "Follow desktop",
            "Date + seconds",
            "Date + minutes",
            "Time only",
            "Hidden",
        ],
        index(&config::CLOCKS, "clock"),
    );
    let sessions = sessions::list(None);
    let session = choose(
        "Default session",
        "Installed, supported desktops only.",
        &sessions.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        sessions
            .iter()
            .position(|s| s.id == v["session"])
            .unwrap_or(0),
    );
    let palette = choose(
        "Palette",
        "Copy your saved desktop colours or keep the public palette.",
        &["Keep current", "Use desktop"],
        0,
    );
    let wall = choose(
        "Wallpaper",
        "Only built-in images are public.",
        &config::WALLS,
        index(&config::WALLS, "wallpaper"),
    );
    let placement = choose(
        "Placement",
        "",
        &config::MODES,
        index(&config::MODES, "placement"),
    );
    let scales = [100, 125, 150, 200];
    let scale = choose(
        "Scale",
        "Controls fit smaller screens automatically.",
        &["100%", "125%", "150%", "200%"],
        scales.iter().position(|n| *n == v["scale"]).unwrap_or(0),
    );
    let toggle = |label: &str, hint: &str, key: &str| {
        let b = gtk::Switch::new();
        b.set_active(v[key] == true);
        ui::row(area, label, hint, &b);
        b
    };
    let motion = toggle(
        "Password animation",
        "Move the password field briefly after an incorrect password.",
        "motion",
    );
    let radio = toggle(
        "Allow Radio before login",
        "Requires the account's radio bridge. This does not enable lingering or autoplay.",
        "radio",
    );
    let names = stations::STATIONS
        .iter()
        .filter_map(|s| s.stream.map(|_| s.name))
        .collect::<Vec<_>>();
    let station = choose(
        "Permitted station",
        "",
        &names,
        v["station"].as_u64().unwrap() as usize,
    );
    let volume = gtk::SpinButton::with_range(0., 100., 5.);
    volume.set_value(v["volume"].as_f64().unwrap());
    ui::row(area, "Radio volume (%)", "", &volume);
    let model = model.clone();
    let save = ui::button("Save Login Screen…", move || {
        let mut cfg = v.clone();
        cfg["greeting"] = json!(greeting.text().trim());
        cfg["account"] = json!("");
        cfg["visible_users"] = json!(
            users
                .iter()
                .filter(|(_, check)| check.is_active())
                .map(|(name, _)| name)
                .collect::<Vec<_>>()
        );
        cfg["clock"] = json!(config::CLOCKS[clock.selected() as usize]);
        cfg["panel"] = model
            .saved
            .borrow()
            .pointer("/panel/clock_format")
            .cloned()
            .unwrap_or(json!("long"));
        if let Some(s) = sessions.get(session.selected() as usize) {
            cfg["session"] = json!(s.id)
        }
        if palette.selected() == 1 {
            cfg["colors"] = json!(crate::theme::selected(
                &model.saved.borrow(),
                crate::appearance::light()
            ))
        }
        cfg["wallpaper"] = json!(config::WALLS[wall.selected() as usize]);
        cfg["placement"] = json!(config::MODES[placement.selected() as usize]);
        cfg["scale"] = json!(scales[scale.selected() as usize]);
        cfg["motion"] = json!(motion.is_active());
        cfg["radio"] = json!(radio.is_active());
        cfg["station"] = json!(station.selected());
        cfg["volume"] = json!(volume.value_as_int());
        cfg["owner"] = json!(unsafe { libc::getuid() });
        if !config::valid(&cfg) {
            model.note("Check your username and login settings.", true);
            return;
        }
        let update = cfg["radio"] == true || (v["radio"] == true && cfg["owner"] == v["owner"]);
        let model = model.clone();
        glib::spawn_future_local(async move {
            match publish(cfg.to_string()).await {
                Ok(()) => {
                    if update && bridge(cfg["radio"] == true).await.is_err() {
                        model.note(
                            "Login settings saved. The Radio bridge could not be updated.",
                            true,
                        );
                    } else {
                        model.note("Saved for the next login screen.", false)
                    }
                }
                Err(e) => model.note(&e.to_string(), true),
            }
        });
    });
    area.append(&save);
}

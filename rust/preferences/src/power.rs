//! Battery and profile services are queried only when Power is opened.
use crate::{
    config,
    services::{self, Properties, Service},
    shared,
    ui::{self, Model},
};
use anyhow::{Context, Result, ensure};
use gtk::{gio, glib, prelude::*};

const BATTERY: Service = Service {
    name: "org.freedesktop.UPower",
    path: "/org/freedesktop/UPower/devices/DisplayDevice",
    interface: "org.freedesktop.UPower.Device",
};
const PROFILES: [Service; 2] = [
    Service {
        name: "org.freedesktop.UPower.PowerProfiles",
        path: "/org/freedesktop/UPower/PowerProfiles",
        interface: "org.freedesktop.UPower.PowerProfiles",
    },
    Service {
        name: "net.hadess.PowerProfiles",
        path: "/net/hadess/PowerProfiles",
        interface: "net.hadess.PowerProfiles",
    },
];

fn battery(props: &Properties) -> String {
    if props.get("IsPresent").and_then(|p| p.get::<bool>()) == Some(false) {
        return "No battery reported.".into();
    }
    let Some(percent) = props
        .get("Percentage")
        .and_then(|p| p.get::<f64>())
        .filter(|p| (0.0..=100.).contains(p))
    else {
        return "Battery level unavailable.".into();
    };
    let state = match props.get("State").and_then(|p| p.get::<u32>()) {
        Some(1) => "Charging",
        Some(2) => "Discharging",
        Some(3) => "Empty",
        Some(4) => "Fully charged",
        Some(5) => "Waiting to charge",
        Some(6) => "Waiting to discharge",
        _ => "Battery",
    };
    format!("{state}   ·   {percent:.0}%")
}

#[derive(Debug, PartialEq)]
struct Profiles {
    current: String,
    choices: Vec<String>,
}

fn profile_list(props: &Properties) -> Option<Profiles> {
    let current = props.get("ActiveProfile")?.str()?.to_owned();
    let list = props.get("Profiles")?.get::<Vec<Properties>>()?;
    let mut choices = Vec::new();
    for item in list {
        if let Some(key @ ("power-saver" | "balanced" | "performance")) =
            item.get("Profile").and_then(|v| v.str())
            && !choices.iter().any(|id| id == key)
        {
            choices.push(key.to_owned());
        }
    }
    choices
        .contains(&current)
        .then_some(Profiles { current, choices })
}

async fn change(
    bus: &gio::DBusConnection,
    service: Service,
    before: &Profiles,
    choice: &str,
) -> Result<()> {
    ensure!(
        profile_list(&service.read(bus).await?).as_ref() == Some(before),
        "Profiles changed. Refresh and try again."
    );
    service
        .set(bus, "ActiveProfile", choice.to_variant())
        .await?;
    let after = profile_list(&service.read(bus).await?)
        .context("Refresh to check the active power profile.")?;
    ensure!(
        after.current == choice,
        "The profile is not active. Check power management and refresh."
    );
    Ok(())
}

fn controls(
    ui: &Model,
    area: &gtk::Box,
    bus: gio::DBusConnection,
    service: Service,
    profiles: Profiles,
) {
    let labels = profiles
        .choices
        .iter()
        .map(|key| match key.as_str() {
            "power-saver" => "Power saver",
            "balanced" => "Balanced",
            _ => "Performance",
        })
        .collect::<Vec<_>>();
    let index = profiles
        .choices
        .iter()
        .position(|id| *id == profiles.current)
        .unwrap();
    let menu = ui::dropdown(&labels, index);
    menu.set_widget_name("power-profile");
    menu.update_property(&[gtk::accessible::Property::Label("Power profile")]);
    let set = gtk::Button::with_label("Use now");
    set.set_widget_name("power-use");
    set.set_sensitive(false);
    let action = set.downgrade();
    menu.connect_selected_notify(move |m| {
        if let Some(button) = action.upgrade() {
            button.set_sensitive(m.selected() as usize != index);
        }
    });
    let row = ui::hbox(6);
    row.append(&menu);
    row.append(&set);
    ui::row(
        area,
        "Power profile",
        "Use now changes the system profile immediately.",
        &row,
    );
    let editor = ui.clone();
    let profiles = std::rc::Rc::new(profiles);
    set.connect_clicked(move |button| {
        let Some(choice) = profiles.choices.get(menu.selected() as usize).cloned() else {
            return;
        };
        button.set_sensitive(false);
        menu.set_sensitive(false);
        let weak = button.downgrade();
        let editor = editor.clone();
        let profiles = profiles.clone();
        let bus = bus.clone();
        glib::spawn_future_local(async move {
            let result = change(&bus, service, &profiles, &choice).await;
            if weak.upgrade().is_some_and(|b| b.root().is_some()) {
                editor.refresh();
                match result {
                    Ok(()) => editor.note("Power profile updated.", false),
                    Err(e) => editor.note(&e.to_string(), true),
                }
            }
        });
    });
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Power & Lock",
        "Apply saves idle and lock settings. Turning off automatic locking does not disable manual locking.",
    );
    shared::number(
        ui,
        area,
        "org.gnome.desktop.session",
        "idle-delay",
        "Idle timeout",
        "Seconds before becoming idle. Zero disables automatic locking.",
        (0, u32::MAX, 30),
    );
    shared::toggle(
        ui,
        area,
        "org.gnome.desktop.screensaver",
        "lock-enabled",
        "Automatic screen lock",
        "Lock after the idle timeout and additional delay.",
    );
    shared::number(
        ui,
        area,
        "org.gnome.desktop.screensaver",
        "lock-delay",
        "Additional delay",
        "Seconds after becoming idle. Zero locks immediately when idle.",
        (0, u32::MAX, 5),
    );
    if !config::in_session() {
        area.append(&ui::label(
            "Battery and system power profiles are unavailable in a preview.",
            "muted",
        ));
        return;
    }
    let editor = ui.clone();
    let refresh = ui::button("Refresh", move || editor.refresh());
    refresh.set_widget_name("power-refresh");
    let level = ui::label("Checking battery…", "muted");
    level.set_widget_name("power-battery");
    ui::row(
        area,
        "Battery and power profiles",
        "Refresh for current readings. This page does not poll.",
        &refresh,
    );
    area.append(&level);
    let box_ = ui::vbox(6);
    area.append(&box_);
    let editor = ui.clone();
    services::load(area, async move {
        let Ok(bus) = services::system().await else {
            level.set_label("Power services need the system bus.");
            return;
        };
        let text = BATTERY
            .read(&bus)
            .await
            .map(|p| battery(&p))
            .unwrap_or_else(|_| "Battery unavailable. Check UPower.".to_owned());
        level.set_label(&text);
        for service in PROFILES {
            if let Ok(props) = service.read(&bus).await
                && let Some(list) = profile_list(&props)
            {
                controls(&editor, &box_, bus, service, list);
                return;
            }
        }
        box_.append(&ui::label(
            "No supported profiles. Check power-profiles-daemon.",
            "muted",
        ));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn battery_and_profile_absence_is_explicit() {
        let mut props = Properties::from([("IsPresent".into(), false.to_variant())]);
        assert!(battery(&props).contains("No battery"));
        props.insert("IsPresent".into(), true.to_variant());
        props.insert("Percentage".into(), f64::NAN.to_variant());
        assert!(battery(&props).contains("unavailable"));
        props.insert("Percentage".into(), 89_f64.to_variant());
        props.insert("State".into(), 2u32.to_variant());
        assert_eq!(battery(&props), "Discharging   ·   89%");
        assert!(profile_list(&props).is_none());
        props.insert("ActiveProfile".into(), "other".to_variant());
        props.insert(
            "Profiles".into(),
            vec![Properties::from([(
                "Profile".into(),
                "unknown".to_variant(),
            )])]
            .to_variant(),
        );
        assert!(profile_list(&props).is_none());
    }
}

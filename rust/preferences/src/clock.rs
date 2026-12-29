//! System summary and timedated actions are available independently of a shell.
use crate::{
    config,
    services::{self, Properties, Service},
    ui::{self, Model},
};
use anyhow::{Context, Result, ensure};
use gtk::{gio, glib, prelude::*};
use std::rc::Rc;

const CLOCK: Service = Service {
    name: "org.freedesktop.timedate1",
    path: "/org/freedesktop/timedate1",
    interface: "org.freedesktop.timedate1",
};
const HOST: Service = Service {
    name: "org.freedesktop.hostname1",
    path: "/org/freedesktop/hostname1",
    interface: "org.freedesktop.hostname1",
};

fn refresh(ui: &Model, name: &str) -> gtk::Button {
    let editor = ui.clone();
    let button = ui::button("Refresh", move || editor.refresh());
    button.set_widget_name(name);
    button
}

pub fn about(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "System",
        "About this desktop and its Wayland session.",
    );
    let state = ui.state.borrow();
    let renderer = state["renderer"].as_str().unwrap_or("unknown");
    let backend = state["backend"].as_str().unwrap_or("unknown");
    let version = env!("CARGO_PKG_VERSION");
    let summary = format!(
        "PickleDE {version}   ·   {backend}   ·   {renderer}   ·   {}",
        std::env::consts::ARCH
    );
    ui::row(area, "Desktop", &summary, &refresh(ui, "system-refresh"));
    let info = ui::label(
        &glib::os_info("PRETTY_NAME").unwrap_or_else(|| "Linux".into()),
        "heading",
    );
    info.set_widget_name("system-os");
    area.append(&info);
    if config::in_session() {
        let host = ui::label("Checking system information…", "muted");
        host.set_widget_name("system-host");
        area.append(&host);
        services::load(area, async move {
            let props = match services::system().await {
                Ok(bus) => HOST.read(&bus).await.unwrap_or_default(),
                Err(_) => Properties::default(),
            };
            let read = |key: &str| {
                props
                    .get(key)
                    .and_then(|v| v.str())
                    .filter(|v| !v.is_empty())
            };
            let name = read("PrettyHostname")
                .or_else(|| read("Hostname"))
                .unwrap_or("Unavailable");
            let kernel = read("KernelRelease").unwrap_or("Unavailable");
            let model = read("HardwareModel").unwrap_or("Unavailable");
            host.set_label(&format!(
                "Computer   ·   {name}\nModel   ·   {model}\nKernel   ·   {kernel}"
            ));
        });
    }
    crate::recording::section(ui, area);
    let speeds = ui::label("Checking fan speeds…", "muted");
    speeds.set_widget_name("system-fans");
    speeds.set_selectable(true);
    area.append(&ui::label("Fan speeds", "heading"));
    area.append(&speeds);
    services::load(area, async move {
        let readings = gio::spawn_blocking(crate::fans::current)
            .await
            .unwrap_or_else(|_| "Fan readings unavailable".into());
        speeds.set_label(&readings);
    });
    for (page, detail) in [
        ("Date & Time", "Network time, time zone and manual time."),
        (
            "Session health",
            "Check graphics, services and recovery options.",
        ),
    ] {
        let editor = ui.clone();
        ui::row(
            area,
            page,
            detail,
            &ui::button("Open", move || editor.go(page)),
        );
    }
}

fn zones() -> Vec<String> {
    let mut list = vec!["UTC".to_owned()];
    if let Ok(text) = std::fs::read_to_string("/usr/share/zoneinfo/zone.tab") {
        for line in text.lines().filter(|s| !s.starts_with('#')) {
            if let Some(zone) = line.split('\t').nth(2)
                && !zone.is_empty()
                && !zone.starts_with('/')
                && !zone.contains("..")
                && zone
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"/_+-".contains(&c))
            {
                list.push(zone.to_owned());
            }
        }
    }
    list.sort_unstable();
    list.dedup();
    list
}

#[derive(Clone, PartialEq)]
struct Clock {
    zone: String,
    network: bool,
    can_network: bool,
}

fn snapshot(props: &Properties) -> Option<Clock> {
    Some(Clock {
        zone: props.get("Timezone")?.str()?.to_owned(),
        network: props.get("NTP")?.get()?,
        can_network: props.get("CanNTP").and_then(|v| v.get()).unwrap_or(false),
    })
}

const FORMAT: &str = "%Y-%m-%d %H:%M:%S";
fn micros(text: &str, zone: &glib::TimeZone) -> Result<i64> {
    let value =
        glib::DateTime::from_iso8601(text, Some(zone)).context("Enter a valid date and time.")?;
    ensure!(
        value.to_timezone(zone)?.format(FORMAT)?.as_str() == text && value.to_unix() > 0,
        "Use a valid local date and time after 1970 in YYYY-MM-DD HH:MM:SS format."
    );
    value
        .to_unix()
        .checked_mul(1_000_000)
        .context("Date out of range")
}

enum Change {
    Ntp(bool),
    Zone(String),
    Time(i64),
}

async fn change(bus: &gio::DBusConnection, before: &Clock, action: Change) -> Result<()> {
    ensure!(
        snapshot(&CLOCK.read(bus).await?).as_ref() == Some(before),
        "Clock settings changed elsewhere. Refresh and try again."
    );
    let (name, args) = match &action {
        Change::Ntp(on) => {
            ensure!(before.can_network, "Network time is unavailable.");
            ("SetNTP", (*on, true).to_variant())
        }
        Change::Zone(zone) => {
            ensure!(zones().contains(zone), "Unknown time zone.");
            ("SetTimezone", (zone.as_str(), true).to_variant())
        }
        Change::Time(value) => {
            ensure!(
                !before.network,
                "Disable network time before setting the clock."
            );
            ("SetTime", (*value, false, true).to_variant())
        }
    };
    CLOCK.request(bus, name, &args).await?;
    let props = CLOCK.read(bus).await?;
    let after = snapshot(&props).context("Refresh to check the clock.")?;
    let accepted = match action {
        Change::Ntp(on) => after.network == on,
        Change::Zone(zone) => after.zone == zone,
        Change::Time(value) => props
            .get("TimeUSec")
            .and_then(|v| v.get::<u64>())
            .is_some_and(|t| t.abs_diff(value as u64) < 10_000_000),
    };
    ensure!(
        accepted,
        "The clock service did not confirm the change. Refresh and check again."
    );
    Ok(())
}

fn controls(
    ui: &Model,
    area: &gtk::Box,
    bus: gio::DBusConnection,
    props: Properties,
    clock: Clock,
) {
    let clock = Rc::new(clock);
    let run = {
        let area = area.downgrade();
        let ui = ui.clone();
        let clock = clock.clone();
        Rc::new(move |action| {
            let Some(parent) = area.upgrade() else { return };
            if !parent.is_sensitive() {
                return;
            }
            parent.set_sensitive(false);
            let (bus, clock, ui, weak) = (bus.clone(), clock.clone(), ui.clone(), area.clone());
            glib::spawn_future_local(async move {
                let result = change(&bus, &clock, action).await;
                if weak.upgrade().is_some_and(|p| p.root().is_some()) {
                    ui.refresh();
                    match result {
                        Ok(()) => ui.note("Clock settings updated.", false),
                        Err(e) => ui.note(&format!("{e:#}"), true),
                    }
                }
            });
        })
    };
    let ntp = clock.network;
    let request = run.clone();
    let toggle = ui::button(if ntp { "Turn off" } else { "Turn on" }, move || {
        request(Change::Ntp(!ntp))
    });
    toggle.set_widget_name("time-ntp");
    toggle.set_sensitive(clock.can_network);
    ui::row(
        area,
        "Automatic time",
        if !clock.can_network {
            "Network time is unavailable."
        } else if ntp {
            "Network time enabled."
        } else {
            "Network time disabled."
        },
        &toggle,
    );

    let mut ids = zones();
    let listed = ids.contains(&clock.zone);
    if !listed {
        ids.push(clock.zone.clone());
    }
    let current = ids.iter().position(|s| *s == clock.zone).unwrap();
    let menu = ui::dropdown(&ids.iter().map(String::as_str).collect::<Vec<_>>(), current);
    menu.set_widget_name("time-zone");
    menu.update_property(&[gtk::accessible::Property::Label("Time zone")]);
    let row = ui::hbox(5);
    row.append(&menu);
    let request = run.clone();
    let pick = menu.clone();
    let zone = ui::button("Set zone", move || {
        if let Some(zone) = ids.get(pick.selected() as usize) {
            request(Change::Zone(zone.clone()));
        }
    });
    zone.set_widget_name("time-set-zone");
    zone.set_sensitive(false);
    let weak = zone.downgrade();
    menu.connect_selected_notify(move |m| {
        if let Some(b) = weak.upgrade() {
            b.set_sensitive(m.selected() as usize != current);
        }
    });
    row.append(&zone);
    ui::row(area, "Time zone", &clock.zone, &row);
    if !listed {
        area.append(&ui::label(
            "Select a time zone from the installed list to edit local time.",
            "muted",
        ));
        return;
    }
    let tz = glib::TimeZone::new(Some(&clock.zone));
    let now = props
        .get("TimeUSec")
        .and_then(|v| v.get::<u64>())
        .and_then(|us| glib::DateTime::from_unix_utc((us / 1_000_000) as i64).ok());
    let Some(text) = now
        .and_then(|t| t.to_timezone(&tz).ok())
        .and_then(|t| t.format(FORMAT).ok())
    else {
        return;
    };
    let input = gtk::Entry::builder()
        .text(text.as_str())
        .width_chars(20)
        .build();
    input.set_widget_name("time-local");
    input.update_property(&[gtk::accessible::Property::Label("Local date and time")]);
    input.set_sensitive(!ntp);
    let row = ui::hbox(5);
    row.append(&input);
    let edit = input.clone();
    let editor = ui.clone();
    let set = ui::button("Set time", move || match micros(&edit.text(), &tz) {
        Ok(value) => run(Change::Time(value)),
        Err(error) => editor.note(&error.to_string(), true),
    });
    set.set_widget_name("time-set-local");
    set.set_sensitive(false);
    let weak = set.downgrade();
    input.connect_changed(move |field| {
        if let Some(b) = weak.upgrade() {
            b.set_sensitive(!ntp && field.text() != text);
        }
    });
    row.append(&set);
    ui::row(
        area,
        "Local date and time",
        "YYYY-MM-DD HH:MM:SS in the active time zone.",
        &row,
    );
}

pub fn time(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Date & Time",
        "Actions here change the system clock immediately and can require authorization. Refresh to update the reading.",
    );
    if !config::in_session() {
        area.append(&ui::label(
            "Clock changes are unavailable in a preview.",
            "muted",
        ));
        return;
    }
    let body = ui::vbox(6);
    let status = ui::label("Checking the system clock…", "muted");
    status.set_widget_name("time-status");
    area.append(&refresh(ui, "time-refresh"));
    area.append(&status);
    area.append(&body);
    let editor = ui.clone();
    services::load(area, async move {
        if let Ok(bus) = services::system().await
            && let Ok(props) = CLOCK.read(&bus).await
            && let Some(clock) = snapshot(&props)
        {
            status.set_visible(false);
            controls(&editor, &body, bus, props, clock);
        } else {
            status.set_label(
                "Clock service unavailable. Check systemd-timedated and the system bus.",
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_ambiguous_input_formats_and_nonexistent_wall_times() {
        let utc = glib::TimeZone::utc();
        assert!(micros("2025-02-29 12:30:00", &utc).is_err());
        assert!(micros("2026-08-30 12:30:00+0900", &utc).is_err());
        assert_eq!(
            micros("2026-01-01 00:00:00", &utc).unwrap(),
            1767225600000000
        );
        let local = glib::TimeZone::new(Some("America/New_York"));
        assert!(micros("2026-03-08 02:30:00", &local).is_err());
        assert!(zones().contains(&"Asia/Hong_Kong".to_owned()));
    }
}

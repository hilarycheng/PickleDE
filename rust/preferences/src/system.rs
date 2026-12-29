//! On-demand device information. Preview sessions never contact the host system bus.
use crate::{
    config, connections, services,
    ui::{self, Model},
};
use gtk::{glib, prelude::*};
use std::{collections::BTreeMap, path::Path, process::Command};

type Device = BTreeMap<String, String>;

fn network_devices(text: &str) -> Vec<Device> {
    let mut devices = Vec::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if key == "GENERAL.DEVICE" {
            devices.push(BTreeMap::from([("name".to_string(), value.to_owned())]));
            continue;
        }
        if value.is_empty() || value == "--" {
            continue;
        }
        let field = match key.split('[').next().unwrap_or_default() {
            "GENERAL.TYPE" => "type",
            "GENERAL.NM-MANAGED" => "managed",
            "GENERAL.DBUS-PATH" => "device",
            "GENERAL.HWADDR" => "address",
            "GENERAL.STATE" => "state",
            "GENERAL.CONNECTION" => "Profile",
            "IP4.ADDRESS" | "IP6.ADDRESS" => "IP",
            "IP4.GATEWAY" | "IP6.GATEWAY" => "Gateway",
            "IP4.DNS" | "IP6.DNS" => "DNS",
            _ => continue,
        };
        if let Some(dev) = devices.last_mut() {
            let cell = dev.entry(field.into()).or_default();
            if !cell.is_empty() {
                cell.push_str(", ");
            }
            cell.push_str(value);
        }
    }
    devices.retain(|d| d["name"] != "lo" && d.get("type").is_none_or(|v| v != "loopback"));
    devices
}

fn device_cards(ui: &Model, cards: &gtk::Box, snapshot: Vec<Device>) {
    if snapshot.is_empty() {
        cards.append(&ui::label("No network devices found.", "muted"));
    }
    for dev in snapshot {
        let card = ui::vbox(6);
        card.add_css_class("card");
        let line = ui::hbox(8);
        let kind = match dev.get("type").map(String::as_str) {
            Some("ethernet") => "Ethernet",
            Some("wifi") => "Wi-Fi",
            Some(kind) => kind,
            None => "Device",
        };
        let name = ui::label(&format!("{kind}  ·  {}", dev["name"]), "heading");
        name.set_hexpand(true);
        line.append(&name);
        let state = dev.get("state").map_or("Unknown", String::as_str);
        let detail = state
            .split_once(" (")
            .map_or(state, |(_, desc)| desc.trim_end_matches(')'));
        line.append(&ui::label(detail, "accent"));
        card.append(&line);
        for label in ["Profile", "IP", "Gateway", "DNS"] {
            if let Some(value) = dev.get(label) {
                let field = ui::label(&format!("{label}    {value}"), "muted");
                field.set_selectable(true);
                card.append(&field);
            }
        }
        if kind == "Ethernet" && config::in_session() {
            if dev.get("managed").is_some_and(|s| s == "yes") {
                crate::wired::form(
                    ui,
                    &card,
                    &dev["name"],
                    dev.get("device").map_or("", String::as_str),
                    dev.get("address").map_or("", String::as_str),
                );
            } else {
                card.append(&ui::label(
                    "NetworkManager must manage this device to add a wired profile.",
                    "muted",
                ));
            }
        }
        cards.append(&card);
    }
}

pub fn network(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Network",
        "Manage saved connections through NetworkManager. Switching a profile can interrupt network access.",
    );
    let editor = ui.clone();
    let wireless = ui::button("Wi-Fi", move || editor.go("Wi-Fi"));
    wireless.set_widget_name("open-wifi");
    ui::row(
        area,
        "Available Wi-Fi",
        "Find a network and connect temporarily.",
        &wireless,
    );
    let editor = ui.clone();
    let addresses = ui::button("IP & DNS", move || editor.go("IP & DNS"));
    addresses.set_widget_name("open-ip");
    ui::row(
        area,
        "Address settings",
        "Edit a saved connection without reconnecting.",
        &addresses,
    );
    let editor = ui.clone();
    let proxy = ui::button("Proxy", move || editor.go("Proxy"));
    proxy.set_widget_name("open-proxy");
    ui::row(
        area,
        "Desktop proxy",
        "Configure applications that use shared proxy settings.",
        &proxy,
    );
    let editor = ui.clone();
    let tunnels = ui::button("VPN & Mobile", move || editor.go("VPN & Mobile"));
    tunnels.set_widget_name("open-tunnels");
    ui::row(
        area,
        "VPN and mobile data",
        "Import a trusted OpenVPN profile or create a carrier profile.",
        &tunnels,
    );
    connections::controls(ui, area, connections::Service::Network);
    if !config::preview() {
        area.append(&ui::label("Network devices", "heading"));
        let cards = ui::vbox(6);
        area.append(&cards);
        let editor = ui.clone();
        services::load(area, async move {
            let fields = "GENERAL.DEVICE,GENERAL.TYPE,GENERAL.NM-MANAGED,GENERAL.DBUS-PATH,GENERAL.HWADDR,GENERAL.STATE,GENERAL.CONNECTION,IP4.ADDRESS,IP4.GATEWAY,IP4.DNS,IP6.ADDRESS,IP6.GATEWAY,IP6.DNS";
            let result = connections::nmcli(
                &[
                    "-t",
                    "-e",
                    "no",
                    "-m",
                    "multiline",
                    "-f",
                    fields,
                    "device",
                    "show",
                ],
                3,
            )
            .await;
            if cards.root().is_none() {
                return;
            }
            match result {
                Ok(text) => device_cards(&editor, &cards, network_devices(&text)),
                Err(error) => cards.append(&ui::label(&error.to_string(), "danger")),
            }
        });
    }
    area.append(&ui::label("External tools", "heading"));
    ui.action(
        area,
        "Wired network",
        "Edit Ethernet, IP, DNS and proxy settings in the system editor.",
        "Network",
        &["picklede-tools", "system-panel", "network"],
    );
    ui.action(
        area,
        "Wi-Fi",
        "Choose an access point or join a new network in the system editor.",
        "Wi-Fi",
        &["picklede-tools", "system-panel", "wifi"],
    );
    ui.action(
        area,
        "Connections and VPN",
        "Edit saved connections or add a VPN profile.",
        "Edit connections",
        &["nm-connection-editor"],
    );
}

pub fn bluetooth(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Bluetooth",
        "Manage paired devices through BlueZ. Disconnecting a keyboard or mouse can interrupt input.",
    );
    let editor = ui.clone();
    let button = ui::button("Bluetooth Devices", move || editor.go("Bluetooth Devices"));
    button.set_widget_name("open-pairing");
    ui::row(
        area,
        "Adapters and devices",
        "Scan, pair a nearby device or remove a pairing.",
        &button,
    );
    connections::controls(ui, area, connections::Service::Bluetooth);
    area.append(&ui::label("External tools", "heading"));
    ui.action(
        area,
        "Bluetooth settings",
        "Pair a device, forget it or manage adapters in the system editor.",
        "Open Bluetooth",
        &["picklede-tools", "system-panel", "bluetooth"],
    );
}

fn profile(folder: &Path) -> (String, String) {
    let file = |name: &str| {
        let f = glib::KeyFile::new();
        if let Ok(Some(bytes)) = config::regular(&folder.join(name))
            && let Ok(text) = String::from_utf8(bytes)
        {
            let _ = f.load_from_data(&text, glib::KeyFileFlags::NONE);
        }
        f
    };
    let profile = file("profile");
    let group = profile
        .string("GroupOrder", "0")
        .unwrap_or_else(|_| "Default".into());
    let method = profile
        .groups()
        .iter()
        .find(|key| {
            key.starts_with("Groups/")
                && key.matches('/').count() == 1
                && profile.string(key, "Name").ok().as_ref() == Some(&group)
        })
        .and_then(|key| profile.string(key, "DefaultIM").ok());
    let name = match method.as_deref() {
        Some("cangjie3") => "Cangjie 3",
        Some("cangjie") => "Cangjie",
        Some("pinyin") => "Pinyin",
        Some(other) if !other.is_empty() => other,
        _ => "Fcitx5 default",
    };
    let key = file("config")
        .string("Hotkey/TriggerKeys", "0")
        .unwrap_or_else(|_| "Control+space".into());
    (
        name.into(),
        key.replace("Control+", "Ctrl+").replace("space", "Space"),
    )
}

pub fn input(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Input method",
        "Choose a typing service and keep your existing dictionaries.",
    );
    let (name, shortcut) = profile(&glib::user_config_dir().join("fcitx5"));
    let managed = ui.state.borrow()["managed_input_method"] == true;
    let detail = if !managed {
        "Your session profile manages this setting."
    } else if glib::find_program_in_path("fcitx5").is_none() {
        "Install Fcitx5 for Chinese input."
    } else {
        "Automatic follows your existing Fcitx5 profile. Off stops the PickleDE input service."
    };
    let mode = ui.choice(
        area,
        "/input_method",
        "Input service",
        detail,
        &[("auto", "Automatic"), ("fcitx5", "Fcitx5"), ("off", "Off")],
    );
    mode.set_widget_name("input-method-mode");
    mode.set_sensitive(managed);
    ui.action(
        area,
        "Chinese input",
        &format!("{name}  ·  {shortcut}  ·  Your Fcitx5 profile"),
        "Configure",
        &["fcitx5-configtool"],
    );
    let editor = ui.clone();
    let keyboard = ui::button("Keyboard", move || editor.go("Keyboard"));
    keyboard.set_widget_name("edit-keyboard");
    ui::row(
        area,
        "Keyboard layouts",
        "Choose a layout and adjust key repeat.",
        &keyboard,
    );
    let entry = gtk::Entry::builder()
        .placeholder_text("Test typing here. This text is never saved.")
        .build();
    entry.set_widget_name("input-method-test");
    area.append(&entry);
}

pub fn sound(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Sound",
        "Control the system output, volume and application playback.",
    );
    crate::sound::controls(ui, area);
    let editor = ui.clone();
    let profiles = ui::button("Audio Profiles", move || editor.go("Audio Profiles"));
    profiles.set_widget_name("open-profiles");
    ui::row(
        area,
        "Sound cards",
        "Choose a different input and output profile.",
        &profiles,
    );
    let editor = ui.clone();
    let button = ui::button("Microphones", move || editor.go("Microphones"));
    button.set_widget_name("open-microphones");
    ui::row(
        area,
        "Input devices",
        "Set the default microphone, input volume and mute state.",
        &button,
    );
    ui.switch(
        area,
        "/follow_output",
        "Follow system output for all apps",
        "Move playback when the output changes here or in GNOME, or when the device reconnects. Keep app volumes and microphone settings.",
        false,
    )
    .set_widget_name("follow-output");
    ui.choose(
        area,
        "/panel/volume_step",
        "Volume step",
        "Amount per volume key press and panel scroll.",
        5.into(),
        [1, 2, 5, 10]
            .into_iter()
            .map(|n| (n.into(), format!("{n}%")))
            .collect(),
    );
    ui.action(
        area,
        "More sound settings",
        "Manage input devices and advanced playback options in the external sound panel.",
        "Open panel",
        &["picklede-tools", "system-panel", "sound"],
    );
    let keys = ui::button(
        "Edit keys",
        glib::clone!(
            #[strong]
            ui,
            move || ui.go("Shortcuts")
        ),
    );
    ui::row(
        area,
        "Volume shortcuts",
        "Customize Volume Up, Volume Down and Mute.",
        &keys,
    );
}

fn service_name(key: &str) -> &str {
    match key {
        "bar" => "Panel",
        "notifications" => "Notifications",
        "settings" => "Settings bridge",
        "xwayland" => "XWayland",
        "authentication" => "Authentication",
        "rfkill" => "Airplane mode",
        "screencast" => "Screen sharing",
        "input-method" => "Input method",
        other => other,
    }
}

fn missing(name: &str) -> bool {
    let path = match name {
        "gsd-rfkill" => "/usr/libexec/gsd-rfkill",
        "xdg-desktop-portal-wlr" => "/usr/libexec/xdg-desktop-portal-wlr",
        "polkit-mate-authentication-agent-1" => "/usr/libexec/polkit-mate-authentication-agent-1",
        "polkit-gnome-authentication-agent-1" => {
            "/usr/lib/policykit-1-gnome/polkit-gnome-authentication-agent-1"
        }
        other => other,
    };
    glib::find_program_in_path(config::program(path)).is_none()
}

pub fn health(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Session health",
        "Check graphics, running services and missing system tools.",
    );
    let query = config::query(&["query"]).unwrap_or_default();
    let gpu = match query["renderer"].as_str() {
        Some("gles") => "GPU · OpenGL ES",
        Some("pixman") => "CPU · Pixman",
        _ => "Unavailable",
    };
    let driver = query["graphics_driver"]
        .as_str()
        .unwrap_or("Software renderer");
    let dri = match query["x11_dri3"].as_bool() {
        Some(true) => "  ·  X11 DRI3 enabled",
        Some(false) => "  ·  X11 acceleration unavailable",
        None => "  ·  X11 inactive",
    };
    let note = format!(
        "{gpu}  ·  {driver}{}{dri}",
        if query["dmabuf"] == true {
            "  ·  DMA-BUF"
        } else {
            ""
        }
    );
    let refresh = ui::button(
        "Refresh",
        glib::clone!(
            #[strong]
            ui,
            move || ui.refresh()
        ),
    );
    refresh.set_widget_name("health-refresh");
    ui::row(area, "Active renderer", &note, &refresh);
    let data = config::query(&["health"]).unwrap_or_default();
    let Some(services) = data["services"].as_object() else {
        area.append(&ui::label(
            "Session unavailable. Refresh after unlocking PickleDE.",
            "danger",
        ));
        return;
    };
    let active = services
        .values()
        .filter(|v| v["status"] == "running")
        .count();
    let enabled = services
        .values()
        .filter(|v| v["status"] != "disabled")
        .count();
    let count = ui::label(
        &format!("{active} of {enabled} services running"),
        "heading",
    );
    count.set_widget_name("health-summary");
    area.append(&count);
    for (key, item) in services {
        let status = item["status"].as_str().unwrap_or("unknown");
        let absent = status != "running"
            && status != "disabled"
            && item["binary"].as_str().is_some_and(missing);
        let detail = if absent {
            format!("Missing {}", item["binary"].as_str().unwrap_or_default())
        } else if status == "failed"
            && key == "authentication"
            && item["binary"] == "picklede-auth"
            && !Command::new(config::prefix().join("bin/picklede-auth"))
                .arg("--check")
                .output()
                .is_ok_and(|probe| probe.status.success())
        {
            "Check the libpolkit-agent-1 and libpolkit-gobject-1 runtime libraries.".into()
        } else if key == "xwayland" && status == "failed" {
            "Retry restores X11. Reopen disconnected apps.".into()
        } else if status == "waiting" {
            format!(
                "Automatic retry {} of {} pending",
                item["attempts"].as_u64().unwrap_or(0) + 1,
                data["max_retries"]
            )
        } else {
            item["reason"].as_str().unwrap_or_default().to_owned()
        };
        let action = ui::hbox(8);
        let tag = ui::label(
            if absent { "Missing" } else { status },
            if status == "running" {
                "accent"
            } else {
                "muted"
            },
        );
        tag.set_widget_name(&format!("health-{key}"));
        action.append(&tag);
        for (field, label, cmd) in [
            ("can_restart", "Restart", "restart"),
            ("can_retry", "Retry", "retry"),
        ] {
            if !absent && item[field] == true {
                let key = key.to_owned();
                let button = ui::button(
                    label,
                    glib::clone!(
                        #[strong]
                        ui,
                        #[strong]
                        key,
                        move || {
                            match config::ctl(&[cmd, &key]) {
                                Ok(_) => {
                                    ui.note("Updating service status…", false);
                                    let ui = ui.clone();
                                    glib::timeout_add_local_once(
                                        std::time::Duration::from_millis(450),
                                        move || ui.refresh(),
                                    );
                                }
                                Err(e) => ui.report(Err(e)),
                            }
                        }
                    ),
                );
                button.set_widget_name(&format!("health-{cmd}-{key}"));
                action.append(&button);
            }
        }
        let row = ui::row(area, service_name(key), &detail, &action);
        row.add_css_class("compact");
    }
    let tools = [
        "picklede-tools",
        "picklede-launcher",
        "picklede-auth",
        "picklede-terminal",
        "picklede-panel",
        "picklede-notifications",
        "picklede-lock",
        "picklede-task-manager",
        "picklede-settings",
        "wpctl",
        "Xwayland",
        "notify-send",
        "gnome-control-center",
    ];
    let missing: Vec<_> = tools.into_iter().filter(|&k| missing(k)).collect();
    let tools = ui::label(
        &if missing.is_empty() {
            "Desktop tools are available.".into()
        } else {
            format!("Missing tools  ·  {}", missing.join(", "))
        },
        "muted",
    );
    tools.set_widget_name("health-tools");
    area.append(&tools);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_networkmanager_without_assuming_device_names() {
        let rows = network_devices(
            "GENERAL.DEVICE:lo\nGENERAL.TYPE:loopback\nGENERAL.DEVICE:wlp0s1\nGENERAL.TYPE:wifi\nIP6.ADDRESS[1]:fe80::1/64\nIP4.DNS[1]:8.8.8.8\nIP4.DNS[2]:1.1.1.1\nGENERAL.DEVICE:enp0s8\nGENERAL.TYPE:ethernet\nGENERAL.NM-MANAGED:yes\nGENERAL.DBUS-PATH:/org/freedesktop/NetworkManager/Devices/4\nGENERAL.HWADDR:02:00:00:00:00:19",
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1]["name"], "enp0s8");
        assert_eq!(rows[1]["managed"], "yes");
        assert_eq!(
            rows[1]["device"],
            "/org/freedesktop/NetworkManager/Devices/4"
        );
        assert_eq!(rows[1]["address"], "02:00:00:00:00:19");
        assert_eq!(rows[0]["IP"], "fe80::1/64");
        assert_eq!(rows[0]["DNS"], "8.8.8.8, 1.1.1.1");
    }
    #[test]
    fn read_user_chinese_input_method_and_toggle() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("profile"),
            "[Groups/0]\nName=Default\nDefaultIM=cangjie3",
        )
        .unwrap();
        assert_eq!(
            profile(dir.path()),
            ("Cangjie 3".into(), "Ctrl+Space".into())
        );
    }
}

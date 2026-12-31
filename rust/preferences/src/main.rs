mod accessibility;
mod addresses;
mod appearance;
#[path = "../../calculator.rs"]
mod calculator;
mod cards;
mod clock;
mod config;
mod connections;
mod defaults;
mod displays;
#[path = "../../fans.rs"]
mod fans;
mod hardware;
#[cfg(test)]
mod headless;
mod keyboard;
#[path = "../../locale.rs"]
mod locale;
mod login_screen;
mod microphones;
mod notification_center;
mod online;
mod pages;
mod pairing;
mod panel;
mod peripherals;
mod permissions;
mod power;
mod printers;
mod privacy;
mod proxy;
mod recording;
mod region;
mod search;
mod services;
mod shared;
mod sharing;
mod shortcuts;
mod sound;
mod startup;
mod system;
mod theme;
mod tunnels;
mod ui;
mod users;
mod welcome;
mod wired;
mod wireless;
mod workspaces;

use anyhow::{Context, Result, bail, ensure};
use gtk::{gio, glib, prelude::*};
use serde_json::Value;
use std::{env, fs::OpenOptions, os::unix::fs::OpenOptionsExt, path::PathBuf};

const APP: &str = "org.picklede.Preferences";
const GUIDE: &str = "org.picklede.Welcome";
const OBJECT: &str = "/org/picklede/Preferences";
const LINKS: &[(&str, &str, &str)] = &[
    ("--layout", "ShowLayout", "Layout"),
    ("--desktop", "ShowDesktop", "Desktop"),
    ("--wallpaper", "ShowWallpaper", "Wallpaper"),
    ("--gtk", "ShowGtk", "GTK & GNOME"),
    ("--applets", "ShowApplets", "Applets"),
    ("--notifications", "ShowNotifications", "Notifications"),
    ("--clipboard", "ShowClipboard", "Clipboard"),
    ("--theme", "ShowThemes", "Themes"),
    ("--startup-apps", "ShowStartupApps", "Startup apps"),
    ("--shortcuts", "ShowShortcuts", "Shortcuts"),
    ("--network", "ShowNetwork", "Network"),
    ("--bluetooth", "ShowBluetooth", "Bluetooth"),
    ("--sound", "ShowSound", "Sound"),
    ("--input-method", "ShowInputMethod", "Input Method"),
    ("--mouse", "ShowMouse", "Mouse & Touchpad"),
    ("--keyboard", "ShowKeyboard", "Keyboard"),
    ("--displays", "ShowDisplays", "Displays"),
    ("--power", "ShowPower", "Power & Lock"),
    ("--system", "ShowSystem", "System"),
    ("--color", "ShowColor", "Color & Tablets"),
    ("--search", "ShowSearch", "Search"),
    ("--online-accounts", "ShowOnlineAccounts", "Online Accounts"),
    ("--sharing", "ShowSharing", "Sharing"),
    ("--accessibility", "ShowAccessibility", "Accessibility"),
    ("--privacy", "ShowPrivacy", "Privacy"),
    ("--permissions", "ShowPermissions", "App Permissions"),
    ("--users", "ShowUsers", "Users"),
    ("--region", "ShowRegion", "Region & Language"),
    ("--printers", "ShowPrinters", "Printers"),
    ("--audio-profiles", "ShowAudioProfiles", "Audio Profiles"),
    ("--microphones", "ShowMicrophones", "Microphones"),
    ("--pairing", "ShowPairing", "Bluetooth Devices"),
    ("--tunnels", "ShowTunnels", "VPN & Mobile"),
    ("--proxy", "ShowProxy", "Proxy"),
    ("--addresses", "ShowAddresses", "IP & DNS"),
    ("--wifi", "ShowWifi", "Wi-Fi"),
    ("--defaults", "ShowDefaults", "Default Apps"),
    ("--datetime", "ShowDateTime", "Date & Time"),
    ("--login-screen", "ShowLoginScreen", "Login Screen"),
    ("--panel", "ShowPanel", "Panel"),
    ("--health", "ShowHealth", "Session health"),
];

#[cfg(test)]
#[test]
fn panel_inventory_names_real_settings_pages() {
    let panels: serde_json::Value =
        serde_json::from_str(include_str!("../../../session/panels.json")).unwrap();
    let mut inventory = panels.as_object().unwrap().clone();
    let guide = include_str!("../../../docs/panels.md");
    for line in guide.lines().filter(|s| s.starts_with("| `")) {
        let mut columns = line.split('|').skip(1).map(str::trim);
        let id = columns.next().unwrap().trim_matches('`');
        assert!(
            inventory.remove(id).is_some(),
            "Duplicate or unknown panel: {id}"
        );
        for name in columns.next().unwrap().split(", ") {
            assert!(
                ui::SECTIONS.iter().any(|(page, _)| *page == name),
                "Missing native page for {id}: {name}"
            );
        }
        assert!(!columns.next().unwrap().is_empty());
    }
    assert!(
        inventory.is_empty(),
        "Unmapped panels: {:?}",
        inventory.keys()
    );
    let mut pages = std::collections::HashSet::new();
    for (name, _) in ui::SECTIONS {
        assert!(pages.insert(*name), "Duplicate page: {name}");
    }
    let mut flags = std::collections::HashSet::new();
    let mut signals = std::collections::HashSet::new();
    for (flag, signal, name) in LINKS {
        assert!(flags.insert(*flag), "Duplicate Settings option: {flag}");
        assert!(
            signals.insert(*signal),
            "Duplicate navigation signal: {signal}"
        );
        assert!(pages.remove(name), "Unknown or repeated page for {flag}");
    }
    assert!(pages.is_empty(), "Pages without a direct link: {pages:?}");
}

fn focus(state: &Value, id: &str, display: &str, args: &str) -> Result<bool> {
    let Some(target) = state["windows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|w| {
            w["x11"] != true
                && w["app_id"] == id
                && (id == GUIDE || w["title"] == "PickleDE Settings")
        })
        .min_by_key(|w| w["workspace"] != state["active"])
    else {
        return Ok(false);
    };
    let number = target["id"]
        .as_u64()
        .context("Invalid window ID")?
        .to_string();
    if let Err(error) = config::ctl(&["focus", "window", &number]) {
        if error.to_string().contains("unknown window") {
            return Ok(false);
        }
        return Err(error);
    }
    if let Some((_, signal, _)) = LINKS.iter().find(|(arg, ..)| args == *arg) {
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
        bus.emit_signal(None, OBJECT, APP, signal, Some(&(display,).to_variant()))?;
        bus.flush_sync(gio::Cancellable::NONE)?;
    }
    Ok(true)
}

fn run() -> Result<()> {
    let arg = env::args().nth(1).unwrap_or_default();
    let auto = arg == "--welcome-login";
    let marker = config::root().join("welcome-v1");
    let guide = match arg.as_str() {
        "--startup" | "--autostart" => return startup::run(),
        "--welcome" | "--welcome-login" => true,
        "" | "--new-window" => false,
        flag if LINKS.iter().any(|(name, ..)| flag == *name) => false,
        "--help" => {
            println!(
                "picklede-preferences [{} | --new-window | --welcome | --welcome-login | --startup]",
                LINKS
                    .iter()
                    .map(|(flag, ..)| *flag)
                    .collect::<Vec<_>>()
                    .join(" | ")
            );
            return Ok(());
        }
        _ => bail!("Unknown option {arg}"),
    };
    if auto && (!config::in_session() || marker.exists()) {
        return Ok(());
    }
    let id = if guide { GUIDE } else { APP };
    let display = env::var("WAYLAND_DISPLAY").unwrap_or_default();
    let runtime = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap_or_default());
    ensure!(
        !display.is_empty() && !display.contains('/') && runtime.is_absolute(),
        "Open Settings inside PickleDE"
    );
    let kind = if guide { "welcome" } else { "preferences" };
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(runtime.join(format!("{display}.{kind}.lock")))?;
    ensure!(lock.metadata()?.is_file(), "Invalid Settings lock");
    let opening = match lock.try_lock() {
        Ok(()) => false,
        Err(std::fs::TryLockError::WouldBlock) => true,
        Err(e) => return Err(e.into()),
    };
    let state = config::query(&["query"])?;
    if state["locked"] == true {
        return Ok(());
    }
    if arg != "--new-window"
        && (focus(&state, id, &display, &arg)? || opening || (auto && marker.exists()))
    {
        return Ok(());
    }
    let opts = config::read()?;
    let app = gtk::Application::builder()
        .application_id(id)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.connect_activate(move |app| {
        if guide {
            welcome::show(app, &opts, auto);
        } else {
            let target = LINKS
                .iter()
                .find(|(name, ..)| arg == *name)
                .map_or("Layout", |&(_, _, page)| page);
            ui::show(app, state.clone(), opts.clone(), target, &display);
        }
    });
    let result = app.run_with_args(&["picklede-preferences"]);
    ensure!(
        result == glib::ExitCode::SUCCESS,
        "GTK session closed unexpectedly"
    );
    Ok(())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("picklede-preferences: {e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

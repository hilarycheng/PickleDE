//! Start only explicitly selected applications, once per login.
use crate::{
    config,
    ui::{self, Model},
};
use anyhow::Result;
use gtk::{gio, glib, prelude::*};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    time::{Duration, Instant},
};

const APPLETS: &[(&str, &str, &str, &[&str])] = &[
    (
        "network",
        "NetworkManager",
        "Network and VPN connections",
        &["nm-applet", "--indicator"],
    ),
    (
        "bluetooth",
        "Blueman",
        "Bluetooth devices",
        &["blueman-applet"],
    ),
    (
        "volume",
        "Volume",
        "Audio mixer in the tray",
        &["pasystray"],
    ),
    (
        "storage",
        "Removable drives",
        "Tray icon only, without automatic mounting",
        &["udiskie", "--tray", "--no-automount"],
    ),
];

fn apps() -> BTreeMap<String, gio::AppInfo> {
    gio::AppInfo::all()
        .into_iter()
        .filter_map(|app| {
            let id = app.id()?;
            // D-Bus activated apps may have no Exec key. GAppInfo.executable is not nullable in Rust.
            let command = app
                .commandline()
                .and_then(|line| glib::shell_parse_argv(line).ok());
            let name = command
                .as_ref()
                .and_then(|argv| argv.first())
                .and_then(|p| std::path::Path::new(p).file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("");
            (app.should_show()
                && id.ends_with(".desktop")
                && !id.contains('/')
                && name != "picklede-preferences"
                && !APPLETS.iter().any(|row| row.3[0] == name))
            .then(|| (id.to_string(), app))
        })
        .collect()
}

fn wait_for_tray() {
    let wait = glib::MainLoop::new(None, false);
    let watcher = gio::bus_watch_name(
        gio::BusType::Session,
        "org.kde.StatusNotifierWatcher",
        gio::BusNameWatcherFlags::NONE,
        glib::clone!(
            #[strong]
            wait,
            move |_, _, _| wait.quit()
        ),
        |_, _| {},
    );
    let deadline = glib::timeout_source_new(
        Duration::from_secs(3),
        None,
        glib::Priority::DEFAULT,
        glib::clone!(
            #[strong]
            wait,
            move || {
                wait.quit();
                glib::ControlFlow::Break
            }
        ),
    );
    deadline.attach(None);
    wait.run();
    deadline.destroy();
    gio::bus_unwatch_name(watcher);
}

fn chosen(opts: &Value) -> Vec<String> {
    let mut ids = HashSet::new();
    config::strings(&opts["applet_apps"])
        .into_iter()
        .chain(config::strings(&opts["applications"]))
        .filter(|app| ids.insert(app.clone()))
        .collect()
}

pub fn run() -> Result<()> {
    if !config::in_session() {
        return Ok(());
    }
    let opts = config::read()?;
    let programs = chosen(&opts);
    let applets = config::strings(&opts["applets"]);
    if programs.is_empty() && applets.is_empty() {
        return Ok(());
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let ctx = gio::AppLaunchContext::new();
    let state = loop {
        let snapshot = config::query(&["query"])?;
        if snapshot["locked"] == true {
            return Ok(());
        }
        if let Some(display) = snapshot["x11_display"].as_str() {
            ctx.setenv("DISPLAY", display);
            break snapshot;
        }
        if snapshot["xwayland"] != true || Instant::now() >= deadline {
            break snapshot;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    if (!applets.is_empty() || !config::strings(&opts["applet_apps"]).is_empty())
        && config::strings(&state["plugins"])
            .iter()
            .any(|p| p == "bar")
        && !config::strings(&state["hidden_modules"])
            .iter()
            .any(|p| p == "tray")
    {
        wait_for_tray();
        if config::query(&["query"])?["locked"] == true {
            return Ok(());
        }
    }
    for &(key, _, _, args) in APPLETS {
        if applets.iter().any(|id| key == id) {
            let command = [&["exec"][..], args].concat();
            if let Err(e) = config::ctl(&command) {
                eprintln!("Cannot start {key}: {e}");
            }
        }
    }
    if !programs.is_empty() {
        let available = apps();
        for key in programs {
            if let Some(app) = available.get(&key)
                && let Err(e) = app.launch(&[], Some(&ctx))
            {
                eprintln!("Cannot start {key}: {e}");
            }
        }
    }
    Ok(())
}

pub fn page(ui: &Model, area: &gtk::Box, tray: bool) {
    let (key, limit) = if tray {
        ("applet_apps", 32)
    } else {
        ("applications", 64)
    };
    if tray {
        ui::heading(
            area,
            "Tray applets",
            "Only the applets you choose start at the next login.",
        );
        if config::strings(&ui.draft.borrow()["hidden_modules"])
            .iter()
            .any(|v| v == "tray")
        {
            let show = ui::button(
                "Show tray",
                glib::clone!(
                    #[strong]
                    ui,
                    move || {
                        config::toggle(&mut ui.draft.borrow_mut()["hidden_modules"], "tray", false);
                        ui.refresh();
                    }
                ),
            );
            ui::row(
                area,
                "System tray hidden",
                "Enable the tray to see applet icons on the panel.",
                &show,
            );
        }
        for &(id, title, desc, args) in APPLETS {
            let active = config::strings(&ui.draft.borrow()["applets"])
                .iter()
                .any(|k| k == id);
            let available = glib::find_program_in_path(args[0]).is_some();
            let toggle = gtk::Switch::builder()
                .active(active)
                .sensitive(active || available)
                .build();
            toggle.connect_active_notify(glib::clone!(
                #[strong]
                ui,
                move |w| {
                    config::toggle(&mut ui.draft.borrow_mut()["applets"], id, w.is_active());
                }
            ));
            let detail = if available {
                desc.into()
            } else {
                format!("{desc}. Missing {}.", args[0])
            };
            ui::row(area, title, &detail, &toggle);
        }
        area.append(&ui::label("Additional tray applications", "heading"));
        area.append(&ui::label(
            "Choose apps that provide a tray icon. Duplicate login entries start only once.",
            "muted",
        ));
    } else {
        ui::heading(
            area,
            "Startup apps",
            "Start selected applications once at login. Choose Apply to save this list.",
        );
    }
    let picked = config::strings(&ui.draft.borrow()[key]);
    let summary = ui::hbox(8);
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Find an installed app")
        .hexpand(true)
        .build();
    let count = ui::label(&format!("{} of {limit}", picked.len()), "muted");
    summary.append(&search);
    summary.append(&count);
    area.append(&summary);
    let list = ui::vbox(4);
    area.append(&list);
    let mut choices = apps()
        .into_iter()
        .map(|(id, app)| (id, app.display_name().to_string(), app.icon()))
        .collect::<Vec<_>>();
    for key in &picked {
        if !choices.iter().any(|x| &x.0 == key) {
            choices.push((key.clone(), "Unavailable app".to_owned(), None));
        }
    }
    choices.sort_by_cached_key(|(id, title, _)| (!picked.contains(id), title.to_lowercase()));
    let mut entries = Vec::new();
    for (id, title, symbol) in choices {
        let line = ui::hbox(10);
        line.add_css_class("compact");
        let icon = symbol
            .as_ref()
            .map(gtk::Image::from_gicon)
            .unwrap_or_else(|| gtk::Image::from_icon_name("application-x-executable-symbolic"));
        icon.set_pixel_size(22);
        line.append(&icon);
        let check = gtk::CheckButton::builder()
            .label(&title)
            .active(picked.contains(&id))
            .hexpand(true)
            .build();
        check.set_widget_name(&id);
        check.set_tooltip_text(Some(&id));
        line.append(&check);
        list.append(&line);
        entries.push((line, format!("{id} {title}").to_lowercase()));
        check.connect_toggled(glib::clone!(
            #[strong]
            ui,
            #[weak]
            count,
            move |w| {
                let mut draft = ui.draft.borrow_mut();
                let mut next = draft[key].clone();
                config::toggle(&mut next, &id, w.is_active());
                let n = next.as_array().unwrap().len();
                if n > limit {
                    drop(draft);
                    w.set_active(false);
                    ui.note(&format!("Select up to {limit} applications."), true);
                    return;
                }
                draft[key] = next;
                count.set_label(&format!("{n} of {limit}"));
            }
        ));
    }
    let none = ui::label("No matching applications.", "muted");
    none.set_visible(entries.is_empty());
    area.append(&none);
    search.connect_search_changed(move |entry| {
        let q = entry.text().to_lowercase();
        let mut visible = false;
        for (line, name) in &entries {
            let found = name.contains(&q);
            line.set_visible(found);
            visible |= found;
        }
        none.set_visible(!visible);
    });
}

#[test]
fn launch_each_selected_application_once() {
    assert_eq!(
        chosen(
            &serde_json::json!({"applications":["app.desktop","audio.desktop"],"applet_apps":["audio.desktop"]})
        ),
        ["audio.desktop", "app.desktop"]
    );
}

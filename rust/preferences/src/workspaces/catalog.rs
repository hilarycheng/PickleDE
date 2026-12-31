//! The UI uses display names. Saved keys remain independent of translated names and executable paths.
use super::{Model, valid_id};
use gtk::{gio, glib, prelude::*};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Clone)]
pub struct App {
    pub key: String,
    pub name: String,
    pub icon: gio::Icon,
}

fn game_key(id: &str) -> Option<String> {
    let n = id.parse::<u32>().ok()?;
    (n > 0).then(|| format!("steam_app_{n}"))
}

fn game_shortcut(app: &gio::AppInfo) -> Option<String> {
    let desktop = app.downcast_ref::<gio::DesktopAppInfo>()?;
    let exec = desktop.string("Exec")?;
    let args = glib::shell_parse_argv(exec.as_str()).ok()?;
    for arg in &args {
        let Some(value) = arg.to_str() else { continue };
        if let Some(id) = value
            .strip_prefix("steam://rungameid/")
            .or_else(|| value.strip_prefix("steam://run/"))
        {
            return game_key(id.split('/').next()?);
        }
    }
    args.windows(2)
        .find(|a| a[0] == "-applaunch")
        .and_then(|a| game_key(a[1].to_str()?))
}

// Steam stores quoted key/value pairs in libraryfolders.vdf and appmanifest_*.acf.
fn fields(path: &Path) -> Vec<(String, String)> {
    let Ok(Some(data)) = crate::config::regular(path) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&data)
        .lines()
        .filter_map(|line| {
            let (key, rest) = line.trim_start().strip_prefix('"')?.split_once('"')?;
            if !matches!(key, "path" | "appid" | "name" | "StateFlags" | "installdir") {
                return None;
            }
            let value = rest.trim().strip_prefix('"')?.strip_suffix('"')?;
            Some((
                key.to_owned(),
                value.replace(r#"\""#, "\"").replace(r"\\", "\\"),
            ))
        })
        .collect()
}

fn libraries() -> BTreeSet<PathBuf> {
    let home = glib::home_dir();
    let mut dirs = BTreeSet::new();
    for base in [
        glib::user_data_dir().join("Steam"),
        home.join(".local/share/Steam"),
        home.join(".steam/steam"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
        home.join("snap/steam/common/.local/share/Steam"),
    ] {
        let Ok(root) = base.join("steamapps").canonicalize() else {
            continue;
        };
        if !dirs.insert(root.clone()) {
            continue;
        }
        for (_, path) in fields(&root.join("libraryfolders.vdf"))
            .into_iter()
            .filter(|(k, _)| k == "path")
            .take(64)
        {
            if Path::new(&path).is_absolute() {
                dirs.insert(Path::new(&path).join("steamapps"));
            }
        }
    }
    dirs
}

fn games(apps: &mut BTreeMap<String, App>) {
    for dir in libraries() {
        let Ok(files) = dir.read_dir() else { continue };
        for file in files.flatten() {
            let filename = file.file_name();
            let Some(id) = filename
                .to_str()
                .and_then(|f| f.strip_prefix("appmanifest_")?.strip_suffix(".acf"))
            else {
                continue;
            };
            let Some(key) = game_key(id) else { continue };
            if apps.contains_key(&key) {
                continue;
            }
            let manifest = fields(&file.path()).into_iter().collect::<BTreeMap<_, _>>();
            let Some(name) = manifest.get("name").filter(|v| !v.trim().is_empty()) else {
                continue;
            };
            if manifest.get("appid").map(String::as_str) != Some(id)
                || !manifest
                    .get("StateFlags")
                    .and_then(|v| v.parse::<u32>().ok())
                    .is_some_and(|n| n & 4 != 0)
                || !manifest.get("installdir").is_some_and(|folder| {
                    !folder.is_empty()
                        && !folder.contains('/')
                        && dir.join("common").join(folder).is_dir()
                })
            {
                continue;
            }
            let icon = gio::ThemedIcon::new(&key);
            icon.append_name("applications-games-symbolic");
            apps.insert(
                key.clone(),
                App {
                    key,
                    name: name.clone(),
                    icon: icon.upcast(),
                },
            );
        }
    }
}

pub fn entries(model: &Model) -> Vec<App> {
    let mut apps = BTreeMap::new();
    for app in gio::AppInfo::all().into_iter().filter(|a| a.should_show()) {
        let Some(id) = app.id().filter(|id| valid_id(id)) else {
            continue;
        };
        let key = game_shortcut(&app).unwrap_or_else(|| id.to_string());
        apps.insert(
            key.clone(),
            App {
                key,
                name: app.display_name().to_string(),
                icon: app.icon().unwrap_or_else(|| {
                    gio::ThemedIcon::new("application-x-executable-symbolic").upcast()
                }),
            },
        );
    }
    games(&mut apps);
    for window in model.state.borrow()["windows"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let Some(id) = window["app_id"].as_str().filter(|id| valid_id(id)) else {
            continue;
        };
        if apps.contains_key(&format!("{id}.desktop")) {
            continue;
        }
        apps.entry(id.into()).or_insert_with(|| App {
            key: id.into(),
            name: id.into(),
            icon: gio::ThemedIcon::new("application-x-executable-symbolic").upcast(),
        });
    }
    let mut counts = BTreeMap::new();
    for app in apps.values() {
        *counts.entry(app.name.clone()).or_insert(0) += 1;
    }
    let mut items: Vec<_> = apps.into_values().collect();
    for app in &mut items {
        if counts[&app.name] > 1 {
            app.name = format!("{} ({})", app.name, app.key);
        }
    }
    let rules = model.get(super::KEY, serde_json::Value::Null);
    items.sort_by_cached_key(|app| (rules.get(&app.key).is_none(), app.name.to_lowercase()));
    items
}

pub fn picker(items: &[App]) -> gtk::DropDown {
    let mut names = vec!["Choose an application…"];
    names.extend(items.iter().map(|a| a.name.as_str()));
    let menu = super::ui::dropdown(&names, 0);
    menu.set_enable_search(true);
    menu.set_hexpand(true);
    menu.set_widget_name("workspace-open");
    let icons: BTreeMap<_, _> = items
        .iter()
        .map(|a| (a.name.clone(), a.icon.clone()))
        .collect();
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_bind(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let Some(value) = item.item().and_downcast::<gtk::StringObject>() else {
            return;
        };
        let row = super::ui::hbox(8);
        if let Some(icon) = icons.get(value.string().as_str()) {
            row.append(&gtk::Image::from_gicon(icon));
        }
        let label = gtk::Label::new(Some(&value.string()));
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_max_width_chars(36);
        label.set_tooltip_text(Some(&value.string()));
        row.append(&label);
        item.set_child(Some(&row));
    });
    menu.set_factory(Some(&factory));
    menu
}

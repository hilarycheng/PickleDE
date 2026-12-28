//! Shared GTK controls. Each value is staged until the compositor accepts the desktop configuration.
use crate::{
    config, theme,
    ui::{self, Model},
};
use anyhow::{Context, Result, ensure};
use gtk::{gio, glib, prelude::*};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::PathBuf,
};

pub type Changes = BTreeMap<String, (glib::Variant, Option<glib::Variant>)>;
const FOLLOW: &str = "Follow PickleDE";
const KEYS: &[(&str, &str, &str)] = &[
    (
        "gtk-theme",
        "GTK theme",
        "Match GTK 3 and GTK 4 apps to PickleDE or choose an installed theme.",
    ),
    (
        "color-scheme",
        "Color scheme",
        "Compatible GNOME apps follow this preference.",
    ),
    (
        "accent-color",
        "GNOME accent",
        "Highlight color in supported applications.",
    ),
    (
        "icon-theme",
        "Icon theme",
        "Icons in GTK apps and supported tray items.",
    ),
    (
        "cursor-theme",
        "Cursor theme",
        "Pointer shapes for GTK apps.",
    ),
    ("cursor-size", "Cursor size", "Preferred size in pixels."),
    (
        "font-name",
        "Interface font",
        "Menus and controls in GTK apps.",
    ),
    (
        "document-font-name",
        "Document font",
        "Body text in supported apps.",
    ),
    (
        "monospace-font-name",
        "Monospace font",
        "Editors and terminals.",
    ),
    (
        "text-scaling-factor",
        "Text scale",
        "Use 1.00 for standard text size.",
    ),
    (
        "enable-animations",
        "Animations",
        "Transitions in compatible apps.",
    ),
];

fn settings() -> Option<gio::Settings> {
    if let Some(preview) = env::var_os("PICKLEDE_PREVIEW_DIR") {
        let home = PathBuf::from(preview);
        let backend = env::var("GSETTINGS_BACKEND").unwrap_or_default();
        if backend != "memory"
            && !(backend == "keyfile"
                && home.is_absolute()
                && glib::user_config_dir() == home.join("home/config"))
        {
            return None;
        }
    } else if !config::in_session() {
        return None;
    }
    let schema =
        gio::SettingsSchemaSource::default()?.lookup("org.gnome.desktop.interface", true)?;
    Some(gio::Settings::new_full(
        &schema,
        gio::SettingsBackend::NONE,
        None,
    ))
}

pub fn light() -> bool {
    let preference = settings()
        .filter(|s| {
            s.settings_schema()
                .is_some_and(|schema| schema.has_key("color-scheme"))
        })
        .map(|s| s.string("color-scheme"))
        .unwrap_or_else(|| "default".into());
    preference != "prefer-dark" && !(config::preview() && preference == "default")
}

pub fn available() -> bool {
    settings().is_some_and(|s| {
        s.settings_schema()
            .is_some_and(|schema| schema.has_key("gtk-theme"))
            && s.is_writable("gtk-theme")
    })
}

pub fn set_follow(opts: &mut Value, on: bool) {
    if on {
        opts["gtk_palette"] = json!(true);
    } else if let Some(object) = opts.as_object_mut() {
        object.remove("gtk_palette");
    }
}

pub fn follow_switch(ui: &Model, area: &gtk::Box) {
    let toggle = gtk::Switch::builder()
        .active(ui.draft.borrow()["gtk_palette"] == true)
        .sensitive(available())
        .build();
    toggle.set_widget_name("follow-gtk");
    toggle.connect_active_notify(glib::clone!(
        #[strong]
        ui,
        move |w| {
            set_follow(&mut ui.draft.borrow_mut(), w.is_active());
            for k in ["gtk-theme", "color-scheme", "accent-color"] {
                ui.changes.borrow_mut().remove(k);
            }
        }
    ));
    ui::row(
        area,
        "Follow PickleDE",
        "Apply this palette to GTK 3 and GTK 4. Libadwaita apps can follow light or dark mode and keep their own colors.",
        &toggle,
    );
}

fn names(schema: &gio::SettingsSchema, key: &str) -> Vec<String> {
    let range = schema.key(key).range();
    if range.child_value(0).str() != Some("enum") {
        return vec![];
    }
    range
        .child_value(1)
        .as_variant()
        .and_then(|v| v.get::<Vec<String>>())
        .unwrap_or_default()
}

fn pending(s: &gio::Settings, edits: &mut Changes, key: &str, next: &str) {
    let pair = edits
        .entry(key.to_string())
        .or_insert_with(|| (s.value(key), None));
    pair.1 = Some(next.to_variant());
}

pub fn stage(before: &Value, after: &Value, edits: &Changes) -> Result<Option<gio::Settings>> {
    let name = after["theme"].as_str().unwrap_or_default();
    let updated = before["theme"] != after["theme"]
        || before["custom_themes"][name] != after["custom_themes"][name];
    let sync = after["gtk_palette"] == true;
    let scheme = after["gtk_palette"] != true
        && after["gtk_follow"] == true
        && (updated || before["gtk_follow"] != true);
    let stop = before["gtk_palette"] == true && after["gtk_palette"] != true;
    if !sync && !scheme && !stop && edits.is_empty() {
        return Ok(None);
    }
    let s = settings().context("GTK settings need a PickleDE login or an isolated preview.")?;
    let schema = s
        .settings_schema()
        .context("GTK settings are unavailable")?;
    let mut changes = edits.clone();
    if stop && schema.has_key("gtk-theme") && theme::SLOTS.contains(&s.string("gtk-theme").as_str())
    {
        for key in ["gtk-theme", "color-scheme", "accent-color"] {
            if schema.has_key(key) && s.is_writable(key) {
                let old = before["gtk_previous"]
                    .get(key)
                    .and_then(Value::as_str)
                    .map(|v| v.to_variant());
                changes
                    .entry(key.to_owned())
                    .or_insert_with(|| (s.value(key), old));
            }
        }
    }
    if sync || scheme {
        let colors = theme::selected(after, light());
        let brightness = if !sync && name.is_empty() {
            "default"
        } else if theme::dark(&colors) {
            "prefer-dark"
        } else {
            "prefer-light"
        };
        if schema.has_key("color-scheme")
            && s.is_writable("color-scheme")
            && s.string("color-scheme") != brightness
        {
            pending(&s, &mut changes, "color-scheme", brightness);
        }
        if sync {
            ensure!(
                schema.has_key("gtk-theme") && s.is_writable("gtk-theme"),
                "GTK themes are unavailable or read-only."
            );
            if schema.has_key("accent-color")
                && s.is_writable("accent-color")
                && let Some(nearest) =
                    theme::nearest_accent(&colors[2], &names(&schema, "accent-color"))
                && s.string("accent-color") != nearest
            {
                pending(&s, &mut changes, "accent-color", nearest);
            }
            let active = s.string("gtk-theme");
            let dir = glib::user_data_dir();
            if let Some(preview) = env::var_os("PICKLEDE_PREVIEW_DIR") {
                let home = PathBuf::from(preview).canonicalize()?;
                ensure!(
                    dir.starts_with(&home),
                    "The preview requires a private GTK data directory"
                );
                let mut current = home.clone();
                for component in dir.strip_prefix(&home)?.join("themes").components() {
                    ensure!(
                        matches!(component, std::path::Component::Normal(_)),
                        "Invalid preview data directory"
                    );
                    current.push(component);
                    ensure!(
                        !current.is_symlink(),
                        "Preview folders cannot be linked to an external theme."
                    );
                }
            }
            if !theme::matches_palette(&dir, &active, &colors) {
                let slot = theme::SLOTS[usize::from(active == theme::SLOTS[0])];
                theme::generate(&dir, slot, &colors)?;
                pending(&s, &mut changes, "gtk-theme", slot);
            } else {
                changes.remove("gtk-theme");
            }
        }
    }
    if changes.is_empty() {
        return Ok(None);
    }
    s.delay();
    for (key, (original, value)) in changes {
        ensure!(
            schema.has_key(&key) && s.is_writable(&key),
            "{key} is unavailable or read-only"
        );
        ensure!(
            s.value(&key) == original,
            "{key} changed elsewhere. Reopen Settings."
        );
        match value {
            Some(v) => {
                ensure!(
                    original.type_() == v.type_() && schema.key(&key).range_check(&v),
                    "Invalid value for {key}"
                );
                s.set_value(&key, &v)?;
            }
            None => s.reset(&key),
        }
    }
    Ok(Some(s))
}

pub fn remember(before: &Value, after: &mut Value) {
    if after["gtk_palette"] != true {
        after.as_object_mut().unwrap().remove("gtk_previous");
    } else if before["gtk_palette"] != true
        && let Some(s) = settings()
        && let Some(schema) = s.settings_schema()
    {
        let mut values = json!({});
        for key in ["gtk-theme", "color-scheme", "accent-color"] {
            if schema.has_key(key)
                && let Some(user) = s.user_value(key)
                && let Some(v) = user.str()
            {
                values[key] = json!(v);
            }
        }
        after["gtk_previous"] = values;
    }
}

fn installed(key: &str) -> BTreeSet<String> {
    let theme = key == "gtk-theme";
    let kind = if theme { "themes" } else { "icons" };
    let mut result = BTreeSet::new();
    if theme {
        result.extend(["Adwaita", "Adwaita-dark", "HighContrast"].map(String::from));
    }
    let folders = std::iter::once(glib::home_dir().join(format!(".{kind}"))).chain(
        std::iter::once(glib::user_data_dir())
            .chain(glib::system_data_dirs())
            .map(|p| p.join(kind)),
    );
    for folder in folders {
        let Ok(entries) = fs::read_dir(folder) else {
            continue;
        };
        for item in entries.flatten() {
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.') || theme::SLOTS.contains(&name.as_str()) || name == FOLLOW {
                continue;
            }
            let path = item.path();
            let available = match key {
                "gtk-theme" => ["gtk-3.0", "gtk-4.0"]
                    .iter()
                    .any(|v| path.join(v).join("gtk.css").is_file()),
                "cursor-theme" => path.join("cursors").is_dir(),
                _ => {
                    path.join("index.theme").is_file()
                        && (!path.join("cursors").is_dir()
                            || path.join("16x16").is_dir()
                            || path.join("scalable").is_dir())
                }
            };
            if available {
                result.insert(name);
            }
        }
    }
    result
}

fn edit(ui: &Model, key: &str, before: &glib::Variant, value: Option<glib::Variant>) {
    let mut changes = ui.changes.borrow_mut();
    if value.as_ref() == Some(before) {
        changes.remove(key);
    } else {
        changes.insert(key.to_owned(), (before.clone(), value));
    }
}

fn choice(
    ui: &Model,
    key: &'static str,
    original: &glib::Variant,
    current: &glib::Variant,
    default: &glib::Variant,
    schema: &gio::SettingsSchema,
) -> gtk::DropDown {
    let mut list = if matches!(key, "color-scheme" | "accent-color") {
        names(schema, key)
    } else {
        installed(key).into_iter().collect()
    };
    for value in [current, default] {
        if let Some(text) = value.str()
            && !list.iter().any(|s| s == text)
            && text != FOLLOW
            && (!theme::SLOTS.contains(&text) || ui.draft.borrow()["gtk_palette"] != true)
        {
            list.push(text.to_owned());
        }
    }
    list.sort_by_key(|name| name.to_lowercase());
    let mut active = current.str().unwrap_or("");
    if key == "gtk-theme" {
        list.insert(0, FOLLOW.to_string());
        if ui.draft.borrow()["gtk_palette"] == true {
            active = FOLLOW;
        }
    } else if key == "color-scheme" {
        list.push("follow".into());
        if ui.draft.borrow()["gtk_follow"] == true {
            active = "follow";
        }
    }
    let labels = list
        .iter()
        .map(|v| match v.as_str() {
            "default" => "Default",
            "prefer-dark" => "Dark",
            "prefer-light" => "Light",
            "follow" => "Follow desktop",
            other => other,
        })
        .collect::<Vec<_>>();
    let menu = ui::dropdown(&labels, list.iter().position(|v| v == active).unwrap_or(0));
    let ui = ui.clone();
    let original = original.clone();
    menu.connect_selected_notify(move |m| {
        let Some(chosen) = list.get(m.selected() as usize) else {
            return;
        };
        if key == "gtk-theme" {
            if chosen == FOLLOW {
                ui.set("/gtk_palette", json!(true));
                for k in ["color-scheme", "accent-color"] {
                    ui.changes.borrow_mut().remove(k);
                }
            } else {
                ui.set("/gtk_palette", Value::Null);
            }
            let weak = ui.clone();
            glib::idle_add_local_once(move || weak.refresh());
        }
        if key == "color-scheme" {
            if chosen == "follow" {
                ui.set("/gtk_follow", json!(true));
                ui.changes.borrow_mut().remove(key);
                return;
            }
            ui.set("/gtk_follow", Value::Null);
        }
        edit(&ui, key, &original, Some(chosen.to_variant()));
    });
    menu
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Application appearance",
        if config::preview() {
            "These settings stay in this preview."
        } else {
            "Apply updates shared GTK settings for this account. Some apps require a restart."
        },
    );
    let Some(s) = settings() else {
        area.append(&ui::label(
            "GNOME interface settings are unavailable in this session.",
            "muted",
        ));
        return;
    };
    let Some(schema) = s.settings_schema() else {
        return;
    };
    let active_slot =
        schema.has_key("gtk-theme") && theme::SLOTS.contains(&s.string("gtk-theme").as_str());
    let enabled = ui.draft.borrow()["gtk_palette"] == true;
    let restoring = active_slot && !enabled && ui.saved.borrow()["gtk_palette"] == true;
    for &(key, title, detail) in KEYS {
        if !schema.has_key(key) {
            continue;
        }
        let Some(default) = s.default_value(key) else {
            continue;
        };
        let original = s.value(key);
        let current = ui
            .changes
            .borrow()
            .get(key)
            .map(|(_, v)| v.clone().unwrap_or_else(|| default.clone()))
            .unwrap_or_else(|| {
                if restoring && matches!(key, "gtk-theme" | "color-scheme" | "accent-color") {
                    ui.saved.borrow()["gtk_previous"][key]
                        .as_str()
                        .map(|s| s.to_variant())
                        .unwrap_or_else(|| default.clone())
                } else {
                    original.clone()
                }
            });
        let widget: gtk::Widget = match key {
            "cursor-size" | "text-scaling-factor" => {
                let size = key == "cursor-size";
                let spin = if size {
                    gtk::SpinButton::with_range(8., 128., 1.)
                } else {
                    gtk::SpinButton::with_range(0.5, 3., 0.05)
                };
                spin.set_digits(if size { 0 } else { 2 });
                spin.set_value(
                    current
                        .get::<i32>()
                        .map(f64::from)
                        .or_else(|| current.get::<f64>())
                        .unwrap_or(1.),
                );
                spin.connect_value_changed(glib::clone!(
                    #[strong]
                    ui,
                    move |spin| {
                        edit(
                            &ui,
                            key,
                            &original,
                            Some(if size {
                                spin.value_as_int().to_variant()
                            } else {
                                spin.value().to_variant()
                            }),
                        );
                    }
                ));
                spin.upcast()
            }
            "enable-animations" => {
                let toggle = gtk::Switch::builder()
                    .active(current.get::<bool>().unwrap_or(true))
                    .build();
                toggle.connect_active_notify(glib::clone!(
                    #[strong]
                    ui,
                    move |w| edit(&ui, key, &original, Some(w.is_active().to_variant()))
                ));
                toggle.upcast()
            }
            k if k.ends_with("font-name") => {
                let caption = gtk::Label::builder()
                    .label(current.str().unwrap_or("Sans 11"))
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .width_chars(10)
                    .max_width_chars(22)
                    .build();
                let font = gtk::Button::builder().child(&caption).build();
                font.connect_clicked(glib::clone!(
                    #[strong]
                    ui,
                    move |_| {
                        let Some(win) = ui.window.upgrade() else {
                            return;
                        };
                        let desc = gtk::pango::FontDescription::from_string(&caption.text());
                        gtk::FontDialog::new().choose_font(
                            Some(&win),
                            Some(&desc),
                            gio::Cancellable::NONE,
                            glib::clone!(
                                #[strong]
                                ui,
                                #[strong]
                                original,
                                #[weak]
                                caption,
                                move |result| {
                                    if let Ok(desc) = result {
                                        caption.set_label(&desc.to_string());
                                        edit(
                                            &ui,
                                            key,
                                            &original,
                                            Some(desc.to_string().to_variant()),
                                        );
                                    }
                                }
                            ),
                        );
                    }
                ));
                font.upcast()
            }
            _ => choice(ui, key, &original, &current, &default, &schema).upcast(),
        };
        widget.set_sensitive(
            s.is_writable(key) && !(enabled && matches!(key, "color-scheme" | "accent-color")),
        );
        widget.set_widget_name(key);
        ui::row(area, title, detail, &widget);
    }
    let reset = ui::button(
        "Restore defaults",
        glib::clone!(
            #[strong]
            ui,
            move || {
                for &(key, _, _) in KEYS {
                    if schema.has_key(key) && s.is_writable(key) {
                        edit(&ui, key, &s.value(key), None);
                    }
                }
                ui.set("/gtk_follow", Value::Null);
                ui.set("/gtk_palette", Value::Null);
                ui.refresh();
            }
        ),
    );
    ui::row(
        area,
        "GTK & GNOME defaults",
        "Apply to reset the settings on this page.",
        &reset,
    );
}

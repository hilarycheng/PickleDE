//! Desktop-specific MIME defaults leave the account's global association list untouched.
use crate::{
    config,
    ui::{self, Model},
};
use anyhow::{Context, Result, ensure};
use gtk::{gio, glib, prelude::*};
use std::{path::Path, rc::Rc};

pub(super) const TYPES: &[(&str, &str)] = &[
    ("PDF documents", "application/pdf"),
    ("Text files", "text/plain"),
    ("Folders", "inode/directory"),
    ("PNG images", "image/png"),
    ("JPEG images", "image/jpeg"),
    ("WebP images", "image/webp"),
    ("GIF images", "image/gif"),
    ("BMP images", "image/bmp"),
    ("ZIP archives", "application/zip"),
    ("TAR archives", "application/x-tar"),
    ("TAR.GZ archives", "application/x-compressed-tar"),
];
const DEFAULT: &str = "Default Applications";
const RESTORE: &str = "X-PickleDE Restore";

fn parse(bytes: Option<&[u8]>) -> Result<glib::KeyFile> {
    let data = glib::KeyFile::new();
    if let Some(bytes) = bytes {
        ensure!(!bytes.contains(&0), "Invalid MIME preference data.");
        data.load_from_data(
            std::str::from_utf8(bytes)?,
            glib::KeyFileFlags::KEEP_COMMENTS | glib::KeyFileFlags::KEEP_TRANSLATIONS,
        )?;
    }
    Ok(data)
}

fn wine(value: &str) -> bool {
    value
        .to_lowercase()
        .split([';', '/', '\\', ' '])
        .any(|word| {
            word == "wine"
                || word == "wine64"
                || word.starts_with("wine-")
                || word.starts_with("wine.")
                || word.ends_with(".exe")
        })
}

fn valid_id(id: &str) -> bool {
    id.ends_with(".desktop")
        && !id.starts_with('.')
        && !id.contains(['/', '\\', ';'])
        && !id.chars().any(char::is_control)
}

struct Original {
    local: Option<Vec<u8>>,
    global: Option<Vec<u8>>,
}

impl Original {
    fn read(root: &Path) -> Result<Self> {
        let path = root.join("picklede-mimeapps.list");
        ensure!(
            !path.is_symlink(),
            "The PickleDE MIME list is a symbolic link."
        );
        Ok(Self {
            local: config::regular(&path)?,
            global: config::regular(&root.join("mimeapps.list"))?,
        })
    }

    fn update(&self, root: &Path, mime: &str, selection: Option<&str>) -> Result<()> {
        let data = parse(self.local.as_deref())?;
        let current = data.value(DEFAULT, mime).ok().map(|s| s.to_string());
        let restore = data
            .string(RESTORE, mime)
            .ok()
            .map(|record| serde_json::from_str::<(Option<String>, String)>(&record))
            .transpose()?;
        if let Some((_, expected)) = &restore {
            ensure!(
                Some(expected) == current.as_ref(),
                "The override changed externally. Check the MIME file before restoring."
            );
        }
        if let Some(id) = selection {
            ensure!(valid_id(id), "Invalid desktop application ID.");
            let before = restore.map_or(current, |(before, _)| before);
            let after = format!("{id};");
            data.set_value(DEFAULT, mime, &after);
            data.set_string(RESTORE, mime, &serde_json::to_string(&(before, after))?);
        } else {
            let (before, _) = restore.context("No saved choice to restore.")?;
            if let Some(value) = before {
                ensure!(!value.contains(['\n', '\r', '\0']), "Invalid saved choice.");
                data.set_value(DEFAULT, mime, &value);
            } else {
                data.remove_key(DEFAULT, mime)?;
            }
            data.remove_key(RESTORE, mime)?;
            for group in [DEFAULT, RESTORE] {
                if data.keys(group)?.is_empty() {
                    data.remove_group(group)?;
                }
            }
        }
        let text = data.to_data();
        // KeyFile inserts a separator line when adding the restore group.
        let bytes = if selection.is_none() && !data.has_group(RESTORE) && text.ends_with("\n\n") {
            &text[..text.len() - 1]
        } else {
            text.as_str()
        };
        ensure!(bytes.len() <= 65536, "The MIME list would exceed 64 KiB.");
        let now = Self::read(root)?;
        ensure!(
            self.local == now.local && self.global == now.global,
            "Application choices changed. Refresh and try again."
        );
        config::write(&root.join("picklede-mimeapps.list"), bytes.as_bytes())
    }
}

fn handlers(ui: &Model, area: &gtk::Box, mime: &'static str) -> Result<()> {
    let root = glib::user_config_dir();
    let original = Rc::new(Original::read(&root)?);
    let data = parse(original.local.as_deref())?;
    let local = data.value(DEFAULT, mime).ok();
    let global = parse(original.global.as_deref())?.value(DEFAULT, mime).ok();
    let current = gio::AppInfo::default_for_type(mime, false);
    // GIO can skip a removed handler and use a later entry or another list.
    let current_id = current.as_ref().and_then(|app| app.id());
    let saved = local
        .as_deref()
        .and_then(|s| s.split(';').next())
        .filter(|s| !s.is_empty());
    let name = current
        .as_ref()
        .map(|app| app.display_name())
        .unwrap_or_else(|| "No default".into());
    let mut caption = format!("Current   ·   {name}\n{mime}");
    if let Some(id) = saved.filter(|id| Some(*id) != current_id.as_deref()) {
        caption.push_str(&format!("   ·   Saved choice not in use   ·   {id}"));
    }
    // A fallback may still be selected explicitly to replace a stale override.
    let selected_id = saved.or(current_id.as_deref()).map(str::to_owned);
    let risk = wine(local.as_deref().unwrap_or(""))
        || wine(global.as_deref().unwrap_or(""))
        || current
            .as_ref()
            .is_some_and(|a| wine(&a.executable().to_string_lossy()))
        || wine(current_id.as_deref().unwrap_or(""));
    let mut providers = gio::AppInfo::all_for_type(mime)
        .into_iter()
        .filter_map(|app| {
            let id = app.id()?.to_string();
            valid_id(&id).then(|| {
                (
                    format!("{}  ·  {id}", app.display_name()),
                    wine(&id) || wine(&app.executable().to_string_lossy()),
                    id,
                )
            })
        })
        .collect::<Vec<_>>();
    providers.sort_by(|a, b| a.0.cmp(&b.0));
    providers.dedup_by(|a, b| a.2 == b.2);
    let label = ui::label(&caption, "heading");
    label.set_widget_name("default-current");
    area.append(&label);
    let mut names = vec!["Choose an application…"];
    names.extend(providers.iter().map(|p| p.0.as_str()));
    let menu = ui::dropdown(&names, 0);
    menu.set_widget_name("default-provider");
    menu.update_property(&[gtk::accessible::Property::Label("Open with")]);
    menu.set_sensitive(!providers.is_empty());
    if providers.is_empty() {
        area.append(&ui::label(
            "No installed handler advertises this format.",
            "muted",
        ));
    }
    let warning =
        gtk::CheckButton::with_label("I have checked the Wine association for this format.");
    warning.set_widget_name("default-wine");
    warning.set_visible(risk);
    let apply = gtk::Button::with_label("Use for this format");
    apply.set_widget_name("default-use");
    apply.set_sensitive(false);
    let values = Rc::new(providers);
    let update = {
        let menu = menu.downgrade();
        let action = apply.downgrade();
        let warning = warning.downgrade();
        let choices = values.clone();
        Rc::new(move || {
            let (Some(menu), Some(warning), Some(button)) =
                (menu.upgrade(), warning.upgrade(), action.upgrade())
            else {
                return;
            };
            let item = menu
                .selected()
                .checked_sub(1)
                .and_then(|i| choices.get(i as usize));
            let check = risk || item.is_some_and(|p| p.1);
            warning.set_visible(check);
            button.set_sensitive(
                item.is_some_and(|v| Some(&v.2) != selected_id.as_ref())
                    && (!check || warning.is_active()),
            );
        })
    };
    let changed = update.clone();
    warning.connect_toggled(move |_| changed());
    let confirm = warning.clone();
    menu.connect_selected_notify(move |_| {
        confirm.set_active(false);
        update();
    });
    let reset = gtk::Button::with_label("Restore previous choice");
    reset.set_widget_name("default-restore");
    reset.set_sensitive(data.has_key(RESTORE, mime).unwrap_or(false));
    for (button, undo) in [(&apply, false), (&reset, true)] {
        let (model, file, widget, providers, root) = (
            ui.clone(),
            original.clone(),
            menu.clone(),
            values.clone(),
            root.clone(),
        );
        button.connect_clicked(move |action| {
            if !action.is_sensitive() {
                return;
            }
            let selected = if undo {
                None
            } else {
                let Some(id) = widget
                    .selected()
                    .checked_sub(1)
                    .and_then(|i| providers.get(i as usize))
                else {
                    return;
                };
                if gio::DesktopAppInfo::new(&id.2).is_none() {
                    model.note(
                        "The selected application is unavailable. Refresh and try again.",
                        true,
                    );
                    return;
                }
                Some(id.2.as_str())
            };
            match file.update(&root, mime, selected) {
                Ok(()) => {
                    model.refresh();
                    model.note(
                        if undo {
                            "Previous association restored."
                        } else {
                            "Saved for PickleDE. Other desktops keep their choices."
                        },
                        false,
                    );
                }
                Err(error) => model.note(&error.to_string(), true),
            }
        });
    }
    area.append(&menu);
    area.append(&warning);
    let row = ui::hbox(8);
    row.append(&apply);
    row.append(&reset);
    area.append(&row);
    Ok(())
}

fn calculator_choice(ui: &Model, area: &gtk::Box) {
    use crate::calculator::{PROVIDERS, choose};
    let installed = |tool: &str| glib::find_program_in_path(tool).is_some();
    let automatic = choose(None, installed);
    let selected = ui.get("/calculator", serde_json::Value::Null);
    let automatic_label = PROVIDERS
        .iter()
        .find(|(name, _)| Some(*name) == automatic)
        .map(|(_, title)| format!("Automatic · {title}"))
        .unwrap_or_else(|| "Automatic".to_string());
    let mut choices = vec![(serde_json::Value::Null, automatic_label)];
    for &(tool, title) in PROVIDERS {
        if installed(tool) {
            choices.push((tool.into(), title.into()));
        } else if selected == tool {
            choices.push((tool.into(), format!("{title} (missing)")));
        }
    }
    let menu = ui.choose(area, "/calculator", "Calculator",
        "Choose the application for the Calculator key and picklede-tools calculator. Press Apply to save.",
        serde_json::Value::Null, choices);
    menu.set_sensitive(automatic.is_some() || !selected.is_null());
    if automatic.is_none() {
        area.append(&ui::label(
            "Install MATE Calculator or GNOME Calculator and refresh this page.",
            "muted",
        ));
    }
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Default Apps",
        "Choose a format and a handler. Use and Restore take effect immediately for PickleDE. Existing global associations stay intact.",
    );
    if !config::in_session() || std::env::var("XDG_CURRENT_DESKTOP").as_deref() != Ok("PickleDE") {
        area.append(&ui::label(
            "Open this page in a PickleDE login session to change handlers.",
            "muted",
        ));
        return;
    }
    calculator_choice(ui, area);
    let current = ui.default_type.get();
    let picker = ui::dropdown(&TYPES.iter().map(|p| p.0).collect::<Vec<_>>(), current);
    picker.set_widget_name("default-type");
    let model = ui.clone();
    picker.connect_selected_notify(move |m| {
        let index = m.selected() as usize;
        if index < TYPES.len() {
            model.default_type.set(index);
            model.refresh();
        }
    });
    ui::row(
        area,
        "File format",
        "Changes affect this type only.",
        &picker,
    );
    let model = ui.clone();
    area.append(&ui::button("Refresh", move || model.refresh()));
    if let Err(error) = handlers(ui, area, TYPES[current].1) {
        area.append(&ui::label(
            &format!("Cannot load application preferences. {error}"),
            "danger",
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn per_type_changes_are_reversible_and_conflicts_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = root.join("picklede-mimeapps.list");
        let original =
            "# local\n[Default Applications]\napplication/pdf=Test.desktop;Old.desktop;\n";
        std::fs::write(&path, original).unwrap();
        let read = || Original::read(root).unwrap();
        let saved = read();
        assert!(
            saved
                .update(root, "application/pdf", Some("../bad.desktop"))
                .is_err()
        );
        saved
            .update(root, "application/pdf", Some("First.desktop"))
            .unwrap();
        read()
            .update(root, "text/plain", Some("Text.desktop"))
            .unwrap();
        assert!(saved.update(root, "application/pdf", None).is_err());
        read()
            .update(root, "application/pdf", Some("Second.desktop"))
            .unwrap();
        read().update(root, "application/pdf", None).unwrap();
        read().update(root, "text/plain", None).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert!(wine("wine-extension-pdf.desktop;"));
        assert!(wine("/usr/bin/wine64"));
        assert!(!wine("twine.desktop"));
    }
}

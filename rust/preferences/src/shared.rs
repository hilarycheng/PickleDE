//! Staged preferences for native pages backed by the existing settings bridge.
use crate::{config, ui::Model};
use anyhow::{Context, Result, ensure};
use gtk::{gio, glib, prelude::*};
use std::{collections::BTreeMap, env, path::PathBuf};

type Key = (&'static str, &'static str);
pub type Changes = BTreeMap<Key, (glib::Variant, glib::Variant)>;

pub(super) fn settings(name: &str) -> Option<gio::Settings> {
    if let Some(dir) = env::var_os("PICKLEDE_PREVIEW_DIR") {
        let root = PathBuf::from(dir);
        match env::var("GSETTINGS_BACKEND").as_deref() {
            Ok("memory") => {}
            Ok("keyfile")
                if root.is_absolute() && glib::user_config_dir() == root.join("home/config") => {}
            _ => return None,
        }
    } else if !config::in_session() {
        return None;
    }
    let schema = gio::SettingsSchemaSource::default()?.lookup(name, true)?;
    Some(gio::Settings::new_full(
        &schema,
        gio::SettingsBackend::NONE,
        None,
    ))
}

pub struct Field {
    id: Key,
    original: glib::Variant,
    pub value: glib::Variant,
    pub writable: bool,
}

impl Field {
    pub fn read(ui: &Model, schema: &'static str, key: &'static str) -> Option<Self> {
        let current = settings(schema)?;
        if !current.settings_schema()?.has_key(key) {
            return None;
        }
        let id = (schema, key);
        let (original, value) = ui.shared.borrow().get(&id).cloned().unwrap_or_else(|| {
            let value = current.value(key);
            (value.clone(), value)
        });
        Some(Self {
            id,
            original,
            value,
            writable: current.is_writable(key),
        })
    }

    pub fn change(&self, ui: &Model, value: impl ToVariant) {
        let value = value.to_variant();
        let mut changes = ui.shared.borrow_mut();
        if value == self.original {
            changes.remove(&self.id);
        } else if self.writable {
            changes.insert(self.id, (self.original.clone(), value));
        }
    }
}

fn row(
    ui: &Model,
    area: &gtk::Box,
    schema: &'static str,
    key: &'static str,
    title: &str,
    detail: &str,
    edit: impl FnOnce(Field) -> Option<gtk::Widget>,
) {
    if let Some(field) = Field::read(ui, schema, key) {
        let writable = field.writable;
        if let Some(widget) = edit(field) {
            widget.set_widget_name(key);
            widget.set_sensitive(writable);
            widget.update_property(&[gtk::accessible::Property::Label(title)]);
            crate::ui::row(
                area,
                title,
                if writable {
                    detail
                } else {
                    "This preference is read-only."
                },
                &widget,
            );
            return;
        }
    }
    crate::ui::row(
        area,
        title,
        "The required desktop preference is unavailable.",
        &crate::ui::label("Unavailable", "muted"),
    );
}

pub fn toggle(
    ui: &Model,
    area: &gtk::Box,
    schema: &'static str,
    key: &'static str,
    title: &str,
    detail: &str,
) {
    row(ui, area, schema, key, title, detail, |field| {
        let toggle = gtk::Switch::builder()
            .active(field.value.get::<bool>()?)
            .build();
        let editor = ui.clone();
        toggle.connect_active_notify(move |w| field.change(&editor, w.is_active()));
        Some(toggle.upcast())
    })
}

pub fn number(
    ui: &Model,
    area: &gtk::Box,
    schema: &'static str,
    key: &'static str,
    title: &str,
    detail: &str,
    range: (u32, u32, u32),
) {
    row(ui, area, schema, key, title, detail, |field| {
        let value = field.value.get::<u32>()?;
        let spin = gtk::SpinButton::with_range(range.0.into(), range.1.into(), range.2.into());
        spin.set_value(value.into());
        let editor = ui.clone();
        spin.connect_value_changed(move |w| field.change(&editor, w.value() as u32));
        Some(spin.upcast())
    })
}

fn prepare(
    changes: &Changes,
    open: impl Fn(&str) -> Option<gio::Settings>,
) -> Result<Vec<gio::Settings>> {
    let mut pending = BTreeMap::new();
    for (&(name, key), (original, next)) in changes {
        let group = match pending.entry(name) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let s = open(name).with_context(|| format!("{name} is unavailable"))?;
                s.delay();
                entry.insert(s)
            }
        };
        let schema = group
            .settings_schema()
            .context("Missing preference schema")?;
        ensure!(
            schema.has_key(key) && group.is_writable(key),
            "{key} is unavailable or read-only"
        );
        ensure!(
            group.value(key) == *original,
            "{key} changed elsewhere. Reopen Settings."
        );
        ensure!(
            next.type_() == original.type_() && schema.key(key).range_check(next),
            "Invalid value for {key}"
        );
        group.set_value(key, next)?;
    }
    Ok(pending.into_values().collect())
}

pub fn stage(changes: &Changes) -> Result<Vec<gio::Settings>> {
    crate::proxy::validate(changes)?;
    prepare(changes, settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    const MOUSE: &str = "org.gnome.desktop.peripherals.mouse";

    #[test]
    fn discard_failed_stages_and_reject_invalid_or_read_only_keys() {
        let schema = gio::SettingsSchemaSource::default()
            .unwrap()
            .lookup(MOUSE, true)
            .unwrap();
        let memory = gio::memory_settings_backend_new();
        let open = |_: &str| Some(gio::Settings::new_full(&schema, Some(&memory), None));
        let actual = open(MOUSE).unwrap();
        let before = actual.value("speed");
        let mut changes =
            Changes::from([((MOUSE, "speed"), (before.clone(), 0.45_f64.to_variant()))]);
        drop(prepare(&changes, open).unwrap());
        assert_eq!(actual.value("speed"), before);
        assert!(prepare(&changes, |_| None).is_err());
        let locked = gio::null_settings_backend_new();
        assert!(
            prepare(&changes, |_| Some(gio::Settings::new_full(
                &schema,
                Some(&locked),
                None
            )))
            .is_err()
        );
        for invalid in [2.0_f64.to_variant(), "wrong type".to_variant()] {
            changes.insert((MOUSE, "speed"), (before.clone(), invalid));
            assert!(prepare(&changes, open).is_err());
        }
        changes.clear();
        changes.insert((MOUSE, "missing-key"), (before.clone(), before.clone()));
        assert!(prepare(&changes, open).is_err());
        assert_eq!(actual.value("speed"), before);
    }
}

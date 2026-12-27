//! Only remap commands that the compositor exposes as supported actions.
use crate::{
    config,
    ui::{self, Model},
};
use gtk::{glib, prelude::*};
use serde_json::{Value, json};
use std::rc::Rc;

const MODIFIERS: [&str; 4] = ["Super", "Ctrl", "Alt", "Shift"];
const EXTRA: [&str; 19] = [
    "space",
    "return",
    "escape",
    "tab",
    "print",
    "left",
    "right",
    "up",
    "down",
    "home",
    "end",
    "backspace",
    "delete",
    "minus",
    "comma",
    "period",
    "slash",
    "xf86audioraisevolume",
    "xf86audiolowervolume",
];
const MUTE: &str = "xf86audiomute";

pub fn pretty(chord: &str) -> String {
    chord
        .split('+')
        .map(|v| match v {
            "xf86audioraisevolume" => "Volume Up".into(),
            "xf86audiolowervolume" => "Volume Down".into(),
            MUTE => "Mute".into(),
            "return" => "Enter".into(),
            "escape" => "Esc".into(),
            "comma" => ",".into(),
            "period" => ".".into(),
            "minus" => "−".into(),
            "slash" => "/".into(),
            other => {
                let mut letters = other.chars();
                format!(
                    "{}{}",
                    letters.next().unwrap_or_default().to_uppercase(),
                    letters.as_str()
                )
            }
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

fn conflict(data: &Value, changes: &Value, source: &str, target: &str) -> Option<String> {
    if source == target {
        return None;
    }
    let key = target.rsplit('+').next()?;
    let special = matches!(
        key,
        "print" | "xf86audioraisevolume" | "xf86audiolowervolume" | MUTE
    ) || key
        .strip_prefix('f')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=12).contains(&n));
    if !special
        && !["Super+", "Ctrl+", "Alt+"]
            .iter()
            .any(|m| target.starts_with(m))
    {
        return Some("Add Super, Ctrl or Alt to keep typing keys available.".into());
    }
    if data["system"]
        .as_array()
        .is_some_and(|keys| keys.contains(&json!(target)))
    {
        return Some("The system already uses this shortcut.".into());
    }
    for item in data["actions"].as_array().into_iter().flatten() {
        let key = item["key"].as_str().unwrap_or_default();
        if key != source && (key == target || changes[key] == target) {
            return Some(format!(
                "Already assigned to {}.",
                item["title"].as_str().unwrap_or("another action")
            ));
        }
    }
    if data["reserved"]
        .as_array()
        .is_some_and(|keys| keys.contains(&json!(target)))
    {
        return Some("This shortcut belongs to the desktop or your current profile.".into());
    }
    None
}

pub fn summary(ui: &Model, area: &gtk::Box) {
    let Ok(data) = config::query(&["shortcuts"]) else {
        return;
    };
    for key in [
        "Super+w",
        "Super+s",
        "Super+e",
        "Super+Shift+e",
        "Alt+tab",
        "Super+tab",
    ] {
        if let Some(item) = data["actions"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|w| w["key"] == key)
        {
            let line = ui::hbox(8);
            let title = ui::label(item["title"].as_str().unwrap_or(""), "");
            title.set_hexpand(true);
            line.append(&title);
            let draft = ui.draft.borrow();
            for token in draft["keyboard_shortcuts"][key]
                .as_str()
                .unwrap_or(key)
                .split('+')
            {
                line.append(&ui::label(&pretty(token), "keycap"));
            }
            area.append(&line);
        }
    }
}

fn set(ui: &Model, source: &str, key: &str) {
    if source == key {
        if let Some(changes) = ui
            .draft
            .borrow_mut()
            .get_mut("keyboard_shortcuts")
            .and_then(Value::as_object_mut)
        {
            changes.remove(source);
        }
    } else {
        ui.draft.borrow_mut()["keyboard_shortcuts"][source] = json!(key);
    }
    ui.refresh();
    ui.note("Press Apply to save keyboard shortcuts.", false);
}

fn editor(ui: &Model, area: &gtk::Box, data: &Rc<Value>, source: &str, title: &str) {
    let current = ui.draft.borrow()["keyboard_shortcuts"][source]
        .as_str()
        .unwrap_or(source)
        .to_owned();
    ui::empty(area);
    ui::heading(
        area,
        title,
        &format!("Default shortcut  ·  {}", pretty(source)),
    );
    let bar = ui::hbox(6);
    let mut modifiers = Vec::new();
    for name in MODIFIERS {
        let toggle = gtk::ToggleButton::with_label(name);
        toggle.set_widget_name(&format!("shortcut-{}", name.to_lowercase()));
        toggle.set_active(current.split('+').any(|key| key == name));
        bar.append(&toggle);
        modifiers.push(toggle);
    }
    area.append(&bar);
    let keys: Vec<_> = ('a'..='z')
        .chain('0'..='9')
        .map(|c| c.to_string())
        .chain((1..=12).map(|n| format!("f{n}")))
        .chain(EXTRA.into_iter().chain([MUTE]).map(str::to_owned))
        .collect();
    let labels: Vec<_> = keys.iter().map(|k| pretty(k)).collect();
    let key = ui::dropdown(
        &labels.iter().map(String::as_str).collect::<Vec<_>>(),
        keys.iter()
            .position(|k| Some(k.as_str()) == current.rsplit('+').next())
            .unwrap_or(0),
    );
    key.set_widget_name("shortcut-key");
    ui::row(area, "Key", "Choose a key and its modifiers above.", &key);
    let result = ui::label("", "heading");
    area.append(&result);
    let hint = ui::label("", "danger");
    area.append(&hint);
    let actions = ui::hbox(6);
    actions.append(&ui::button(
        "Cancel",
        glib::clone!(
            #[strong]
            ui,
            move || ui.refresh()
        ),
    ));
    let original = source.to_string();
    actions.append(&ui::button(
        "Reset",
        glib::clone!(
            #[strong]
            ui,
            #[strong]
            original,
            move || set(&ui, &original, &original)
        ),
    ));
    let confirm = gtk::Button::with_label("Use shortcut");
    confirm.add_css_class("suggested-action");
    actions.append(&confirm);
    area.append(&actions);
    let selected = Rc::new(std::cell::RefCell::new(current));
    let toggles = modifiers.iter().map(|m| m.downgrade()).collect::<Vec<_>>();
    let update = glib::clone!(
        #[weak]
        key,
        #[weak]
        confirm,
        #[weak]
        result,
        #[weak]
        hint,
        #[strong]
        ui,
        #[strong]
        selected,
        #[strong]
        original,
        #[strong]
        data,
        move || {
            let mut values: Vec<&str> = MODIFIERS
                .into_iter()
                .zip(&toggles)
                .filter_map(|(name, m)| m.upgrade()?.is_active().then_some(name))
                .collect();
            let Some(name) = keys.get(key.selected() as usize) else {
                return;
            };
            values.push(name);
            let chord = values.join("+");
            result.set_label(&pretty(&chord));
            let conflict = conflict(
                &data,
                &ui.draft.borrow()["keyboard_shortcuts"],
                &original,
                &chord,
            );
            confirm.set_sensitive(conflict.is_none());
            hint.set_label(conflict.as_deref().unwrap_or_default());
            selected.replace(chord);
        }
    );
    update();
    for toggle in &modifiers {
        toggle.connect_toggled(glib::clone!(
            #[strong]
            update,
            move |_| update()
        ));
    }
    key.connect_selected_notify(move |_| update());
    confirm.connect_clicked(glib::clone!(
        #[strong]
        ui,
        move |_| set(&ui, &original, &selected.borrow())
    ));
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Keyboard shortcuts",
        "Choose a shortcut to edit its keys. Apply saves your choices.",
    );
    let active = ui.state.borrow()["sway_shortcuts"] == true;
    let next = ui.get("/sway_shortcuts", json!(active)) == true;
    let profile = ui::dropdown(&["PickleDE", "Sway"], usize::from(next));
    profile.set_widget_name("shortcut-profile");
    ui::row(
        area,
        "Shortcut profile",
        "Each profile remembers its own changes.",
        &profile,
    );
    profile.connect_selected_notify(glib::clone!(
        #[strong]
        ui,
        move |p| {
            {
                let mut opts = ui.draft.borrow_mut();
                let map = opts.as_object_mut().unwrap();
                let prior = map.remove("keyboard_shortcuts");
                let restored = map.remove("inactive_keyboard_shortcuts");
                if let Some(previous) = prior {
                    map.insert("inactive_keyboard_shortcuts".into(), previous);
                }
                if let Some(keys) = restored {
                    map.insert("keyboard_shortcuts".into(), keys);
                }
                map.insert("sway_shortcuts".into(), json!(p.selected() == 1));
            }
            ui.refresh();
        }
    ));
    if active != next {
        area.append(&ui::label(
            "Apply this profile before editing its shortcuts.",
            "muted",
        ));
        return;
    }
    let Ok(data) = config::query(&["shortcuts"]).map(Rc::new) else {
        area.append(&ui::label(
            "Keyboard shortcuts are unavailable in this session.",
            "muted",
        ));
        return;
    };
    let tools = ui::hbox(8);
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search actions or keys")
        .hexpand(true)
        .build();
    search.set_widget_name("shortcut-search");
    tools.append(&search);
    let reset = ui::button(
        "Restore defaults",
        glib::clone!(
            #[strong]
            ui,
            move || {
                ui.set("/keyboard_shortcuts", Value::Null);
                ui.refresh();
                ui.note("Press Apply to restore the default shortcuts.", false);
            }
        ),
    );
    reset.set_widget_name("shortcut-reset-all");
    tools.append(&reset);
    area.append(&tools);
    let mut entries = Vec::new();
    for item in data["actions"].as_array().into_iter().flatten() {
        let Some(key) = item["key"].as_str() else {
            continue;
        };
        let title = item["title"].as_str().unwrap_or(key).to_owned();
        let group = item["group"].as_str().unwrap_or("Shortcuts");
        let draft = ui.draft.borrow();
        let current = draft["keyboard_shortcuts"][key].as_str().unwrap_or(key);
        let text = pretty(current);
        let ctrl = gtk::Button::with_label(&text);
        ctrl.set_widget_name(&format!("shortcut-{key}"));
        let sys = data["system"]
            .as_array()
            .is_some_and(|v| v.contains(&json!(current)));
        let row = ui::row(
            area,
            &title,
            if sys { "In use by the system" } else { group },
            &ctrl,
        );
        row.add_css_class("compact");
        if current != key {
            ctrl.add_css_class("accent");
        }
        entries.push((row, format!("{title} {group} {text} {key}").to_lowercase()));
        let source = key.to_owned();
        ctrl.connect_clicked(glib::clone!(
            #[strong]
            ui,
            #[weak]
            area,
            #[strong]
            data,
            move |_| editor(&ui, &area, &data, &source, &title)
        ));
    }
    let empty = ui::label("No matching shortcuts.", "muted");
    empty.set_visible(entries.is_empty());
    area.append(&empty);
    search.connect_search_changed(move |q| {
        let query = q.text().to_lowercase();
        let mut found = false;
        for (row, name) in &entries {
            let matches = name.contains(&query);
            row.set_visible(matches);
            found |= matches;
        }
        empty.set_visible(!found);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_system_desktop_pending_and_bare_chords() {
        let data = json!({"actions":[{"key":"Super+b","title":"B"}],"system":["Ctrl+y"],"reserved":["Super+1"]});
        for target in ["Ctrl+y", "Super+1", "a", "Super+b", "Ctrl+v"] {
            assert!(conflict(&data, &json!({"Super+b":"Ctrl+v"}), "Super+x", target).is_some());
        }
        for target in ["f4", "Ctrl+Alt+space", "xf86audiomute", "Super+x"] {
            assert!(conflict(&data, &json!({}), "Super+x", target).is_none());
        }
    }
}

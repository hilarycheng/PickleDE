//! Editable initial destinations. Changing a preference never moves an existing window.
use crate::{
    config::workspace_defaults::{Destination, LIMIT, valid_id},
    ui::{self, Model},
};
use gtk::prelude::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const KEY: &str = "/app_workspaces";

fn update(model: &Model, app: &str, workspace: Option<Value>) {
    let mut map = model.get(KEY, json!({}));
    if let Some(n) = workspace {
        map[app] = n;
    } else if let Some(entries) = map.as_object_mut() {
        entries.remove(app);
        if entries.is_empty() {
            map = Value::Null;
        }
    }
    model.set(KEY, map);
}

fn choice(selected: u32) -> gtk::DropDown {
    let menu = gtk::DropDown::from_strings(&[
        "Workspace 1",
        "Workspace 2",
        "Workspace 3",
        "Workspace 4",
        "Workspace 5",
        "Workspace 6",
        "Workspace 7",
        "Workspace 8",
        "Workspace 9",
        "Workspace 10 (0)",
        "Auto workspace",
    ]);
    menu.set_selected(if selected == 0 { 10 } else { selected - 1 });
    menu.update_property(&[gtk::accessible::Property::Label("Default workspace")]);
    menu
}

fn encode(dest: &Destination) -> Option<Value> {
    if dest.monitor.is_none() && dest.children && !dest.lock {
        return dest.workspace.map(|ws| json!(ws));
    }
    let mut value = json!({"children":dest.children,"lock":dest.lock});
    if let Some(ws) = dest.workspace {
        value["workspace"] = json!(ws);
    }
    if let Some(name) = &dest.monitor {
        value["monitor"] = json!(name);
    }
    Destination::parse(&value).map(|_| value)
}

fn monitors(model: &Model, saved: Option<&str>) -> (gtk::DropDown, Vec<String>) {
    let mut names = Vec::new();
    let mut labels = vec!["Auto monitor".to_owned()];
    for output in model.state.borrow()["outputs"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if let (Some(name), Some(id)) = (output["name"].as_str(), output["id"].as_u64()) {
            names.push(name.to_owned());
            labels.push(format!("Monitor {id} ({name})"));
        }
    }
    let mut selected = 0;
    if let Some(name) = saved {
        if let Some(i) = names.iter().position(|n| n == name) {
            selected = i + 1;
        } else {
            names.push(name.to_owned());
            labels.push(format!("{name} (offline)"));
            selected = names.len();
        }
    }
    let menu = ui::dropdown(
        &labels.iter().map(String::as_str).collect::<Vec<_>>(),
        selected,
    );
    menu.update_property(&[gtk::accessible::Property::Label("Default monitor")]);
    (menu, names)
}

fn flags(row: &gtk::Box, children: bool, lock: bool) -> (gtk::CheckButton, gtk::CheckButton) {
    let follow = gtk::CheckButton::with_label("Follow child apps");
    follow.set_active(children);
    let pin = gtk::CheckButton::with_label("Lock");
    pin.set_active(lock);
    row.append(&follow);
    row.append(&pin);
    (follow, pin)
}

fn edit(model: &Model, app: &str, change: impl FnOnce(&mut Destination)) -> bool {
    let Some(mut dest) = Destination::parse(&model.get(KEY, json!({}))[app]) else {
        return false;
    };
    change(&mut dest);
    let Some(value) = encode(&dest) else {
        model.note("Select a workspace or monitor first.", true);
        return false;
    };
    update(model, app, Some(value));
    true
}

fn saved(model: &Model, list: &gtk::Box) {
    ui::empty(list);
    let rules = model.get(KEY, json!({}));
    let Some(entries) = rules.as_object() else {
        return;
    };
    for (id, value) in entries {
        let Some(dest) = Destination::parse(value) else {
            continue;
        };
        let controls = ui::vbox(4);
        let targets = ui::hbox(6);
        let menu = choice(dest.workspace.unwrap_or(0) as u32);
        let (monitor, names) = monitors(model, dest.monitor.as_deref());
        let (editor, app) = (model.clone(), id.clone());
        let previous = std::cell::Cell::new(menu.selected());
        menu.connect_selected_notify(move |m| {
            let i = m.selected();
            if edit(&editor, &app, |d| {
                d.workspace = (i < 10).then_some(i as usize + 1)
            }) {
                previous.set(i);
            } else {
                m.set_selected(previous.get());
            }
        });
        let (editor, app) = (model.clone(), id.clone());
        let previous = std::cell::Cell::new(monitor.selected());
        monitor.connect_selected_notify(move |m| {
            let i = m.selected();
            if edit(&editor, &app, |d| {
                d.monitor = i
                    .checked_sub(1)
                    .and_then(|n| names.get(n as usize).cloned())
            }) {
                previous.set(i);
            } else {
                m.set_selected(previous.get());
            }
        });
        targets.append(&menu);
        targets.append(&monitor);
        controls.append(&targets);
        let options = ui::hbox(6);
        let (follow, pin) = flags(&options, dest.children, dest.lock);
        let (editor, app) = (model.clone(), id.clone());
        follow.connect_toggled(move |button| {
            edit(&editor, &app, |d| d.children = button.is_active());
        });
        let (editor, app) = (model.clone(), id.clone());
        pin.connect_toggled(move |button| {
            edit(&editor, &app, |d| d.lock = button.is_active());
        });
        let remove = ui::icon("edit-delete-symbolic", &format!("Remove default for {id}"));
        remove.set_widget_name("workspace-remove");
        let (editor, app, weak) = (model.clone(), id.clone(), list.downgrade());
        remove.connect_clicked(move |_| {
            update(&editor, &app, None);
            if let Some(list) = weak.upgrade() {
                saved(&editor, &list);
            }
        });
        options.append(&remove);
        controls.append(&options);
        ui::row(list, id, "", &controls);
    }
}

pub fn section(model: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "App workspaces",
        "Choose a workspace, monitor or both for future launches. Moving a workspace moves all its windows. Lock keeps the group in place until you unlock it.",
    );
    let ids: BTreeSet<_> = model.state.borrow()["windows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| w["app_id"].as_str())
        .filter(|id| valid_id(id))
        .map(str::to_owned)
        .collect();
    let id = gtk::Entry::builder()
        .placeholder_text("Application ID or X11 class")
        .hexpand(true)
        .max_length(256)
        .width_chars(10)
        .build();
    id.set_widget_name("workspace-id");
    id.update_property(&[gtk::accessible::Property::Label(
        "Application ID or X11 class",
    )]);
    if !ids.is_empty() {
        let mut names = vec!["Choose an open app…"];
        names.extend(ids.iter().map(String::as_str));
        let open = ui::dropdown(&names, 0);
        open.set_widget_name("workspace-open");
        let entry = id.clone();
        open.connect_selected_notify(move |menu| {
            if menu.selected() != 0
                && let Some(item) = menu.selected_item().and_downcast::<gtk::StringObject>()
            {
                entry.set_text(&item.string());
                menu.set_selected(0);
            }
        });
        ui::row(
            area,
            "Open windows",
            "Pick a running app or enter its exact ID below.",
            &open,
        );
    }
    let line = ui::hbox(6);
    let current = model.state.borrow()["active"].as_u64().unwrap_or(1) as u32;
    let target = choice(current.clamp(1, 10));
    target.set_widget_name("workspace-target");
    let add = gtk::Button::with_label("Set");
    add.set_widget_name("workspace-set");
    add.set_sensitive(false);
    let button = add.downgrade();
    id.connect_changed(move |entry| {
        if let Some(button) = button.upgrade() {
            button.set_sensitive(valid_id(entry.text().as_str()));
        }
    });
    line.append(&id);

    line.append(&add);
    area.append(&line);
    let targets = ui::hbox(6);
    targets.append(&target);
    let (monitor, names) = monitors(model, None);
    monitor.set_widget_name("workspace-monitor");
    targets.append(&monitor);
    area.append(&targets);
    let options = ui::hbox(6);
    let (follow, pin) = flags(&options, true, false);
    follow.set_widget_name("workspace-children");
    pin.set_widget_name("workspace-lock");
    area.append(&options);
    let list = ui::vbox(4);
    area.append(&list);
    saved(model, &list);
    let editor = model.clone();
    add.connect_clicked(move |_| {
        let app = id.text();
        let rules = editor.get(KEY, json!({}));
        if !valid_id(&app) {
            return;
        }
        if rules
            .as_object()
            .is_some_and(|map| map.len() >= LIMIT && !map.contains_key(app.as_str()))
        {
            editor.note("Remove an app first. The limit is 128 defaults.", true);
            return;
        }
        let i = target.selected();
        let dest = Destination {
            workspace: (i < 10).then_some(i as usize + 1),
            monitor: monitor
                .selected()
                .checked_sub(1)
                .and_then(|n| names.get(n as usize).cloned()),
            children: follow.is_active(),
            lock: pin.is_active(),
        };
        let Some(value) = encode(&dest) else {
            editor.note("Select a workspace or monitor first.", true);
            return;
        };
        update(&editor, &app, Some(value));
        saved(&editor, &list);
        id.set_text("");
        editor.note("Choose Apply to save the workspace defaults.", false);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fb11_settings_round_trip_per_app_focus_without_moving_windows() {
        for policy in ["default", "keep-active"] {
            let value = json!({"workspace":4,"monitor":"DP-1","children":false,"lock":true,"focus_policy":policy});
            let dest = Destination::parse(&value).expect("valid focus policy");
            assert_eq!(encode(&dest), Some(value));
        }
        assert!(Destination::parse(&json!({"workspace":1,"focus_policy":"unknown"})).is_none());
    }

    #[test]
    fn settings_preserve_legacy_numbers_and_round_trip_monitor_rules() {
        for value in [
            json!(3),
            json!({"monitor":"DP-1","children":false,"lock":true}),
            json!({"workspace":4,"monitor":"HDMI-A-1","children":true,"lock":true}),
            json!({"workspace":2,"children":false,"lock":false}),
        ] {
            let dest = Destination::parse(&value).unwrap();
            assert_eq!(encode(&dest), Some(value));
        }
        let mut dest = Destination::parse(&json!(3)).unwrap();
        dest.workspace = None;
        assert_eq!(encode(&dest), None);
    }
}

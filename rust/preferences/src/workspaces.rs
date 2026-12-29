//! Editable initial destinations. Changing a preference never moves an existing window.
use crate::{
    config::workspace_defaults::{LIMIT, valid_id},
    ui::{self, Model},
};
use gtk::prelude::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const KEY: &str = "/app_workspaces";

fn update(model: &Model, app: &str, workspace: Option<u32>) {
    let mut map = model.get(KEY, json!({}));
    if let Some(n) = workspace {
        map[app] = json!(n);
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
    ]);
    menu.set_selected(selected.saturating_sub(1));
    menu.update_property(&[gtk::accessible::Property::Label("Default workspace")]);
    menu
}

fn saved(model: &Model, list: &gtk::Box) {
    ui::empty(list);
    let rules = model.get(KEY, json!({}));
    let Some(entries) = rules.as_object() else {
        return;
    };
    for (id, number) in entries {
        let controls = ui::hbox(6);
        let menu = choice(number.as_u64().unwrap_or(1) as u32);
        let (editor, app) = (model.clone(), id.clone());
        menu.connect_selected_notify(move |m| {
            if m.selected() < 10 {
                update(&editor, &app, Some(m.selected() + 1));
            }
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
        controls.append(&menu);
        controls.append(&remove);
        ui::row(list, id, "", &controls);
    }
}

pub fn section(model: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "App workspaces",
        "Choose where an app and its child windows open. You can still move them. Apply changes for future launches. Explicit placements and locks take priority.",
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
    line.append(&target);
    line.append(&add);
    area.append(&line);
    let list = ui::vbox(4);
    area.append(&list);
    saved(model, &list);
    let editor = model.clone();
    add.connect_clicked(move |_| {
        let app = id.text();
        let rules = editor.get(KEY, json!({}));
        if !valid_id(&app) || target.selected() >= 10 {
            return;
        }
        if rules
            .as_object()
            .is_some_and(|map| map.len() >= LIMIT && !map.contains_key(app.as_str()))
        {
            editor.note("Remove an app first. The limit is 128 defaults.", true);
            return;
        }
        update(&editor, &app, Some(target.selected() + 1));
        saved(&editor, &list);
        id.set_text("");
        editor.note("Choose Apply to save the workspace defaults.", false);
    });
}

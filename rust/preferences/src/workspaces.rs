//! Editable initial destinations. Changing a preference never moves an existing window.
use crate::{
    config::workspace_defaults::{AppRule as Destination, FocusPolicy, LIMIT, valid_id},
    ui::{self, Model},
};
use gtk::prelude::*;
use serde_json::{Value, json};
use std::rc::Rc;
mod catalog;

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
    if !dest.follow_on_launch
        && dest.focus_policy.is_none()
        && dest.monitor.is_none()
        && dest.children
        && !dest.lock
    {
        return dest.workspace.map(|ws| json!(ws));
    }
    let mut value = if dest.monitor.is_none() && dest.workspace.is_none() {
        json!({})
    } else {
        json!({"children":dest.children,"lock":dest.lock})
    };
    if dest.follow_on_launch && (dest.workspace.is_some() || dest.monitor.is_some()) {
        value["follow_on_launch"] = json!(true);
    }
    if let Some(policy) = dest.focus_policy {
        value["focus_policy"] = json!(match policy {
            FocusPolicy::Default => "default",
            FocusPolicy::KeepActive => "keep-active",
        });
    }
    if let Some(ws) = dest.workspace {
        value["workspace"] = json!(ws);
    }
    if let Some(name) = &dest.monitor {
        value["monitor"] = json!(name);
    }
    Destination::parse(&value).map(|_| value)
}

fn focus_menu(row: &gtk::Box, policy: Option<FocusPolicy>) -> gtk::DropDown {
    let menu = ui::dropdown(
        &["Default", "Keep Active"],
        usize::from(policy == Some(FocusPolicy::KeepActive)),
    );
    menu.update_property(&[gtk::accessible::Property::Label("Focus policy")]);
    menu.set_tooltip_text(Some("Keep Active retains the active appearance on another workspace. Keyboard and mouse focus still move."));
    row.append(&gtk::Label::new(Some("Focus policy")));
    row.append(&menu);
    menu
}

fn selected_policy(menu: &gtk::DropDown) -> FocusPolicy {
    if menu.selected() == 1 {
        FocusPolicy::KeepActive
    } else {
        FocusPolicy::Default
    }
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

fn flags(
    row: &gtk::Box,
    workspace: &gtk::DropDown,
    monitor: &gtk::DropDown,
    children: bool,
    lock: bool,
    switch: bool,
) -> (gtk::CheckButton, gtk::CheckButton, gtk::CheckButton) {
    let follow = gtk::CheckButton::with_label("Follow child apps");
    follow.set_active(children);
    let pin = gtk::CheckButton::with_label("Lock");
    pin.set_active(lock);
    row.append(&follow);
    row.append(&pin);
    let jump = gtk::CheckButton::with_label("Follow on Launch");
    jump.set_tooltip_text(Some(
        "Switch to the destination workspace when this app opens.",
    ));
    jump.set_active(switch);
    row.append(&jump);
    // A focus-only rule has no placement to lock or pass to children.
    let update = {
        let (ws, output) = (workspace.downgrade(), monitor.downgrade());
        let (follow, pin, jump) = (follow.clone(), pin.clone(), jump.clone());
        move |_: &gtk::DropDown| {
            if let (Some(ws), Some(output)) = (ws.upgrade(), output.upgrade()) {
                let enabled = ws.selected() < 10 || output.selected() != 0;
                follow.set_sensitive(enabled);
                pin.set_sensitive(enabled);
                jump.set_sensitive(enabled);
            }
        }
    };
    update(workspace);
    workspace.connect_selected_notify(update.clone());
    monitor.connect_selected_notify(update);
    (follow, pin, jump)
}

fn edit(model: &Model, app: &str, change: impl FnOnce(&mut Destination)) -> bool {
    let Some(mut dest) = Destination::parse(&model.get(KEY, json!({}))[app]) else {
        return false;
    };
    change(&mut dest);
    let Some(value) = encode(&dest) else {
        model.note("Select a workspace, monitor or Keep Active first.", true);
        return false;
    };
    update(model, app, Some(value));
    true
}

fn saved(model: &Model, list: &gtk::Box, apps: &Rc<Vec<catalog::App>>) {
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
        let (follow, pin, jump) = flags(
            &options,
            &menu,
            &monitor,
            dest.children,
            dest.lock,
            dest.follow_on_launch,
        );
        let (editor, app) = (model.clone(), id.clone());
        jump.connect_toggled(move |button| {
            edit(&editor, &app, |d| d.follow_on_launch = button.is_active());
        });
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
        let catalog = apps.clone();
        remove.connect_clicked(move |_| {
            update(&editor, &app, None);
            if let Some(list) = weak.upgrade() {
                saved(&editor, &list, &catalog);
            }
        });
        controls.append(&options);
        let focus_row = ui::hbox(6);
        let policy = focus_menu(&focus_row, dest.focus_policy);
        let (editor, app) = (model.clone(), id.clone());
        policy.connect_selected_notify(move |menu| {
            edit(&editor, &app, |d| {
                d.focus_policy = Some(selected_policy(menu))
            });
        });
        focus_row.append(&remove);
        controls.append(&focus_row);
        let info = apps.iter().find(|app| app.key == *id);
        let row = ui::row(
            list,
            info.map_or(id.as_str(), |app| &app.name),
            "",
            &controls,
        );
        if let Some(app) = info {
            row.prepend(&gtk::Image::from_gicon(&app.icon));
        }
    }
}

pub fn section(model: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "App workspaces",
        "Choose an app and its destination, then click Apply. To set up several apps before applying, use Add to list.",
    );
    let apps = Rc::new(catalog::entries(model));
    let open = catalog::picker(&apps);
    open.update_property(&[gtk::accessible::Property::Label("Application")]);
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
    let current = model.state.borrow()["active"].as_u64().unwrap_or(1) as u32;
    let target = choice(current.clamp(1, 10));
    target.set_widget_name("workspace-target");
    let add = gtk::Button::with_label("Add to list");
    add.set_tooltip_text(Some(
        "Keep this choice and select another app. Apply saves the whole list.",
    ));
    add.set_widget_name("workspace-set");
    add.set_sensitive(false);
    let button = add.downgrade();
    id.connect_changed(move |entry| {
        if let Some(button) = button.upgrade() {
            button.set_sensitive(valid_id(entry.text().as_str()));
        }
    });
    area.append(&open);
    let advanced = gtk::CheckButton::with_label("Advanced · Application ID or X11 class");
    advanced
        .bind_property("active", &id, "visible")
        .sync_create()
        .build();
    area.append(&advanced);
    area.append(&id);
    let targets = ui::hbox(6);
    targets.append(&target);
    let (monitor, names) = monitors(model, None);
    monitor.set_widget_name("workspace-monitor");
    targets.append(&monitor);
    area.append(&targets);
    let options = ui::hbox(6);
    let (follow, pin, jump) = flags(&options, &target, &monitor, true, false, false);
    jump.set_widget_name("workspace-follow-on-launch");
    follow.set_widget_name("workspace-children");
    pin.set_widget_name("workspace-lock");
    area.append(&options);
    let focus_row = ui::hbox(6);
    let policy = focus_menu(&focus_row, None);
    policy.set_widget_name("workspace-focus-policy");
    area.append(&focus_row);
    area.append(&add);
    let list = ui::vbox(4);
    area.append(&list);
    saved(model, &list, &apps);
    {
        let (items, entry) = (apps.clone(), id.clone());
        let (editor, ws, output) = (model.clone(), target.clone(), monitor.clone());
        let (children, lock, switch, focus) =
            (follow.clone(), pin.clone(), jump.clone(), policy.clone());
        let names = names.clone();
        open.connect_selected_notify(move |menu| {
            let Some(app) = menu
                .selected()
                .checked_sub(1)
                .and_then(|n| items.get(n as usize))
            else {
                entry.set_text("");
                return;
            };
            entry.set_text(&app.key);
            let rules = editor.get(KEY, json!({}));
            let dest = Destination::parse(&rules[&app.key]);
            let dest = dest.as_ref();
            ws.set_selected(dest.map_or(current.clamp(1, 10) - 1, |d| {
                d.workspace.map_or(10, |w| w as u32 - 1)
            }));
            output.set_selected(
                dest.and_then(|d| d.monitor.as_ref())
                    .and_then(|m| names.iter().position(|n| n == m))
                    .map_or(0, |i| i as u32 + 1),
            );
            children.set_active(dest.is_none_or(|d| d.children));
            lock.set_active(dest.is_some_and(|d| d.lock));
            switch.set_active(dest.is_some_and(|d| d.follow_on_launch));
            focus.set_selected(u32::from(
                dest.is_some_and(|d| d.focus_policy == Some(FocusPolicy::KeepActive)),
            ));
        });
    }
    let editor = model.clone();
    let stage: Rc<dyn Fn() -> bool> = Rc::new(move || {
        let app = id.text();
        if app.is_empty() {
            return true;
        }
        let rules = editor.get(KEY, json!({}));
        if !valid_id(&app) {
            editor.note("Enter a valid application ID or X11 class.", true);
            return false;
        }
        if rules
            .as_object()
            .is_some_and(|map| map.len() >= LIMIT && !map.contains_key(app.as_str()))
        {
            editor.note("Remove an app first. The limit is 128 defaults.", true);
            return false;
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
            follow_on_launch: jump.is_sensitive() && jump.is_active(),
            focus_policy: (policy.selected() == 1
                || rules[app.as_str()].get("focus_policy").is_some())
            .then(|| selected_policy(&policy)),
        };
        let Some(value) = encode(&dest) else {
            editor.note("Select a workspace, monitor or Keep Active first.", true);
            return false;
        };
        update(&editor, &app, Some(value));
        saved(&editor, &list, &apps);
        open.set_selected(0);
        id.set_text("");
        true
    });
    model.workspace_form.replace(Some(Rc::downgrade(&stage)));
    let editor = model.clone();
    add.connect_clicked(move |_| {
        if stage() {
            editor.note(
                "Added to the list. Choose another app or click Apply to save.",
                false,
            );
        }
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

#[cfg(test)]
mod follow_tests {
    use super::*;

    #[test]
    fn aw18_follow_on_launch_round_trips_without_changing_child_policy() {
        for follow in [false, true] {
            let value =
                json!({"workspace":10,"children":false,"lock":true,"follow_on_launch":follow});
            let parsed = Destination::parse(&value).expect("valid Follow on Launch choice");
            let saved = encode(&parsed).unwrap();
            assert_eq!(saved["workspace"], 10);
            assert_eq!(saved["children"], false);
            assert_eq!(saved["lock"], true);
            assert_eq!(saved["follow_on_launch"].as_bool().unwrap_or(false), follow);
        }
        for bad in [json!("true"), json!(1), Value::Null] {
            assert!(Destination::parse(&json!({"workspace":10,"follow_on_launch":bad})).is_none());
        }
    }
}

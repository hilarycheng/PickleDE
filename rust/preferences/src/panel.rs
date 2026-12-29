//! Native panel preferences. Saved widget IDs stay compatible with existing desktop.json profiles.
mod radio;
use crate::{
    config,
    pages::{paint, rect},
    theme,
    ui::{self, Model},
};
use anyhow::{Result, ensure};
use gtk::{gdk, glib, prelude::*};
use serde_json::{Value, json};
use std::{collections::HashSet, fs};

const SECTIONS: [&str; 3] = ["modules-left", "modules-center", "modules-right"];
const LANES: [&str; 3] = ["Left", "Center", "Right"];
const MONITORS: [(&str, &str, &str, &str); 11] = [
    (
        "tibo",
        "custom/tibo",
        "Tibo",
        "Latest post and unread status",
    ),
    (
        "codex",
        "custom/codex",
        "Codex usage",
        "Remaining usage and reset times",
    ),
    (
        "network",
        "custom/eno1_io",
        "Network I/O",
        "Upload and download rates",
    ),
    ("disk", "custom/md_io", "Disk I/O", "Read and write rates"),
    (
        "gpu",
        "custom/amdgpu",
        "GPU",
        "Usage, memory and temperature",
    ),
    (
        "cpu",
        "custom/cpu_stats",
        "CPU details",
        "CPU frequency, load and I/O wait",
    ),
    (
        "temperature",
        "custom/cpu_temp",
        "Temperature",
        "CPU temperature and fan speeds",
    ),
    (
        "memory",
        "custom/memory_info",
        "Memory details",
        "Used memory, cache and swap",
    ),
    (
        "ping",
        "custom/ping",
        "Gateway ping",
        "Latency to the default gateway",
    ),
    (
        "volume",
        "custom/volume",
        "Volume",
        "Playback level and mute controls",
    ),
    (
        "weather",
        "custom/weather",
        "Weather",
        "Hong Kong weather and forecast",
    ),
];
const WIDGETS: [(&str, &str); 17] = [
    ("custom/start", "Launcher"),
    ("custom/workspace", "Switcher"),
    ("sway/workspaces", "Workspaces"),
    ("clock", "Clock"),
    ("cpu", "CPU"),
    ("memory", "RAM"),
    ("disk", "Storage"),
    ("battery", "Battery"),
    ("backlight", "Brightness"),
    ("mpris", "Media controls"),
    ("radio", "Hong Kong radio"),
    ("tray", "Tray"),
    ("network", "Network"),
    ("bluetooth", "Bluetooth"),
    ("pulseaudio", "Audio"),
    ("custom/settings", "Settings"),
    ("custom/power", "Session"),
];
const OPTIONAL: [(&str, &str, &str); 5] = [
    ("clock", "Clock", "Time and date"),
    ("tray", "System tray", "Icons from running applications"),
    ("network", "Network", "Wired and Wi-Fi status"),
    ("bluetooth", "Bluetooth", "Devices and connections"),
    ("pulseaudio", "Audio", "Volume and mute control"),
];
type Order = [Vec<&'static str>; 3];

fn key(id: &str) -> Option<&'static str> {
    let id = match id {
        "start" => "custom/start",
        "workspaces" => "sway/workspaces",
        "workspace" => "custom/workspace",
        "settings" => "custom/settings",
        "power" => "custom/power",
        "tibo" => "custom/tibo",
        "codex" => "custom/codex",
        "traffic" => "custom/eno1_io",
        "storage" => "custom/md_io",
        "gpu" => "custom/amdgpu",
        "load" => "custom/cpu_stats",
        "temperature" => "custom/cpu_temp",
        "memory_info" => "custom/memory_info",
        "ping" => "custom/ping",
        "volume" => "custom/volume",
        "weather" => "custom/weather",
        other => other,
    };
    WIDGETS
        .iter()
        .map(|item| item.0)
        .chain(MONITORS.iter().map(|item| item.1))
        .find(|k| *k == id)
}
fn title(id: &str) -> &'static str {
    WIDGETS
        .iter()
        .find(|w| w.0 == id)
        .map(|w| w.1)
        .or_else(|| MONITORS.iter().find(|m| m.1 == id).map(|m| m.2))
        .unwrap_or("Widget")
}
fn list(value: &Value) -> impl Iterator<Item = &str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

pub fn validate(panel: &Value) -> Result<()> {
    if panel.is_null() {
        return Ok(());
    }
    ensure!(panel.is_object(), "Invalid panel settings");
    if let Some(positions) = panel.get("positions") {
        let mut seen = HashSet::new();
        let map = positions
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("Invalid panel positions"))?;
        for (section, widgets) in map {
            ensure!(
                SECTIONS.contains(&section.as_str()) && widgets.is_array(),
                "Unknown panel section"
            );
            for item in widgets.as_array().unwrap() {
                ensure!(
                    item.as_str()
                        .and_then(key)
                        .is_some_and(|id| seen.insert(id)),
                    "Choose each panel widget only once"
                );
            }
        }
    }
    if let Some(monitors) = panel.get("monitors") {
        let mut seen = HashSet::new();
        ensure!(
            monitors.as_array().is_some_and(|ids| ids.iter().all(|v| v
                .as_str()
                .is_some_and(|name| MONITORS.iter().any(|m| m.0 == name) && seen.insert(name)))),
            "Invalid panel monitor selection"
        );
    }
    if let Some(dev) = panel.get("interface") {
        let name = dev.as_str().unwrap_or_default();
        ensure!(
            (1..=15).contains(&name.len())
                && !name.starts_with(['.', '-'])
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
            "Invalid network interface"
        );
    }
    Ok(())
}

fn visible(opts: &Value) -> Order {
    let p = &opts["panel"];
    let mut rows: Order = Default::default();
    if p["workspace_buttons"] == true || p["workspace_only"] == true {
        rows[0].push("sway/workspaces");
    }
    if p["workspace_only"] != true {
        rows[0].extend(["custom/start", "custom/workspace"]);
    }
    let hidden = |id: &str| list(&opts["hidden_modules"]).any(|v| v == id);
    for name in list(&p["monitors"]) {
        if let Some(m) = MONITORS.iter().find(|m| m.0 == name) {
            rows[2].push(m.1);
        }
    }
    if !hidden("clock") {
        let compact =
            p["monitor_style"] == "compact" || (p["style"] == "compact" && !rows[2].is_empty());
        rows[if compact { 2 } else { 1 }].push("clock");
    }
    for (id, enabled, replaced) in [
        ("cpu", true, "custom/cpu_stats"),
        ("memory", true, "custom/memory_info"),
        ("disk", false, "custom/md_io"),
        ("battery", false, ""),
        ("backlight", false, ""),
        ("mpris", false, ""),
        ("radio", true, ""),
        ("tray", true, ""),
        ("network", true, "custom/eno1_io"),
        ("bluetooth", true, ""),
        ("pulseaudio", true, "custom/volume"),
    ] {
        if !hidden(id) && !rows[2].contains(&replaced) && p[id].as_bool().unwrap_or(enabled) {
            rows[2].push(id);
        }
    }
    rows[2].extend(["custom/settings", "custom/power"]);
    rows
}

fn positions(opts: &Value, include_disabled: bool) -> Order {
    let active = visible(opts);
    let mut seen = HashSet::new();
    let mut order: Order = Default::default();
    for (i, section) in SECTIONS.iter().enumerate() {
        for id in list(&opts["panel"]["positions"][section]).filter_map(key) {
            if (include_disabled || active.iter().any(|v| v.contains(&id))) && seen.insert(id) {
                order[i].push(id);
            }
        }
    }
    for (i, items) in active.into_iter().enumerate() {
        order[i].extend(items.into_iter().filter(|id| seen.insert(*id)));
    }
    order
}

fn move_widget(opts: &mut Value, id: &str, section: usize, anchor: Option<(&str, bool)>) -> bool {
    let Some(id) = key(id) else { return false };
    if section >= SECTIONS.len() || !visible(opts).iter().any(|v| v.contains(&id)) {
        return false;
    }
    let mut order = positions(opts, true);
    for lane in &mut order {
        lane.retain(|&x| x != id);
    }
    let target = &mut order[section];
    let index = if let Some((at, after)) = anchor {
        let Some(i) = target.iter().position(|item| *item == at) else {
            return false;
        };
        i + usize::from(after)
    } else {
        target.len()
    };
    target.insert(index, id);
    let mut saved = json!({});
    for (section, row) in SECTIONS.into_iter().zip(order) {
        saved[section] = json!(row);
    }
    opts["panel"]["positions"] = saved;
    true
}

fn preset(opts: &mut Value) {
    let mut panel = opts["panel"].clone();
    let ids: Vec<_> = MONITORS.iter().map(|m| m.0).collect();
    let mut order: Vec<_> = MONITORS.iter().map(|m| m.1).collect();
    order.extend(["clock", "tray", "custom/settings", "custom/power"]);
    for (key, value) in [
        ("style", json!("compact")),
        ("monitor_style", json!("compact")),
        ("clock_format", json!("long")),
        ("workspace_buttons", json!(true)),
        ("workspace_only", json!(true)),
        ("monitors", json!(ids)),
        (
            "positions",
            json!({"modules-left":["sway/workspaces"],"modules-center":[],"modules-right":order}),
        ),
    ] {
        panel[key] = value;
    }
    opts["panel"] = panel;
    opts["hidden_modules"] = json!(["bluetooth"]);
}

fn sample(ui: &Model, area: &gtk::Box) -> gtk::DrawingArea {
    let preview = gtk::DrawingArea::builder()
        .content_height(55)
        .hexpand(true)
        .build();
    let light = crate::appearance::light();
    preview.set_draw_func(glib::clone!(
        #[strong]
        ui,
        move |_, cr, w, h| {
            let draft = ui.draft.borrow();
            let tuning = &draft["panel"];
            let colors = tuning["theme"]
                .as_str()
                .filter(|k| !k.is_empty())
                .and_then(|name| theme::available(&draft).remove(name))
                .unwrap_or_else(|| theme::selected(&draft, light));
            let [base, text, accent, surface] = colors;
            let order = positions(&draft, false);
            let w = w as f64;
            let h = h as f64;
            let radius = tuning["radius"].as_f64().unwrap_or(0.);
            let height = tuning["height"].as_f64().unwrap_or(30.).clamp(22., h - 4.);
            let top = (h - height) * 0.5;
            rect(cr, &surface, 0., 0., w, h, 10.);
            rect(cr, &base, 0., top, w, height, radius);
            cr.set_font_size(
                tuning["font_size"]
                    .as_f64()
                    .unwrap_or(13.)
                    .min(height * 0.64),
            );
            let mut positions = [8., w * 0.5, w - 8.];
            for i in [0, 2, 1] {
                let mut ids = order[i].clone();
                if i == 2 {
                    ids.reverse();
                }
                for item in ids {
                    let label = match item {
                        "sway/workspaces" => "1   2   3   4   5",
                        "custom/start" => "▦",
                        "custom/workspace" => "1  ▾",
                        "clock" => match tuning["clock_format"].as_str() {
                            Some("short") => "12:45",
                            Some("date") => "Mon 2026-12-21  12:45",
                            _ => "Mon 2026-12-21  12:45:30",
                        },
                        "custom/settings" => "⚙",
                        "custom/power" => "⏻",
                        "tray" => "●  ●",
                        "radio" => "Radio",
                        "cpu" | "custom/cpu_stats" => "CPU 18%",
                        "memory" | "custom/memory_info" => "RAM 44%",
                        "pulseaudio" | "custom/volume" => "Vol 50%",
                        "custom/codex" => "Codex 73%",
                        "custom/tibo" => "Tibo ●",
                        "custom/ping" => "12 ms",
                        other => title(other),
                    };
                    let Ok(extent) = cr.text_extents(label) else {
                        continue;
                    };
                    let graph = tuning["charts"] != false
                        && matches!(
                            item,
                            "cpu" | "custom/cpu_stats" | "memory" | "custom/memory_info"
                        );
                    let size = extent.x_advance() + 13. + if graph { 30. } else { 0. };
                    let x = match i {
                        2 => positions[i] - size,
                        1 => positions[i] - size / 2.,
                        _ => positions[i],
                    };
                    if (i != 0 && x < positions[0]) || x + size > positions[2] + 1. {
                        break;
                    }
                    if tuning["style"] != "classic" {
                        rect(
                            cr,
                            &surface,
                            x,
                            top + 3.,
                            size - 2.,
                            height - 6.,
                            radius.min(6.),
                        );
                    }
                    paint(cr, if i == 0 { &accent } else { &text });
                    cr.move_to(x + 5., h * 0.5 + extent.height() * 0.5);
                    let _ = cr.show_text(label);
                    if graph {
                        paint(cr, &accent);
                        cr.set_line_width(1.5);
                        let readings = if matches!(item, "cpu" | "custom/cpu_stats") {
                            [2., 6., 3., 10., 5., 9., 4., 2.]
                        } else {
                            [5., 6., 6., 7., 5., 5., 4., 5.]
                        };
                        for (j, level) in readings.iter().enumerate() {
                            cr.line_to(x + size - 32. + 3.4 * j as f64, h * 0.5 + 5. - level);
                        }
                        let _ = cr.stroke();
                    }
                    positions[i] += if i == 2 { -size } else { size };
                }
            }
        }
    ));
    area.append(&preview);
    preview
}

fn drag_target(
    ui: &Model,
    widget: &impl IsA<gtk::Widget>,
    section: usize,
    anchor: Option<&'static str>,
    host: &gtk::Box,
) {
    let target = gtk::DropTarget::new(String::static_type(), gdk::DragAction::MOVE);
    target.connect_drop(glib::clone!(
        #[strong]
        ui,
        #[weak]
        host,
        #[upgrade_or]
        false,
        move |target, value, x, _| {
            let Ok(id) = value.get::<String>() else {
                return false;
            };
            let anchor = anchor.map(|at| {
                (
                    at,
                    x > target.widget().map_or(0, |w| w.width()) as f64 * 0.5,
                )
            });
            let moved = move_widget(&mut ui.draft.borrow_mut(), &id, section, anchor);
            if moved {
                glib::idle_add_local_once(glib::clone!(
                    #[strong]
                    ui,
                    #[weak]
                    host,
                    move || arrange(&ui, &host)
                ));
            }
            moved
        }
    ));
    widget.add_controller(target);
}

fn editor_title(ui: &Model, area: &gtk::Box, title: &str, detail: &str) {
    ui::empty(area);
    let back = ui::button(
        "‹  Panel",
        glib::clone!(
            #[strong]
            ui,
            move || ui.refresh()
        ),
    );
    back.set_halign(gtk::Align::Start);
    area.append(&back);
    ui::heading(area, title, detail);
    if let Some(scroll) = area
        .ancestor(gtk::ScrolledWindow::static_type())
        .and_downcast::<gtk::ScrolledWindow>()
    {
        scroll.vadjustment().set_value(0.);
    }
}

fn arrange(ui: &Model, area: &gtk::Box) {
    editor_title(
        ui,
        area,
        "Arrange widgets",
        "Drag a widget before or after another, or drop it into a section. Click a widget for keyboard controls.",
    );
    sample(ui, area);
    let order = positions(&ui.draft.borrow(), false);
    let details = ui::vbox(6);
    for (i, lane) in order.iter().enumerate() {
        area.append(&ui::label(LANES[i], "heading"));
        let box_ = ui::vbox(4);
        box_.add_css_class("lane");
        box_.set_widget_name(SECTIONS[i]);
        drag_target(ui, &box_, i, None, area);
        let flow = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .min_children_per_line(1)
            .max_children_per_line(16)
            .build();
        if lane.is_empty() {
            box_.append(&ui::label("Drop widgets here", "muted"));
        }
        for (j, &id) in lane.iter().enumerate() {
            let chip = gtk::Button::with_label(title(id));
            chip.add_css_class("chip");
            chip.set_widget_name(id);
            chip.set_tooltip_text(Some("Drag to reposition or click for move controls"));
            let drag = gtk::DragSource::builder()
                .actions(gdk::DragAction::MOVE)
                .build();
            drag.connect_prepare(move |_, _, _| {
                Some(gdk::ContentProvider::for_value(&id.to_value()))
            });
            drag.connect_drag_begin(glib::clone!(
                #[weak]
                chip,
                move |source, _| source.set_icon(
                    Some(&gtk::WidgetPaintable::new(Some(&chip))),
                    8,
                    8
                )
            ));
            chip.add_controller(drag);
            drag_target(ui, &chip, i, Some(id), area);
            let lane = lane.clone();
            chip.connect_clicked(glib::clone!(
                #[weak]
                area,
                #[weak]
                details,
                #[strong]
                ui,
                move |_| {
                    ui::empty(&details);
                    let row = ui::hbox(6);
                    let select = ui::dropdown(&LANES, i);
                    select.connect_selected_notify(glib::clone!(
                        #[weak]
                        area,
                        #[strong]
                        ui,
                        move |menu| {
                            move_widget(
                                &mut ui.draft.borrow_mut(),
                                id,
                                menu.selected() as usize,
                                None,
                            );
                            arrange(&ui, &area);
                        }
                    ));
                    row.append(&select);
                    for (symbol, after) in
                        [("go-previous-symbolic", false), ("go-next-symbolic", true)]
                    {
                        let arrow =
                            ui::icon(symbol, if after { "Move later" } else { "Move earlier" });
                        let at = if after {
                            lane.get(j + 1)
                        } else {
                            j.checked_sub(1).and_then(|i| lane.get(i))
                        }
                        .copied();
                        arrow.set_sensitive(at.is_some());
                        arrow.connect_clicked(glib::clone!(
                            #[strong]
                            ui,
                            #[weak]
                            area,
                            move |_| if let Some(at) = at {
                                move_widget(&mut ui.draft.borrow_mut(), id, i, Some((at, after)));
                                arrange(&ui, &area);
                            }
                        ));
                        row.append(&arrow);
                    }
                    ui::row(
                        &details,
                        title(id),
                        "Move to a section or reposition.",
                        &row,
                    );
                }
            ));
            flow.insert(&chip, -1);
        }
        box_.append(&flow);
        area.append(&box_);
    }
    area.append(&details);
    let reset = ui::button(
        "Reset positions",
        glib::clone!(
            #[strong]
            ui,
            #[weak]
            area,
            move || {
                ui.set("/panel/positions", Value::Null);
                arrange(&ui, &area);
            }
        ),
    );
    reset.set_halign(gtk::Align::Start);
    area.append(&reset);
}

fn monitors(ui: &Model, area: &gtk::Box) {
    editor_title(
        ui,
        area,
        "System monitors",
        "Select readings and change their order. Tibo, weather and Codex need a monitor provider. These feeds and ping may use the network. Codex may access your account.",
    );
    sample(ui, area);
    let actions = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .min_children_per_line(1)
        .max_children_per_line(3)
        .build();
    for (caption, ids) in [
        (
            "All monitors",
            MONITORS.iter().map(|m| m.0).collect::<Vec<_>>(),
        ),
        (
            "Local only",
            vec![
                "network",
                "disk",
                "gpu",
                "cpu",
                "temperature",
                "memory",
                "volume",
            ],
        ),
        ("Clear monitors", vec![]),
    ] {
        let select = ui::button(
            caption,
            glib::clone!(
                #[weak]
                area,
                #[strong]
                ui,
                move || {
                    ui.set("/panel/monitors", json!(ids));
                    ui.set("/panel/positions", Value::Null);
                    monitors(&ui, &area);
                }
            ),
        );
        actions.insert(&select, -1);
    }
    area.append(&actions);
    let mut sorted = MONITORS;
    let selected = config::strings(&ui.draft.borrow()["panel"]["monitors"]);
    sorted.sort_by_key(|entry| {
        selected
            .iter()
            .position(|id| id == entry.0)
            .unwrap_or(MONITORS.len())
    });
    for (i, (id, widget, title, detail)) in sorted.into_iter().enumerate() {
        let actions = ui::hbox(4);
        let active = selected.iter().any(|s| s == id);
        let toggle = gtk::Switch::builder()
            .active(active)
            .valign(gtk::Align::Center)
            .build();
        toggle.set_widget_name(&format!("monitor-{id}"));
        toggle.connect_active_notify(glib::clone!(
            #[strong]
            ui,
            #[weak]
            area,
            move |w| {
                config::toggle(
                    &mut ui.draft.borrow_mut()["panel"]["monitors"],
                    id,
                    w.is_active(),
                );
                monitors(&ui, &area);
            }
        ));
        for (icon, up) in [("go-up-symbolic", true), ("go-down-symbolic", false)] {
            let arrow = ui::icon(icon, if up { "Move earlier" } else { "Move later" });
            let other = if up { i.checked_sub(1) } else { Some(i + 1) }
                .filter(|&j| active && j < selected.len());
            arrow.set_sensitive(other.is_some());
            arrow.connect_clicked(glib::clone!(
                #[strong]
                ui,
                #[weak]
                area,
                move |_| {
                    if let Some(j) = other {
                        let mut opts = ui.draft.borrow_mut();
                        let peer = sorted[j].1;
                        let lanes = positions(&opts, false);
                        if let Some(lane) = lanes.iter().position(|row| row.contains(&peer)) {
                            move_widget(&mut opts, widget, lane, Some((peer, !up)));
                        }
                        if let Some(values) = opts["panel"]["monitors"].as_array_mut()
                            && i < values.len()
                            && j < values.len()
                        {
                            values.swap(i, j);
                        }
                        drop(opts);
                        monitors(&ui, &area);
                    }
                }
            ));
            actions.append(&arrow);
        }
        actions.append(&toggle);
        ui::row(area, title, detail, &actions).add_css_class("compact");
    }
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Panel",
        "Choose widgets, move them between sections and customize the top bar.",
    );
    let preview = sample(ui, area);
    let choices = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .min_children_per_line(1)
        .max_children_per_line(3)
        .column_spacing(6)
        .build();
    let order = ui::button(
        "Arrange widgets",
        glib::clone!(
            #[strong]
            ui,
            #[weak]
            area,
            move || arrange(&ui, &area)
        ),
    );
    order.set_widget_name("arrange-widgets");
    let readings = ui::button(
        "System monitors",
        glib::clone!(
            #[strong]
            ui,
            #[weak]
            area,
            move || monitors(&ui, &area)
        ),
    );
    let load = ui::button(
        "Load Sway layout",
        glib::clone!(
            #[strong]
            ui,
            move || {
                preset(&mut ui.draft.borrow_mut());
                ui.refresh();
                ui.note("Review the 11 monitors before applying. Tibo, weather and Codex need a monitor provider. These feeds and ping may use the network. Codex may access your account.",false);
            }
        ),
    );
    for widget in [order, readings, load] {
        choices.insert(&widget, -1);
    }
    area.append(&choices);

    let style = ui.choice(
        area,
        "/panel/style",
        "Style",
        "Choose a panel density.",
        &[
            ("studio", "Studio"),
            ("compact", "Compact"),
            ("classic", "Classic"),
        ],
    );
    let clock = ui.choice(
        area,
        "/panel/clock_format",
        "Clock format",
        "Date and time shown in the panel.",
        &[
            ("long", "Date + seconds"),
            ("date", "Date + minutes"),
            ("short", "Time only"),
        ],
    );
    ui.switch(
        area,
        "/hk_holidays",
        "Hong Kong holidays",
        "Opening the calendar checks 1823 for public holidays at most once a day. Saved dates work offline.",
        false,
    );
    let monitor_style = ui.choice(
        area,
        "/panel/monitor_style",
        "Monitor style",
        "Choose the appearance of system readings.",
        &[("theme", "Follow panel"), ("compact", "Compact black")],
    );
    let mut options = vec![(json!(""), "Follow desktop".to_string())];
    options.extend(
        theme::available(&ui.draft.borrow())
            .keys()
            .map(|k| (json!(k), k.to_string())),
    );
    let palette = ui.choose(
        area,
        "/panel/theme",
        "Panel theme",
        "Keep a separate palette or use the desktop theme.",
        json!(""),
        options,
    );
    for menu in [style, clock, monitor_style, palette] {
        menu.connect_selected_notify(glib::clone!(
            #[weak]
            preview,
            move |_| preview.queue_draw()
        ));
    }
    ui.choice(
        area,
        "/panel/icons",
        "Icons",
        "Choose how controls and readings appear.",
        &[
            ("actions", "Action icons"),
            ("text", "Text"),
            ("both", "Icons and text"),
            ("icons", "Icons only"),
        ],
    );
    ui.choice(
        area,
        "/panel/launcher_icon",
        "Launcher icon",
        "Symbol for the application menu.",
        &[("grid", "Grid"), ("diamond", "Diamond"), ("menu", "Menu")],
    );
    let numbers = gtk::Switch::builder()
        .active(
            ui.get("/panel/workspace_buttons", json!(false)) == true
                || ui.get("/panel/workspace_only", json!(false)) == true,
        )
        .build();
    numbers.set_widget_name("panel/workspace_buttons");
    ui::row(
        area,
        "Workspace buttons",
        "Show numbered buttons. Workspace ten appears as 0.",
        &numbers,
    );
    numbers.connect_active_notify(glib::clone!(
        #[strong]
        ui,
        move |w| ui.set("/panel/workspace_buttons", json!(w.is_active()))
    ));
    let only = ui.switch(
        area,
        "/panel/workspace_only",
        "Buttons only on the left",
        "Hide the launcher icon and current workspace menu.",
        false,
    );
    only.connect_active_notify(glib::clone!(
        #[weak]
        numbers,
        #[strong]
        ui,
        move |w| {
            if w.is_active() {
                numbers.set_active(true);
            }
            ui.set("/panel/workspace_buttons", json!(numbers.is_active()));
        }
    ));
    numbers.connect_active_notify(glib::clone!(
        #[weak]
        only,
        move |w| if !w.is_active() {
            only.set_active(false);
        }
    ));
    for toggle in [numbers, only] {
        toggle.connect_active_notify(glib::clone!(
            #[weak]
            preview,
            move |_| preview.queue_draw()
        ));
    }
    ui.choose(
        area,
        "/panel/tooltip_delay",
        "Tooltip delay",
        "Choose when details appear after hover.",
        json!(200),
        [100, 200, 400, 700, 0]
            .map(|ms| {
                (
                    json!(ms),
                    if ms == 0 {
                        "Off".into()
                    } else {
                        format!("{ms} ms")
                    },
                )
            })
            .to_vec(),
    );
    ui.choose(
        area,
        "/panel/volume_step",
        "Volume step",
        "Hardware keys and panel scrolling.",
        json!(5),
        [1, 2, 5, 10].map(|n| (json!(n), format!("{n}%"))).to_vec(),
    );
    let mut interfaces = vec![(json!("auto"), "Default route".to_string())];
    let mut names: Vec<_> = fs::read_dir("/sys/class/net")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|dev| dev.file_name().into_string().ok())
        .filter(|s| s != "lo")
        .collect();
    if let Some(id) = ui.draft.borrow()["panel"]["interface"]
        .as_str()
        .filter(|s| *s != "auto")
    {
        names.push(id.into());
    }
    names.sort();
    names.dedup();
    interfaces.extend(names.into_iter().map(|name| (json!(name), name)));
    ui.choose(
        area,
        "/panel/interface",
        "Network interface",
        "Track a specific device or follow the active connection.",
        json!("auto"),
        interfaces,
    );
    ui.choice(
        area,
        "/panel/shortcuts",
        "Desktop shortcuts",
        "Optional application shortcuts on the desktop.",
        &[
            ("off", "Off"),
            ("color", "Color icons"),
            ("symbolic", "GTK icons"),
        ],
    );
    area.append(&ui::label("Widgets", "heading"));
    for (id, title, detail) in OPTIONAL {
        let active = !list(&ui.draft.borrow()["hidden_modules"]).any(|name| name == id);
        let toggle = gtk::Switch::builder().active(active).build();
        toggle.set_widget_name(id);
        toggle.connect_active_notify(glib::clone!(
            #[strong]
            ui,
            #[weak]
            preview,
            move |w| {
                config::toggle(
                    &mut ui.draft.borrow_mut()["hidden_modules"],
                    id,
                    !w.is_active(),
                );
                preview.queue_draw();
            }
        ));
        ui::row(area, title, detail, &toggle);
    }
    for (key, name, detail, default) in [
        ("/panel/cpu", "CPU", "Total processor usage.", true),
        ("/panel/memory", "RAM", "Memory usage.", true),
        ("/panel/disk", "Storage", "Root filesystem usage.", false),
        (
            "/panel/charts",
            "Mini charts",
            "Recent CPU and RAM readings.",
            true,
        ),
        (
            "/panel/battery",
            "Battery",
            "Charge level on supported devices.",
            false,
        ),
        ("/panel/backlight", "Backlight", "Screen brightness.", false),
        (
            "/panel/mpris",
            "Media controls",
            "Show the current media player.",
            false,
        ),
        (
            "/panel/radio",
            "Hong Kong radio",
            "Listen to live radio and check current programmes.",
            true,
        ),
    ] {
        ui.switch(area, key, name, detail, default)
            .connect_active_notify(glib::clone!(
                #[weak]
                preview,
                move |_| preview.queue_draw()
            ));
    }
    radio::section(ui, area);
    area.append(&ui::label("Dimensions", "heading"));
    for (key, name, range) in [
        ("/panel/height", "Height", (30, 20, 80)),
        ("/panel/font_size", "Font size", (13, 9, 28)),
        ("/panel/icon_size", "Icon size", (16, 10, 48)),
        ("/panel/tray_spacing", "Tray spacing", (7, 0, 24)),
        ("/panel/radius", "Corner radius", (0, 0, 24)),
        ("/panel/border_width", "Border width", (1, 1, 6)),
    ] {
        ui.number(area, key, name, "Pixels", range)
            .connect_value_changed(glib::clone!(
                #[weak]
                preview,
                move |_| preview.queue_draw()
            ));
    }
    ui.choice(
        area,
        "/panel/border",
        "Border",
        "Edge style for the panel.",
        &[
            ("none", "None"),
            ("solid", "Solid"),
            ("dashed", "Dashed"),
            ("dotted", "Dotted"),
            ("double", "Double"),
        ],
    );
    let reset = ui::button(
        "Reset panel",
        glib::clone!(
            #[strong]
            ui,
            move || {
                ui.set("/panel", Value::Null);
                ui.set("/hk_holidays", Value::Null);
                ui.set("/hidden_modules", Value::Null);
                ui.refresh();
            }
        ),
    );
    ui::row(
        area,
        "Panel defaults",
        "Restore the Studio layout. Apply to save.",
        &reset,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accept_native_ids_and_reject_legacy_duplicates() {
        let mut opts = json!({"panel":{"workspace_only":true,"monitors":["codex"],"positions":{"modules-left":["workspaces","codex"]}}});
        validate(&opts["panel"]).unwrap();
        assert_eq!(
            positions(&opts, false)[0],
            ["sway/workspaces", "custom/codex"]
        );
        opts["panel"]["positions"]["modules-right"] = json!(["custom/codex"]);
        assert!(validate(&opts["panel"]).is_err());
    }
    #[test]
    fn disabled_widgets_retain_positions_across_moves() {
        let mut opts = json!({});
        assert!(move_widget(
            &mut opts,
            "cpu",
            0,
            Some(("custom/start", false))
        ));
        assert_eq!(positions(&opts, false)[0][0], "cpu");
        opts["panel"]["cpu"] = json!(false);
        assert!(move_widget(&mut opts, "clock", 2, None));
        assert!(!positions(&opts, false)[0].contains(&"cpu"));
        opts["panel"]["cpu"] = json!(true);
        assert_eq!(positions(&opts, false)[0][0], "cpu");
        assert!(!move_widget(&mut opts, "arbitrary command", 2, None));
        validate(&opts["panel"]).unwrap();
    }
    #[test]
    fn radio_visibility_and_position_round_trip() {
        let mut opts = json!({});
        assert!(positions(&opts, false)[2].contains(&"radio"));
        assert!(move_widget(&mut opts, "radio", 1, None));
        validate(&opts["panel"]).unwrap();
        opts["panel"]["radio"] = json!(false);
        assert!(!positions(&opts, false)[1].contains(&"radio"));
        opts["panel"]["radio"] = json!(true);
        assert_eq!(positions(&opts, false)[1], ["clock", "radio"]);
    }
    #[test]
    fn optional_preset_keeps_sizes_and_includes_all_monitors() {
        let mut opts = json!({"panel":{"font_size":14}});
        preset(&mut opts);
        validate(&opts["panel"]).unwrap();
        assert_eq!(opts["panel"]["font_size"], 14);
        assert_eq!(list(&opts["panel"]["monitors"]).count(), 11);
        assert_eq!(positions(&opts, false)[0], ["sway/workspaces"]);
        assert!(positions(&opts, false)[2].contains(&"custom/codex"));
        assert!(positions(&opts, false)[2].contains(&"custom/tibo"));
    }
}

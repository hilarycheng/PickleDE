//! Load input preferences only while the respective Settings page is open.
use crate::{
    config,
    shared::Field,
    ui::{self, Model},
};
use gtk::prelude::*;

const MOUSE: &str = "org.gnome.desktop.peripherals.mouse";
const PAD: &str = "org.gnome.desktop.peripherals.touchpad";

fn device_note(status: &serde_json::Value, kind: &str, key: &str) -> (bool, String) {
    let field = key.replace('-', "_");
    let accepted = &status[kind][&field];
    let Some(devices) = status["devices"].as_array() else {
        return (true, String::new());
    };
    let mut count = 0;
    let mut supported = 0;
    let mut matches = 0;
    for device in devices.iter().filter(|d| d["kind"] == kind) {
        count += 1;
        let actual = &device[&field];
        if !actual.is_null() {
            supported += 1;
            if actual == accepted {
                matches += 1;
            }
        }
    }
    if count == 0 {
        (true, "No matching device is connected.".to_owned())
    } else if supported == 0 {
        (
            false,
            "Connected devices do not support this setting.".to_owned(),
        )
    } else if accepted.is_null() {
        (
            true,
            "The compositor has no value for this preference yet.".to_owned(),
        )
    } else if matches < supported {
        (
            true,
            format!(
                "{matches} of {supported} supported devices match the compositor. Check again after Apply."
            ),
        )
    } else if supported < count {
        (
            true,
            format!("{supported} of {count} devices support this setting."),
        )
    } else {
        (true, String::new())
    }
}

fn control(
    ui: &Model,
    status: &serde_json::Value,
    area: &gtk::Box,
    schema: &'static str,
    key: &'static str,
    title: &str,
    detail: &str,
) {
    let Some(field) = Field::read(ui, schema, key) else {
        ui::row(
            area,
            title,
            "The required desktop preference is unavailable.",
            &ui::label("Unavailable", "muted"),
        );
        return;
    };
    let writable = field.writable;
    let editor = ui.clone();
    let widget: gtk::Widget = match (schema, key) {
        (_, "speed") => {
            let spin = gtk::SpinButton::with_range(-1., 1., 0.05);
            spin.set_digits(2);
            spin.set_value(field.value.get::<f64>().unwrap_or(0.));
            spin.connect_value_changed(move |w| field.change(&editor, w.value()));
            spin.upcast()
        }
        (PAD, "left-handed") => {
            const VALUES: [&str; 3] = ["mouse", "left", "right"];
            let selected = VALUES
                .iter()
                .position(|&v| Some(v) == field.value.str())
                .unwrap_or(0);
            let menu = ui::dropdown(&["Follow mouse", "Left-handed", "Right-handed"], selected);
            menu.connect_selected_notify(move |w| {
                if let Some(value) = VALUES.get(w.selected() as usize) {
                    field.change(&editor, *value);
                }
            });
            menu.upcast()
        }
        _ => {
            let toggle = gtk::Switch::builder()
                .active(field.value.get::<bool>().unwrap_or(false))
                .build();
            toggle.connect_active_notify(move |w| field.change(&editor, w.is_active()));
            toggle.upcast()
        }
    };
    let kind = if schema == MOUSE { "mouse" } else { "touchpad" };
    widget.set_widget_name(&format!("{kind}-{key}"));
    let (supported, note) = device_note(status, kind, key);
    widget.set_sensitive(writable && supported);
    let text = format!("{detail} {note}");
    widget.update_property(&[gtk::accessible::Property::Label(title)]);
    ui::row(
        area,
        title,
        if writable {
            text.trim_end()
        } else {
            "This preference is read-only."
        },
        &widget,
    );
}

pub fn pointer(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Mouse & Touchpad",
        if config::preview() {
            "These preferences stay in the preview. Physical input is controlled by the host desktop."
        } else {
            "Apply saves shared input preferences for this account. Compatible devices use them in a direct PickleDE session."
        },
    );
    if !config::preview()
        && !ui.state.borrow()["plugins"]
            .as_array()
            .is_some_and(|items| items.iter().any(|p| p == "settings"))
    {
        area.append(&ui::label("The settings bridge is unavailable. Check Session health before expecting live changes.", "muted"));
    }
    let status = config::query(&["input-status"]).unwrap_or_default();
    let editor = ui.clone();
    let refresh = ui::button("Check devices", move || editor.refresh());
    refresh.set_widget_name("check-pointer-devices");
    let message = if status.is_null() {
        "Device status is unavailable. Saved preferences may not be active."
    } else if status["devices"].is_null() {
        "No direct hardware status. Only shared preferences can be checked here."
    } else {
        "Check again after applying changes or connecting a device."
    };
    ui::row(area, "Device status", message, &refresh);
    for (schema, title) in [(MOUSE, "Mouse"), (PAD, "Touchpad")] {
        area.append(&ui::label(title, "heading"));
        control(
            ui,
            &status,
            area,
            schema,
            "speed",
            "Pointer speed",
            "−1 is slowest, 0 is neutral and 1 is fastest.",
        );
        control(
            ui,
            &status,
            area,
            schema,
            "natural-scroll",
            "Natural scrolling",
            "Move content in the scrolling direction.",
        );
        if schema == MOUSE {
            control(
                ui,
                &status,
                area,
                schema,
                "left-handed",
                "Left-handed mouse",
                "Swap the primary and secondary buttons.",
            );
        } else {
            control(
                ui,
                &status,
                area,
                schema,
                "left-handed",
                "Button layout",
                "Follow the mouse or set a separate preference.",
            );
            control(
                ui,
                &status,
                area,
                schema,
                "tap-to-click",
                "Tap to click",
                "Tap the touchpad to click without pressing down.",
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn distinguish_absent_unsupported_partial_and_mismatched_pointer_settings() {
        let mut state = json!({"mouse":{"natural_scroll":true}, "devices":[]});
        let check = |s: &serde_json::Value| device_note(s, "mouse", "natural-scroll");
        assert!(check(&state).1.contains("No matching device"));
        state["devices"] = json!([{"kind":"touchpad","natural_scroll":true},{"kind":"mouse","natural_scroll":null}]);
        assert!(!check(&state).0);
        state["devices"]
            .as_array_mut()
            .unwrap()
            .push(json!({"kind":"mouse","natural_scroll":false}));
        assert!(check(&state).1.contains("0 of 1"));
        state["devices"][2]["natural_scroll"] = true.into();
        assert!(check(&state).1.contains("1 of 2"));
        state["mouse"] = serde_json::Value::Null;
        assert!(check(&state).1.contains("no value"));
        state["devices"][1]["natural_scroll"] = true.into();
        state["mouse"] = json!({"natural_scroll":true});
        assert_eq!(check(&state), (true, String::new()));
    }
}

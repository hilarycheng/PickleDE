//! Shared by the on-demand viewers. Only an open application watches its own desktop palette.
use gtk::{gio, glib, prelude::*};
use serde_json::Value;
use std::{fs::File, io::Read, os::unix::fs::OpenOptionsExt, path::Path};

pub fn options(path: &Path) -> Option<Value> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > 65536 {
        return None;
    }
    let mut raw = Vec::new();
    file.take(65537).read_to_end(&mut raw).ok()?;
    if raw.len() > 65536 {
        return None;
    }
    serde_json::from_slice(&raw).ok()
}

fn palette(settings: &Value, light: bool) -> [String; 4] {
    let themes: Value = serde_json::from_str(include_str!("../session/themes.json")).unwrap();
    let name = settings["theme"]
        .as_str()
        .unwrap_or(if light { "Paper" } else { "Cinder" });
    for candidate in [
        &themes[name],
        &settings["custom_themes"][name],
        &themes["Cinder"],
    ] {
        if let Ok(colors) = serde_json::from_value::<[String; 4]>(candidate.clone())
            && colors
                .iter()
                .all(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return colors;
        }
    }
    unreachable!("Cinder is a packaged theme")
}

pub fn style(window: &gtk::ApplicationWindow, extra: &'static str) -> Option<gio::FileMonitor> {
    let path = glib::user_config_dir().join("picklede/desktop.json");
    let provider = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(
        &gtk::prelude::WidgetExt::display(window),
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let monitor = gio::File::for_path(&path)
        .monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        .ok();
    let apply = move || {
        let light = gio::SettingsSchemaSource::default()
            .and_then(|s| s.lookup("org.gnome.desktop.interface", true))
            .filter(|s| s.has_key("color-scheme"))
            .is_some_and(|s| {
                gio::Settings::new_full(&s, gio::SettingsBackend::NONE, None).string("color-scheme")
                    == "prefer-light"
            });
        let [base, ink, accent, selection] = palette(&options(&path).unwrap_or_default(), light);
        provider.load_from_data(&format!(
            "@define-color base #{base}; @define-color ink #{ink}; @define-color accent #{accent};
             @define-color selection #{selection}; {} {extra}",
            include_str!("applications.css")
        ));
    };
    apply();
    if let Some(monitor) = &monitor {
        monitor.connect_changed(move |_, _, _, _| apply());
    }
    monitor
}

pub fn button(icon: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.set_tooltip_text(Some(label));
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    button
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn stock_and_custom_colors_are_validated_before_creating_css() {
        assert_eq!(palette(&Value::Null, true)[0], "f6f2e9");
        let custom = json!({"theme":"Ink 2","custom_themes":{"Ink 2":["ff0000","00ff00","0000ff","eeeEEE"]}});
        assert_eq!(palette(&custom, false)[0], "ff0000");
        let mut bad = custom;
        bad["custom_themes"]["Ink 2"][3] = json!(";} * {");
        assert_eq!(palette(&bad, true)[0], "1c1a19");
    }
}

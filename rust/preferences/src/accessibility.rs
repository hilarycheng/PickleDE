//! Accessibility preferences available without a particular desktop shell.
use crate::{
    config,
    services::{self, Service},
    shared,
    ui::{self, Model},
};
use gtk::{gio, glib, prelude::*};

async fn status() -> Option<String> {
    let bus = glib::future_with_timeout(
        std::time::Duration::from_secs(3),
        gio::bus_get_future(gio::BusType::Session),
    )
    .await
    .ok()?
    .ok()?;
    bus.set_exit_on_close(false);
    let fields = Service {
        name: "org.a11y.Bus",
        path: "/org/a11y/bus",
        interface: "org.a11y.Status",
    }
    .read(&bus)
    .await
    .ok()?;
    let state = |key: &str| match fields.get(key).and_then(|v| v.get::<bool>()) {
        Some(true) => "enabled",
        Some(false) => "disabled",
        None => "unknown",
    };
    Some(format!(
        "Accessibility bus {}  ·  Screen reader preference {}",
        state("IsEnabled"),
        state("ScreenReaderEnabled")
    ))
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Accessibility",
        "Apply saves these preferences for compatible applications. Some changes require reopening the application.",
    );
    for (schema, key, name, hint) in [
        (
            "org.gnome.desktop.interface",
            "toolkit-accessibility",
            "Assistive technology",
            "Enable accessibility support in compatible toolkits.",
        ),
        (
            "org.gnome.desktop.a11y.interface",
            "high-contrast",
            "High contrast",
            "Use high contrast styling where supported.",
        ),
        (
            "org.gnome.desktop.a11y",
            "always-show-text-caret",
            "Always show the text caret",
            "Keep the caret visible in read-only text.",
        ),
        (
            "org.gnome.desktop.interface",
            "cursor-blink",
            "Blink text cursor",
            "Disable for a steady text cursor.",
        ),
    ] {
        shared::toggle(ui, area, schema, key, name, hint);
    }
    for (page, title, detail) in [
        (
            "GTK & GNOME",
            "Text, cursor size and animations",
            "Adjust toolkit scaling, fonts and motion.",
        ),
        (
            "Keyboard",
            "Typing",
            "Choose a layout and change key repeat timing.",
        ),
        (
            "Mouse & Touchpad",
            "Pointing",
            "Set pointer speed, handedness and tapping.",
        ),
    ] {
        let editor = ui.clone();
        let button = ui::button(page, move || editor.go(page));
        if page == "GTK & GNOME" {
            button.set_widget_name("accessibility-appearance");
        }
        ui::row(area, title, detail, &button);
    }
    if config::in_session() {
        let message = ui::label("Checking accessibility bus…", "muted");
        message.set_widget_name("accessibility-bus");
        area.append(&message);
        services::load(area, async move {
            let info = status().await;
            message.set_label(info.as_deref().unwrap_or(
                "AT-SPI status unavailable. Check at-spi2-core and your application settings.",
            ));
        });
        let editor = ui.clone();
        let refresh = ui::button("Refresh", move || editor.refresh());
        refresh.set_widget_name("accessibility-refresh");
        area.append(&refresh);
    }
    ui.action(
        area,
        "Screen reader",
        "Start Orca on request if installed.",
        "Start Orca",
        &["orca"],
    );
    area.append(&ui::label(
        "Desktop magnification and shell-specific accessibility overlays are unavailable.",
        "muted",
    ));
}

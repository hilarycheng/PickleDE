//! Session-specific locale overrides. Never rewrite system locale files.
use crate::{
    config, locale,
    services::{self, Service},
    ui::{self, Model},
};
use anyhow::{Context, Result, ensure};
use gtk::{gio, glib, prelude::*};
use std::{collections::BTreeSet, env, ffi::OsStr, time::Duration};

async fn installed() -> Result<Vec<String>> {
    let process = gio::Subprocess::newv(
        &[OsStr::new("/usr/bin/locale"), OsStr::new("-a")],
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
    )
    .context("The locale utility is unavailable.")?;
    let Ok(result) = glib::future_with_timeout(
        Duration::from_secs(3),
        process.communicate_utf8_future(None),
    )
    .await
    else {
        process.force_exit();
        anyhow::bail!("Listing installed locales timed out.");
    };
    let (output, _) = result?;
    ensure!(process.is_successful(), "Cannot read installed locales.");
    let choices = output
        .unwrap_or_default()
        .lines()
        .filter_map(locale::canonical)
        .collect::<BTreeSet<_>>();
    ensure!(
        !choices.is_empty(),
        "Install a UTF-8 locale to select it here."
    );
    Ok(choices.into_iter().collect())
}

async fn system_locale() -> Option<String> {
    let bus = services::system().await.ok()?;
    let props = Service {
        name: "org.freedesktop.locale1",
        path: "/org/freedesktop/locale1",
        interface: "org.freedesktop.locale1",
    }
    .read(&bus)
    .await
    .ok()?;
    props
        .get("Locale")?
        .get::<Vec<String>>()?
        .into_iter()
        .find_map(|v| v.strip_prefix("LANG=").map(str::to_owned))
}

fn choose(
    ui: &Model,
    area: &gtk::Box,
    choices: &[String],
    key: &'static str,
    title: &str,
    detail: &str,
) {
    let selected = ui
        .draft
        .borrow()
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let mut names = vec!["Inherit login environment".to_string()];
    names.extend_from_slice(choices);
    if let Some(saved) = selected.as_ref()
        && !choices.contains(saved)
    {
        names.push(format!("{saved} (unavailable)"));
    }
    let index = selected
        .as_ref()
        .map(|s| {
            choices
                .iter()
                .position(|v| v == s)
                .map(|n| n + 1)
                .unwrap_or(names.len() - 1)
        })
        .unwrap_or(0);
    let menu = ui::dropdown(&names.iter().map(String::as_str).collect::<Vec<_>>(), index);
    menu.set_widget_name(key);
    menu.update_property(&[gtk::accessible::Property::Label(title)]);
    let (editor, values) = (ui.clone(), choices.to_vec());
    menu.connect_selected_notify(move |m| {
        let index = m.selected() as usize;
        let value = if index == 0 {
            serde_json::Value::Null
        } else if let Some(v) = values.get(index - 1) {
            v.as_str().into()
        } else {
            selected.clone().into()
        };
        editor.set(&format!("/{key}"), value);
    });
    ui::row(area, title, detail, &menu);
}
pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Region & Language",
        "Apply saves preferences for your next PickleDE sign-in. Install language packs separately. Translations depend on each application.",
    );
    let editor = ui.clone();
    ui::row(
        area,
        "Input sources",
        "Select an XKB layout without changing languages.",
        &ui::button("Keyboard", move || editor.go("Keyboard")),
    );
    let current = env::var("LANG").unwrap_or_else(|_| "System default".into());
    area.append(&ui::label(
        &format!("Login language  ·  {current}"),
        "muted",
    ));
    if env::var_os("LC_ALL").is_some_and(|v| !v.is_empty()) {
        area.append(&ui::label(
            "The LC_ALL environment variable overrides language and format preferences.",
            "muted",
        ));
    }
    if config::in_session() {
        let status = ui::label("Checking system language…", "muted");
        status.set_widget_name("region-system");
        area.append(&status);
        services::load(area, async move {
            let lang = system_locale()
                .await
                .unwrap_or_else(|| "Unavailable".into());
            status.set_label(&format!("System default  ·  {lang}"));
        });
    }
    let (editor, weak) = (ui.clone(), area.downgrade());
    services::load(area, async move {
        let result = installed().await;
        let Some(area) = weak.upgrade().filter(|a| a.root().is_some()) else {
            return;
        };
        match result {
            Ok(choices) => {
                choose(
                    &editor,
                    &area,
                    &choices,
                    "language_locale",
                    "Language",
                    "Preferred language for applications launched from PickleDE.",
                );
                choose(
                    &editor,
                    &area,
                    &choices,
                    "formats_locale",
                    "Regional formats",
                    "Dates, currency and measurements. Unset categories follow the language.",
                );
            }
            Err(error) => area.append(&ui::label(&error.to_string(), "muted")),
        }
        let reset = ui::button("Inherit language and formats", move || {
            editor.set("/language_locale", serde_json::Value::Null);
            editor.set("/formats_locale", serde_json::Value::Null);
            editor.refresh();
        });
        reset.set_widget_name("region-reset");
        area.append(&reset);
    });
}

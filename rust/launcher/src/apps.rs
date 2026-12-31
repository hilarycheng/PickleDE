//! Desktop entries are launched as argument vectors so the compositor can track placement.
use crate::{
    menu::{Action, Choice, symbol},
    read_config,
};
use anyhow::{Context, Result, bail, ensure};
use gtk::{gio, glib, prelude::*};
use std::path::Path;

#[path = "catalog.rs"]
mod catalog;
#[path = "../../app_catalog.rs"]
mod shared;
pub use catalog::Catalog;
#[cfg(test)]
use catalog::promote;

pub fn launch_id(id: &str) -> Result<()> {
    let app = gio::DesktopAppInfo::new(id).context("This application is no longer installed.")?;
    ensure!(
        app.should_show(),
        "This application is no longer available."
    );
    launch(app.upcast_ref(), None)?;
    catalog::remember(id);
    Ok(())
}

pub fn entries() -> Vec<Choice> {
    let settings = read_config("desktop.json")
        .and_then(|data| serde_json::from_str::<serde_json::Value>(&data).ok())
        .unwrap_or_default();
    let hidden = settings["search_hidden"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
        .collect::<std::collections::HashSet<_>>();
    let descriptions = settings["search_descriptions"] != false;
    let keywords = settings["search_keywords"] != false;
    let mut list = gio::AppInfo::all()
        .into_iter()
        .filter(|app| app.should_show())
        .filter_map(|app| {
            let id = app.id()?;
            if hidden.contains(id.as_str()) {
                return None;
            }
            let label = app.display_name().to_string();
            let detail = app
                .description()
                .map(|s| s.to_string())
                .filter(|text| !text.trim().is_empty())
                .unwrap_or_else(|| id.trim_end_matches(".desktop").to_owned());
            let mut search = format!("{label} {id}");
            if descriptions {
                search.push(' ');
                search.push_str(&detail);
            }
            if keywords && let Some(desktop) = app.downcast_ref::<gio::DesktopAppInfo>() {
                for key in desktop.keywords() {
                    search.push(' ');
                    search.push_str(&key);
                }
                if let Some(generic) = desktop.locale_string("GenericName") {
                    search.push(' ');
                    search.push_str(&generic);
                }
            }
            let icon = app
                .icon()
                .unwrap_or_else(|| symbol("application-x-executable-symbolic"));
            Some(Choice {
                label,
                detail,
                icon,
                search: search.to_lowercase(),
                action: Action::Run(app),
            })
        })
        .collect::<Vec<_>>();
    list.sort_by_cached_key(|item| item.label.to_lowercase());
    list
}

fn argv(command: &str) -> Result<Vec<String>> {
    glib::shell_parse_argv(command)?
        .into_iter()
        .map(|arg| {
            arg.into_string()
                .map_err(|_| anyhow::anyhow!("Invalid desktop command encoding"))
        })
        .collect()
}

// Expanding a field in a parsed argument must never create a new option or executable.
fn expand(
    command: &str,
    label: &str,
    icon: Option<&str>,
    file: Option<&Path>,
) -> Result<Vec<String>> {
    let mut args = Vec::new();
    for word in argv(command)? {
        if word == "%i" {
            if let Some(name) = icon {
                args.extend(["--icon".to_string(), name.to_string()]);
            }
            continue;
        }
        let mut value = String::new();
        let mut chars = word.chars();
        while let Some(ch) = chars.next() {
            if ch != '%' {
                value.push(ch);
                continue;
            }
            match chars.next() {
                Some('%') => value.push('%'),
                Some('c') => value.push_str(label),
                Some('k') => {
                    if let Some(name) = file.and_then(Path::to_str) {
                        value.push_str(name);
                    }
                }
                // No files or URLs are attached to an app-menu activation.
                Some('f' | 'F' | 'u' | 'U' | 'd' | 'D' | 'n' | 'N' | 'v' | 'm') => {}
                _ => bail!("Invalid desktop entry field code."),
            }
        }
        if !value.is_empty() || word.is_empty() {
            args.push(value);
        }
    }
    ensure!(
        args.first().is_some_and(|arg| !arg.is_empty()),
        "Missing desktop command."
    );
    Ok(args)
}

fn terminal() -> Vec<String> {
    if let Some(data) = read_config("fuzzel.ini") {
        let ini = glib::KeyFile::new();
        if ini.load_from_data(&data, glib::KeyFileFlags::NONE).is_ok()
            && let Ok(line) = ini.string("main", "terminal")
            && let Ok(args) = argv(&line)
            && args.first().is_some_and(|name| !name.is_empty())
        {
            return args;
        }
    }
    vec!["picklede-terminal".into(), "-e".into()]
}

pub fn launch(app: &gio::AppInfo, placement: Option<&[String]>) -> Result<()> {
    let desktop = app
        .downcast_ref::<gio::DesktopAppInfo>()
        .context("Missing desktop entry.")?;
    let Some(exec) = desktop.string("Exec").filter(|s| !s.trim().is_empty()) else {
        ensure!(
            placement.is_none(),
            "This app only supports activation through D-Bus. Open it from Applications."
        );
        app.launch(&[], gio::AppLaunchContext::NONE)?;
        return Ok(());
    };
    let mut args = if let Some(options) = placement {
        let mut args = vec!["launch".to_owned()];
        args.extend(options.iter().filter(|s| !s.is_empty()).cloned());
        args.push("--".to_owned());
        args
    } else {
        vec!["exec".to_owned()]
    };
    if let Some(dir) = desktop
        .string("Path")
        .filter(|p| Path::new(p.as_str()).is_absolute())
    {
        args.extend([
            "/usr/bin/env".to_string(),
            "-C".to_string(),
            dir.to_string(),
            "--".to_string(),
        ]);
    }
    // Preserve the selected shortcut even when multiple entries share an executable.
    if let Some(id) = desktop.id()
        && id.ends_with(".desktop")
        && !id.chars().any(char::is_control)
    {
        args.extend([
            "/usr/bin/env".into(),
            "--".into(),
            format!("PICKLEDE_DESKTOP_ID={id}"),
        ]);
    }
    if desktop.boolean("Terminal") {
        args.extend(terminal());
    }
    args.extend(expand(
        &exec,
        &app.name(),
        desktop.string("Icon").as_deref(),
        desktop.filename().as_deref(),
    )?);
    crate::control(&args)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserve_quoted_arguments_and_untrusted_names() {
        let command =
            r#""/opt/App dir/App" "--profile=Local profile" %U %i --label=%c %k --scale=100%%"#;
        let args = expand(
            command,
            "Two words; touch demo",
            Some("app icon"),
            Some(Path::new("/apps/a b.desktop")),
        )
        .unwrap();
        assert_eq!(
            args,
            [
                "/opt/App dir/App",
                "--profile=Local profile",
                "--icon",
                "app icon",
                "--label=Two words; touch demo",
                "/apps/a b.desktop",
                "--scale=100%"
            ]
        );
        assert_eq!(
            expand("test %f %i %k %u \"\"", "", None, None).unwrap(),
            ["test", ""]
        );
        assert!(expand("test %z", "", None, None).is_err());
    }
}

#[cfg(test)]
#[path = "../../../tests/hard_rules/launcher_apps.rs"]
mod hard_rules;

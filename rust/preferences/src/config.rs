//! Preference transactions and the compositor control channel.
#[path = "../../workspace_defaults.rs"]
pub mod workspace_defaults;
use anyhow::{Context, Result, bail, ensure};
use gtk::{gio, glib, prelude::*};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    env,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command,
};

pub fn preview() -> bool {
    env::var_os("PICKLEDE_PREVIEW_DIR").is_some()
}

pub fn in_session() -> bool {
    !preview() && env::var("PICKLEDE_SESSION").as_deref() == Ok("1")
}

pub fn root() -> PathBuf {
    glib::user_config_dir().join("picklede")
}

pub fn prefix() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|p| p.parent()?.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| "/opt/PickleDE".into())
}

pub fn program(name: &str) -> PathBuf {
    let path = prefix().join("bin").join(name);
    if name.starts_with("picklede") && path.is_file() {
        path
    } else {
        name.into()
    }
}

pub fn ctl(args: &[&str]) -> Result<String> {
    let out = Command::new(program("picklede"))
        .arg("--ctl")
        .args(args)
        .output()
        .context("Cannot connect to PickleDE")?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8(out.stdout)?)
}

pub fn query(args: &[&str]) -> Result<Value> {
    Ok(serde_json::from_str(&ctl(args)?)?)
}

pub fn launch(args: &[&str]) -> Result<()> {
    let mut child = Command::new(program(args[0]))
        .args(&args[1..])
        .spawn()
        .with_context(|| format!("Cannot open {}", args[0]))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub fn regular(path: &Path) -> Result<Option<Vec<u8>>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
    {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    ensure!(
        file.metadata()?.is_file(),
        "{} must be a regular file",
        path.display()
    );
    let mut bytes = vec![];
    file.take(65537).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 65536, "{} exceeds 64 KiB", path.display());
    Ok(Some(bytes))
}

fn mkdir(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path)?;
    Ok(())
}

pub fn write(path: &Path, data: &[u8]) -> Result<()> {
    let dir = path.parent().context("Missing configuration folder")?;
    mkdir(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(data)?;
    temp.persist(path)?;
    Ok(())
}

pub fn read() -> Result<Value> {
    let data = regular(&root().join("desktop.json"))?.unwrap_or_else(|| b"{}".to_vec());
    let options: Value = serde_json::from_slice(&data).context("Invalid desktop.json")?;
    validate(&options)?;
    Ok(options)
}

pub fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

pub fn toggle(list: &mut Value, key: &str, enabled: bool) {
    let mut values = strings(list);
    if enabled && !values.iter().any(|s| s == key) {
        values.push(key.to_owned());
    }
    if !enabled {
        values.retain(|s| s != key);
    }
    *list = json!(values);
}

pub const BORDER_STYLES: [(&str, &str); 4] = [
    ("none", "None"),
    ("focused", "Focused only"),
    ("all", "All windows"),
    ("thin_3d", "Thin 3D"),
];

// A width alone used to enable a focus outline. Opening Settings must not rewrite it.
pub fn border_style(effects: &Value) -> &str {
    effects["border_style"].as_str().unwrap_or_else(|| {
        if effects["border"].as_u64().unwrap_or(0) > 0 {
            "focused"
        } else {
            "none"
        }
    })
}

pub fn validate(options: &Value) -> Result<()> {
    ensure!(
        options.is_object(),
        "Expected a desktop configuration object"
    );
    for key in [
        "panel",
        "effects",
        "notifications",
        "keyboard_shortcuts",
        "custom_themes",
        "inactive_keyboard_shortcuts",
        "app_workspaces",
    ] {
        ensure!(
            options.get(key).is_none_or(Value::is_object),
            "Invalid {key} settings"
        );
    }
    if let Some(entries) = options["app_workspaces"].as_object() {
        ensure!(
            entries.len() <= workspace_defaults::LIMIT
                && entries
                    .iter()
                    .all(|(id, ws)| workspace_defaults::valid_id(id)
                        && workspace_defaults::AppRule::parse(ws).is_some()),
            "Choose a valid workspace, monitor or focus policy for each application ID."
        );
    }
    for key in ["language_locale", "formats_locale"] {
        ensure!(
            options
                .get(key)
                .is_none_or(|v| v.as_str().and_then(crate::locale::canonical).is_some()),
            "Invalid locale preference for {key}"
        );
    }
    if let Some(value) = options.get("calculator") {
        ensure!(
            value
                .as_str()
                .and_then(|tool| crate::calculator::choose(Some(tool), |_| true))
                .is_some(),
            "Unknown calculator"
        );
    }
    ensure!(
        options.get("gpu_recording").is_none_or(Value::is_boolean),
        "Invalid GPU recording preference"
    );
    for key in ["search_descriptions", "search_keywords"] {
        ensure!(
            options.get(key).is_none_or(Value::is_boolean),
            "Invalid launcher search preference"
        );
    }
    if let Some(hidden) = options.get("search_hidden") {
        ensure!(
            hidden.as_array().is_some_and(|ids| ids.iter().all(|v| v
                .as_str()
                .is_some_and(|s| !s.is_empty()
                    && s.len() <= 512
                    && !s.chars().any(char::is_control)))),
            "Invalid hidden application list"
        );
    }
    let effects = &options["effects"];
    ensure!(
        effects
            .get("border_style")
            .is_none_or(|v| BORDER_STYLES.iter().any(|(key, _)| v == *key)),
        "Invalid window border style"
    );
    for (key, max) in [("border", 6), ("inner_gap", 48), ("outer_gap", 48)] {
        ensure!(
            effects
                .get(key)
                .is_none_or(|v| v.as_u64().is_some_and(|n| n <= max)),
            "Invalid {key}"
        );
    }
    for key in [
        "gtk_palette",
        "gtk_follow",
        "gaming_mode",
        "software_renderer",
        "wayland_only",
        "sway_shortcuts",
        "clipboard_text_only",
        "follow_output",
        "hk_holidays",
    ] {
        ensure!(
            options.get(key).is_none_or(Value::is_boolean),
            "Invalid {key} option"
        );
    }
    for (key, limit) in [
        ("applications", 64),
        ("applets", 64),
        ("applet_apps", 32),
        ("hidden_modules", 64),
    ] {
        if let Some(values) = options.get(key) {
            let list = values.as_array().context("Expected an application list")?;
            ensure!(
                list.len() <= limit,
                "Choose at most {limit} entries for {key}"
            );
            for value in list {
                let id = value.as_str().unwrap_or_default();
                ensure!(
                    !id.is_empty() && !id.contains('/') && !id.chars().any(char::is_control),
                    "Invalid entry in {key}"
                );
                if key == "applet_apps" {
                    ensure!(
                        id.ends_with(".desktop") && (9..=255).contains(&id.len()),
                        "Invalid tray application"
                    );
                }
            }
        }
    }
    for key in ["keyboard_shortcuts", "inactive_keyboard_shortcuts"] {
        if let Some(items) = options[key].as_object() {
            ensure!(items.len() <= 64, "Choose at most 64 shortcuts");
            let mut targets = HashSet::new();
            for (source, target) in items {
                let target = target.as_str().context("Invalid shortcut")?;
                for chord in [source.as_str(), target] {
                    let mut suffix = chord;
                    for modifier in ["Super+", "Ctrl+", "Alt+", "Shift+"] {
                        suffix = suffix.strip_prefix(modifier).unwrap_or(suffix);
                    }
                    ensure!(
                        !suffix.is_empty()
                            && chord.len() <= 70
                            && suffix
                                .bytes()
                                .all(|v| v.is_ascii_lowercase() || v.is_ascii_digit() || v == b'_'),
                        "Invalid shortcut {chord}"
                    );
                }
                ensure!(targets.insert(target), "Keyboard shortcuts must be unique");
            }
        }
    }
    for (key, range) in [
        ("tab_height", 18..=48),
        ("clipboard_mib", 0..=16),
        ("clipboard_items", 1..=256),
        ("pic_undo", 1..=1024),
        ("appearance_slot", 0..=1),
    ] {
        ensure!(
            options
                .get(key)
                .is_none_or(|v| v.as_u64().is_some_and(|n| range.contains(&n))),
            "Invalid {key}"
        );
    }
    for (key, choices) in [
        (
            "default_layout",
            &["tabbed", "stacked", "horizontal", "vertical"][..],
        ),
        ("title_bar", &["standard", "compact", "thin_3d"]),
        (
            "wallpaper",
            &[
                "solid",
                "follow",
                "daybreak",
                "nightfall",
                "starlight",
                "milkyway",
                "aurora",
                "moonlight",
                "chillhills",
                "oceanbreeze",
            ],
        ),
        ("input_method", &["auto", "off", "fcitx5"]),
    ] {
        ensure!(
            options
                .get(key)
                .is_none_or(|v| v.as_str().is_some_and(|s| choices.contains(&s))),
            "Invalid {key}"
        );
    }
    if let Some(size) = options.get("login_size") {
        ensure!(
            size.as_array().is_some_and(|a| a.len() == 2)
                && size[0].as_u64().is_some_and(|n| (800..=3840).contains(&n))
                && size[1].as_u64().is_some_and(|n| (600..=2160).contains(&n)),
            "Invalid login resolution"
        );
    }
    crate::theme::validate(options)?;
    crate::panel::validate(&options["panel"])?;
    Ok(())
}

// Serialize writers and preserve the exact previous file if the compositor rejects a reload.
fn transact(
    dir: &Path,
    before: &Value,
    after: &Value,
    reload: impl FnOnce() -> Result<()>,
) -> Result<()> {
    mkdir(dir)?;
    let lock = File::open(dir)?;
    lock.try_lock()
        .context("Another change is in progress. Try again.")?;
    let path = dir.join("desktop.json");
    let previous = regular(&path)?;
    let current: Value = serde_json::from_slice(previous.as_deref().unwrap_or(b"{}"))?;
    ensure!(
        *before == current,
        "Settings changed elsewhere. Reopen this window before applying."
    );
    validate(after)?;
    let mut bytes = serde_json::to_vec_pretty(after)?;
    bytes.push(b'\n');
    ensure!(bytes.len() <= 65536, "Keep desktop settings below 64 KiB");
    write(&path, &bytes)?;
    if let Err(error) = reload() {
        if regular(&path)?.as_deref() == Some(bytes.as_slice()) {
            if let Some(old) = previous {
                write(&path, &old)?;
            } else {
                fs::remove_file(path)?;
            }
        }
        bail!("Settings could not be applied. {error}");
    }
    Ok(())
}

pub fn apply(
    before: &Value,
    after: &Value,
    gtk_changes: &crate::appearance::Changes,
    shared_changes: &crate::shared::Changes,
) -> Result<()> {
    let mut pending = Vec::new();
    transact(&root(), before, after, || {
        pending = crate::shared::stage(shared_changes)?;
        pending.extend(crate::appearance::stage(before, after, gtk_changes)?);
        ctl(&["reload"])?;
        Ok(())
    })?;
    if !pending.is_empty() {
        for settings in pending {
            settings.apply();
        }
        gio::Settings::sync();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_stale_edits_and_roll_back_a_failed_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desktop.json");
        let next = json!({"theme":"Cinder","future":{"a":42}});
        assert!(transact(dir.path(), &json!({}), &next, || bail!("reject")).is_err());
        assert!(!path.exists());
        transact(dir.path(), &json!({}), &next, || Ok(())).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert!(transact(dir.path(), &json!({}), &json!({}), || Ok(())).is_err());
        assert!(
            transact(dir.path(), &next, &json!({"theme":"Paper"}), || bail!(
                "reject"
            ))
            .is_err()
        );
        assert_eq!(fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn legacy_width_and_explicit_border_styles_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let mut before = json!({});
        for (effects, expected) in [
            (json!({}), "none"),
            (json!({"border":0}), "none"),
            (json!({"border":5}), "focused"),
            (json!({"border_style":"none","border":5}), "none"),
            (json!({"border_style":"focused"}), "focused"),
            (json!({"border_style":"thin_3d","border":6}), "thin_3d"),
            (json!({"border_style":"all","border":0}), "all"),
        ] {
            let next = json!({"effects":effects});
            transact(dir.path(), &before, &next, || Ok(())).unwrap();
            before = serde_json::from_slice(&fs::read(dir.path().join("desktop.json")).unwrap())
                .unwrap();
            assert_eq!(before, next);
            assert_eq!(border_style(&before["effects"]), expected);
        }
    }

    #[test]
    fn invalid_settings_fail_before_reload() {
        for bad in [
            json!({"effects":{"border_style":"raised"}}),
            json!({"effects":{"border":7}}),
            json!({"effects":{"border":1.5}}),
            json!({"effects":{"inner_gap":-1}}),
            json!({"effects":{"outer_gap":49}}),
            json!({"login_size":[0,720]}),
            json!({"clipboard_mib":99}),
            json!({"theme":"../foo"}),
            json!({"keyboard_shortcuts":{"Super+b":"a","Super+x":"a"}}),
            json!({"applet_apps":["../hidden.desktop"]}),
        ] {
            assert!(validate(&bad).is_err());
        }
    }
}

#[test]
fn history_controls_reject_invalid_counts_before_apply() {
    for (key, max) in [("clipboard_items", 256), ("pic_undo", 1024)] {
        for n in [1, max] {
            assert!(validate(&serde_json::json!({(key):n})).is_ok());
        }
        for n in [
            serde_json::json!(null),
            serde_json::json!("1"),
            serde_json::json!(0),
            serde_json::json!(max + 1),
        ] {
            assert!(validate(&serde_json::json!({(key):n})).is_err());
        }
    }
}

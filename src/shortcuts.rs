//! Optional keyboard remaps for existing PickleDE actions.
//! Commands come from the current profile, never from the settings file.
use crate::config::{Config, chord};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

type Bindings = BTreeMap<String, String>;

const MARKUP_KEY: &str = "Ctrl+Shift+print";
const MARKUP_COMMAND: &str = "exec picklede-tools capture region 0 markup";

// A previous profile may already have assigned this chord in Settings. Leave the
// action available through notifications and avoid invalidating all other remaps.
pub fn respect_capture_remap(config: &mut Config, saved: &Bindings) {
    if config
        .bindings
        .get(MARKUP_KEY)
        .is_some_and(|cmd| cmd == MARKUP_COMMAND)
        && saved.iter().any(|(key, value)| {
            key != MARKUP_KEY && destination(value).as_deref() == Ok(MARKUP_KEY)
        })
    {
        config.bindings.remove(MARKUP_KEY);
    }
}

// Only expose a named session command when the profile still assigns it to this key.
const SESSION: &[(&str, &str, &str, &str)] = &[
    (
        "Applications",
        "Application launcher",
        "Super+d",
        "launcher",
    ),
    ("Applications", "Terminal", "Super+return", "exec alacritty"),
    (
        "Applications",
        "PickleDE Settings",
        "Super+Ctrl+space",
        "preferences",
    ),
    (
        "Applications",
        "PickleDE Settings (alternate)",
        "Super+Alt+space",
        "preferences",
    ),
    (
        "Applications",
        "Task Manager",
        "Ctrl+Shift+escape",
        "exec picklede-tools tasks",
    ),
    (
        "Applications",
        "Desktop settings",
        "Super+comma",
        "exec picklede-tools settings",
    ),
    (
        "Applications",
        "Choose launch position",
        "Super+Shift+d",
        "exec picklede-tools place",
    ),
    (
        "Applications",
        "Settings · Themes",
        "Super+Ctrl+Shift+space",
        "exec picklede-preferences --theme",
    ),
    (
        "Windows",
        "Find a window",
        "Super+tab",
        "exec picklede-tools windows",
    ),
    (
        "Windows",
        "Switch to recent window",
        "Alt+tab",
        "switch next",
    ),
    (
        "Windows",
        "Switch in reverse",
        "Alt+Shift+tab",
        "switch previous",
    ),
    (
        "Tools",
        "Clipboard history",
        "Super+c",
        "exec picklede-tools clipboard",
    ),
    (
        "Tools",
        "Screenshot picker",
        "print",
        "exec picklede-launcher screenshot",
    ),
    (
        "Tools",
        "Capture and mark up a region",
        MARKUP_KEY,
        MARKUP_COMMAND,
    ),
    (
        "Tools",
        "Capture screen",
        "print",
        "exec picklede-tools screen",
    ),
    (
        "Tools",
        "Capture region",
        "Shift+print",
        "exec picklede-tools region",
    ),
    (
        "Tools",
        "Session menu",
        "Super+Shift+escape",
        "exec picklede-tools power",
    ),
];

const SWAY: &[(&str, &str, &str, &str)] = &[
    ("Applications", "Application search", "Super+p", "launcher"),
    ("Windows", "Focus left", "Super+h", "focus left"),
    ("Windows", "Focus down", "Super+j", "focus down"),
    ("Windows", "Focus up", "Super+k", "focus up"),
    ("Windows", "Focus right", "Super+l", "focus right"),
    ("Windows", "Move left", "Super+Shift+h", "move left"),
    ("Windows", "Move down", "Super+Shift+j", "move down"),
    ("Windows", "Move up", "Super+Shift+k", "move up"),
    ("Windows", "Move right", "Super+Shift+l", "move right"),
    (
        "Windows",
        "Switch tiled or floating focus",
        "Super+space",
        "focus mode_toggle",
    ),
    (
        "Layout",
        "Split horizontally",
        "Super+b",
        "split horizontal",
    ),
    (
        "Layout",
        "Toggle split direction",
        "Super+e",
        "layout toggle",
    ),
    ("Layout", "Resize mode", "Super+r", "resize-mode"),
    ("Tools", "Lock screen", "Ctrl+Shift+l", "lock-session"),
    ("Tools", "Reload configuration", "Super+Shift+c", "reload"),
    (
        "Tools",
        "Session options",
        "Super+Shift+e",
        "exec picklede-tools power",
    ),
    (
        "Tools",
        "Lock to workspace",
        "Super+Ctrl+Shift+l",
        "lock workspace",
    ),
];

pub fn add_sway_bindings(config: &mut Config) {
    for &(_, _, key, cmd) in SWAY {
        config
            .bindings
            .entry(key.to_owned())
            .or_insert_with(|| cmd.to_owned());
    }
}

const AUDIO: &[(&str, &str, &str, &str)] = &[
    (
        "Audio",
        "Volume up",
        "xf86audioraisevolume",
        "exec wpctl set-volume -l 1 @DEFAULT_AUDIO_SINK@ 5%+",
    ),
    (
        "Audio",
        "Volume down",
        "xf86audiolowervolume",
        "exec wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%-",
    ),
    (
        "Audio",
        "Mute or unmute",
        "xf86audiomute",
        "exec wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle",
    ),
];

pub fn volume_step(config: &mut Config, step: u8) {
    for &(_, _, key, cmd) in &AUDIO[..2] {
        if let Some(value) = config.bindings.get_mut(key)
            && value == cmd
        {
            *value = cmd.replace("5%", &format!("{step}%"));
        }
    }
}

// These commands also have built-in bindings when absent from config.toml.
const BUILTIN: &[(&str, &str, &str, &str)] = &[
    ("Windows", "Next window", "Super+space", "focus next"),
    (
        "Windows",
        "Toggle floating",
        "Super+Shift+space",
        "floating",
    ),
    ("Windows", "Toggle fullscreen", "Super+f", "fullscreen"),
    ("Windows", "Close window", "Super+Shift+q", "close"),
    (
        "Windows",
        "Show scratchpad",
        "Super+minus",
        "scratchpad show",
    ),
    (
        "Windows",
        "Hide in scratchpad",
        "Super+Shift+minus",
        "scratchpad hide",
    ),
    ("Layout", "Horizontal tiles", "Super+e", "layout horizontal"),
    (
        "Layout",
        "Vertical tiles",
        "Super+Shift+e",
        "layout vertical",
    ),
    ("Layout", "Tabbed layout", "Super+w", "layout tabbed"),
    ("Layout", "Stacked layout", "Super+s", "layout stacked"),
    (
        "Layout",
        "Split horizontally",
        "Super+h",
        "split horizontal",
    ),
    ("Layout", "Split vertically", "Super+v", "split vertical"),
    ("Tools", "Lock screen", "Super+l", "lock-session"),
];

#[derive(Default)]
pub struct Overrides {
    pub dispatch: Bindings,
    saved: Bindings,
}

fn actions(
    config: &Config,
) -> impl Iterator<Item = (&'static str, &'static str, &'static str, &str)> {
    SESSION
        .iter()
        .chain(BUILTIN)
        .chain(SWAY)
        .chain(AUDIO)
        .filter_map(move |&(group, label, key, command)| {
            let active = match config.bindings.get(key) {
                Some(value) if value == command => value.as_str(),
                Some(value) if key == "Super+return" && value == "exec picklede-terminal" => value,
                Some(value)
                    if group == "Audio"
                        && [1, 2, 10]
                            .iter()
                            .any(|n| command.replace("5%", &format!("{n}%")) == *value) =>
                {
                    value
                }
                Some(value)
                    if key == "Super+return"
                        && value.starts_with("exec /")
                        && value.ends_with("/picklede-terminal")
                        && value.split_whitespace().count() == 2 =>
                {
                    value
                }
                Some(value)
                    if key == "Super+Shift+escape" && value == "exec picklede-preview-power" =>
                {
                    value
                }
                Some(_) => return None,
                None if key == "Super+d" => "launcher",
                None if key == "Super+return" => "exec alacritty",
                None if BUILTIN
                    .iter()
                    .any(|entry| entry.2 == key && entry.3 == command) =>
                {
                    command
                }
                None => return None,
            };
            Some((group, label, key, active))
        })
}

fn reserved(config: &Config) -> BTreeSet<String> {
    let mut keys = BTreeSet::from_iter(config.bindings.keys().cloned());
    keys.extend(BUILTIN.iter().map(|entry| entry.2.to_owned()));
    for key in [
        "Super+d",
        "Super+return",
        "Super+Shift+u",
        "Super+Shift+l",
        "Super+Shift+r",
    ] {
        keys.insert(key.into());
    }
    for n in 0..=9 {
        keys.insert(format!("Super+{n}"));
        keys.insert(format!("Super+Shift+{n}"));
    }
    for modifier in ["", "Ctrl+", "Alt+", "Ctrl+Alt+"] {
        for direction in ["left", "right", "up", "down"] {
            keys.insert(format!("Super+{modifier}{direction}"));
            keys.insert(format!("Super+{modifier}Shift+{direction}"));
        }
    }
    keys
}

// The editor never captures bare typing keys or modifier-only combinations.
fn destination(value: &str) -> Result<String, String> {
    let key = chord(value.split('+').collect())?;
    let sym = key.rsplit('+').next().unwrap_or_default();
    let special = matches!(
        sym,
        "print" | "xf86audioraisevolume" | "xf86audiolowervolume" | "xf86audiomute"
    ) || sym
        .strip_prefix('f')
        .and_then(|s| s.parse::<u8>().ok())
        .is_some_and(|n| (1..=12).contains(&n));
    let normal = (sym.len() == 1 && sym.as_bytes()[0].is_ascii_alphanumeric())
        || matches!(
            sym,
            "left"
                | "right"
                | "up"
                | "down"
                | "return"
                | "space"
                | "tab"
                | "escape"
                | "delete"
                | "backspace"
                | "home"
                | "end"
                | "comma"
                | "period"
                | "minus"
                | "slash"
        );
    let modified = ["Super+", "Ctrl+", "Alt+"]
        .iter()
        .any(|prefix| key.starts_with(prefix));
    if !(special || normal && modified) {
        return Err("choose a shortcut with Super, Ctrl or Alt".into());
    }
    Ok(key)
}

pub fn prepare(config: &Config, saved: Bindings) -> Result<Overrides, String> {
    if saved.is_empty() {
        return Ok(Overrides::default());
    }
    if saved.len() > SESSION.len() + BUILTIN.len() + SWAY.len() + AUDIO.len() {
        return Err("too many keyboard shortcuts".into());
    }
    let keys = reserved(config);
    let mut dispatch = Bindings::new();
    let mut normalized = Bindings::new();
    for (original, target) in saved {
        let Some((_, title, _, command)) = actions(config).find(|a| a.2 == original) else {
            return Err(format!("profile no longer provides {original}"));
        };
        let target = destination(&target)?;
        if target == original {
            continue;
        }
        if keys.contains(&target) || dispatch.contains_key(&target) {
            return Err(format!(
                "{target} is already assigned. Choose another shortcut for {title}."
            ));
        }
        dispatch.insert(original.clone(), "disabled".into());
        dispatch.insert(target.clone(), command.to_owned());
        normalized.insert(original, target);
    }
    Ok(Overrides {
        dispatch,
        saved: normalized,
    })
}

// This inventory is requested only when opening the editor or guide.
// No command lines or executable arguments are sent to the client.
pub fn inventory(config: &Config, custom: Option<&Bindings>) -> String {
    let entries: Vec<_> = actions(config)
        .map(|(group, title, key, _)| {
            let current = config.keymap.saved.get(key).map_or(key, String::as_str);
            json!({"group":group, "title":title, "key":key, "current":current})
        })
        .collect();
    let system = custom
        .into_iter()
        .flat_map(|items| items.keys())
        .collect::<Vec<_>>();
    json!({"actions":entries, "reserved":reserved(config), "system":system}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remap(key: &str, target: &str) -> Bindings {
        [(key.to_owned(), target.to_owned())].into()
    }

    #[test]
    fn existing_remap_takes_precedence_over_new_capture_default() {
        let mut config = Config {
            bindings: remap(MARKUP_KEY, MARKUP_COMMAND),
            ..Config::default()
        };
        config
            .bindings
            .insert("Shift+print".into(), "exec picklede-tools region".into());
        let saved = remap("Shift+print", "Shift+Ctrl+Print");
        assert!(inventory(&config, None).contains("Capture and mark up a region"));
        respect_capture_remap(&mut config, &saved);
        let keys = prepare(&config, saved).unwrap();
        assert_eq!(keys.dispatch[MARKUP_KEY], "exec picklede-tools region");
        config
            .bindings
            .insert(MARKUP_KEY.into(), "exec custom".into());
        respect_capture_remap(&mut config, &remap("Shift+print", MARKUP_KEY));
        assert_eq!(config.bindings[MARKUP_KEY], "exec custom");
    }

    #[test]
    fn session_actions_keep_the_profile_command_and_restore_cleanly() {
        let mut config = Config::default();
        let source = "Ctrl+Shift+escape";
        let command = "exec picklede-tools tasks";
        config.bindings = remap(source, command);
        config.keymap = prepare(&config, remap(source, "Shift+Ctrl+A")).unwrap();
        assert_eq!(config.keymap.dispatch[source], "disabled");
        assert_eq!(config.keymap.dispatch["Ctrl+Shift+a"], command);
        assert_eq!(config.bindings[source], command);
        let data: serde_json::Value = serde_json::from_str(&inventory(&config, None)).unwrap();
        let actions = data["actions"].as_array().unwrap();
        let action = actions.iter().find(|item| item["key"] == source).unwrap();
        assert_eq!(action["current"], "Ctrl+Shift+a");
        config.keymap = prepare(&config, Bindings::new()).unwrap();
        assert!(config.keymap.dispatch.is_empty());
        assert!(config.keymap.saved.is_empty());
        assert_eq!(config.bindings[source], command);
        assert!(
            prepare(&config, remap(source, source))
                .unwrap()
                .saved
                .is_empty()
        );
    }

    #[test]
    fn profile_bindings_and_gnome_commands_stay_private() {
        let mut config = Config {
            bindings: remap("Super+d", "exec private-app --private-argument"),
            ..Config::default()
        };
        config.bindings.insert("Super+e".into(), "disabled".into());
        let system = remap("Ctrl+f5", "exec private-command");
        let report = inventory(&config, Some(&system));
        assert!(!report.contains("private"));
        let data: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(data["system"], json!(["Ctrl+f5"]));
        for key in ["Super+d", "Super+e"] {
            assert!(data["reserved"].as_array().unwrap().contains(&json!(key)));
            assert!(
                data["actions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|row| row["key"] != key)
            );
            assert!(prepare(&config, remap(key, "f3")).is_err());
        }
    }

    #[test]
    fn reserved_keys_invalid_combinations_and_duplicate_targets_are_rejected() {
        let config = Config {
            bindings: remap("Ctrl+z", "exec custom"),
            ..Config::default()
        };
        for target in [
            "Super+1",
            "Super+Shift+0",
            "Super+Ctrl+Shift+left",
            "Super+Shift+r",
            "Super+Shift+u",
            "Super+w",
            "Ctrl+Z",
            "a",
            "Shift+a",
            "space",
            "f13",
            "Ctrl+Ctrl+t",
            "Super+",
            "Super+Shift_L",
            "exec program",
        ] {
            assert!(
                prepare(&config, remap("Super+e", target)).is_err(),
                "{target}"
            );
        }
        let mut changes = remap("Super+e", "Super+Ctrl+k");
        changes.extend(remap("Super+s", "Ctrl+Super+K"));
        assert!(prepare(&config, changes).is_err());
        assert!(prepare(&config, remap("missing", "f3")).is_err());
        let keys = prepare(&config, remap("Super+e", "F2")).unwrap();
        assert_eq!(keys.dispatch["f2"], "layout horizontal");
        assert!(prepare(&config, remap("Super+w", "Alt+Shift+slash")).is_ok());
    }
}

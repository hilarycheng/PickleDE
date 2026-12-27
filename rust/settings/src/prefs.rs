use crate::ipc::Endpoint;
use anyhow::Result;
use gio::prelude::*;
use glib::variant::FromVariant;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    env,
    rc::Rc,
    time::Duration,
};

const SCHEMAS: &[&str] = &[
    "desktop.input-sources",
    "desktop.peripherals.keyboard",
    "desktop.peripherals.mouse",
    "desktop.peripherals.touchpad",
    "desktop.interface",
    "desktop.background",
    "desktop.session",
    "desktop.screensaver",
    "settings-daemon.plugins.media-keys",
];

pub struct Settings {
    ctl: Rc<Endpoint>,
    items: BTreeMap<&'static str, gio::Settings>,
    custom_schema: Option<gio::SettingsSchema>,
    custom: RefCell<BTreeMap<String, gio::Settings>>,
    desktop_wallpaper: Cell<bool>,
    locked: Cell<bool>,
    pending: Cell<bool>,
    legacy: Cell<bool>,
    generation: Cell<u64>,
    applied: RefCell<Option<Value>>,
}

fn valid_path(path: &str) -> bool {
    path.len() > 2
        && path.starts_with('/')
        && path.ends_with('/')
        && path[1..path.len() - 1].split('/').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
        })
}

fn binding(value: &str) -> Option<String> {
    let key = value
        .replace("<Super>", "Super+")
        .replace("<Primary>", "Ctrl+")
        .replace("<Control>", "Ctrl+")
        .replace("<Shift>", "Shift+")
        .replace("<Alt>", "Alt+");
    let mut parts = key.rsplit('+');
    let last = parts.next()?;
    (!last.is_empty()
        && last.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        && parts.all(|part| matches!(part, "Super" | "Shift" | "Ctrl" | "Alt")))
    .then_some(key)
}

fn keyboard(sources: &[(String, String)], index: usize) -> (&str, &str) {
    let split = index.min(sources.len());
    let name = sources[split..]
        .iter()
        .chain(&sources[..split])
        .find(|(kind, _)| kind == "xkb")
        .map_or("us", |(_, name)| name.as_str());
    name.split_once('+').unwrap_or((name, ""))
}

fn image(uri: &str, option: &str) -> Option<Value> {
    let mode = match option {
        "none" => return None,
        "scaled" => "fit",
        "centered" => "center",
        "stretched" => "stretch",
        "spanned" => "span",
        "wallpaper" => "tile",
        _ => "fill",
    };
    if !uri.starts_with("file://") || uri.contains('\0') {
        return None;
    }
    let (path, host) = glib::filename_from_uri(uri).ok()?;
    if host.is_some_and(|name| !name.is_empty() && !name.eq_ignore_ascii_case("localhost"))
        || !path.is_absolute()
        || path.as_os_str().len() >= 4096
        || !path.is_file()
    {
        return None;
    }
    Some(json!({"path": path.to_str()?, "mode": mode}))
}

impl Settings {
    pub fn new(ctl: Rc<Endpoint>) -> Rc<Self> {
        let source = gio::SettingsSchemaSource::default();
        let lookup = |name: &str| source.as_ref()?.lookup(&format!("org.gnome.{name}"), true);
        let mut items = BTreeMap::new();
        for &suffix in SCHEMAS {
            if let Some(schema) = lookup(suffix) {
                items.insert(
                    suffix.rsplit('.').next().unwrap(),
                    gio::Settings::new_full(&schema, gio::SettingsBackend::NONE, None),
                );
            } else {
                eprintln!("picklede-settings: Missing schema org.gnome.{suffix}");
            }
        }
        let prefs = Rc::new(Self {
            ctl,
            items,
            custom_schema: lookup("settings-daemon.plugins.media-keys.custom-keybinding"),
            custom: RefCell::default(),
            desktop_wallpaper: Cell::new(
                env::var_os("PICKLEDE_WALLPAPER").is_some_and(|v| !v.is_empty()),
            ),
            locked: Cell::new(false),
            pending: Cell::new(false),
            legacy: Cell::new(false),
            generation: Cell::new(0),
            applied: RefCell::default(),
        });
        for item in prefs.items.values() {
            prefs.listen(item);
        }
        prefs
    }

    fn listen(self: &Rc<Self>, item: &gio::Settings) {
        let weak = Rc::downgrade(self);
        item.connect_changed(None, move |_, _| {
            if let Some(prefs) = weak.upgrade() {
                prefs.request(false);
            }
        });
    }

    fn get<T: FromVariant>(&self, group: &str, key: &str) -> Option<T> {
        let item = self.items.get(group)?;
        if !item.settings_schema()?.has_key(key) {
            return None;
        }
        item.value(key).get()
    }

    fn text(&self, group: &str, key: &str) -> String {
        self.get(group, key).unwrap_or_default()
    }

    fn shortcuts(self: &Rc<Self>) -> BTreeMap<String, String> {
        let Some(schema) = &self.custom_schema else {
            return BTreeMap::new();
        };
        let mut paths = self
            .get::<Vec<String>>("media-keys", "custom-keybindings")
            .unwrap_or_default();
        paths.truncate(64);
        let mut custom = self.custom.borrow_mut();
        custom.retain(|path, _| paths.contains(path));
        let mut result = BTreeMap::new();
        for path in paths.into_iter().filter(|path| valid_path(path)) {
            let item = custom.entry(path.clone()).or_insert_with(|| {
                let item = gio::Settings::new_full(schema, gio::SettingsBackend::NONE, Some(&path));
                self.listen(&item);
                item
            });
            let command = item.string("command");
            if let Some(key) = binding(&item.string("binding"))
                && !command.is_empty()
            {
                result.insert(key, command.into());
            }
        }
        result
    }

    fn snapshot(self: &Rc<Self>) -> Value {
        let sources = self
            .get::<Vec<(String, String)>>("input-sources", "sources")
            .unwrap_or_default();
        let (layout, variant) = keyboard(
            &sources,
            self.get::<u32>("input-sources", "current").unwrap_or(0) as usize,
        );
        let interval = self
            .get::<u32>("keyboard", "repeat-interval")
            .unwrap_or(40)
            .max(4);
        let rate = if self.get("keyboard", "repeat").unwrap_or(true) {
            ((1000.0 / f64::from(interval)).round_ties_even() as u32).max(1)
        } else {
            0
        };
        let idle = self.get::<u32>("session", "idle-delay").unwrap_or(300);
        let lock = if idle > 0 && self.get("screensaver", "lock-enabled").unwrap_or(true) {
            u64::from(idle) + u64::from(self.get::<u32>("screensaver", "lock-delay").unwrap_or(0))
        } else {
            0
        };
        let light = self.text("interface", "color-scheme") != "prefer-dark";
        let mut prefs = json!({
            "layout": layout, "variant":variant,
            "options":self.get::<Vec<String>>("input-sources","xkb-options").unwrap_or_default().join(","),
            "delay":self.get::<u32>("keyboard","delay").unwrap_or(200).min(10000),
            "rate":rate, "shortcuts":self.shortcuts(), "light":light,
            "idle_lock":lock, "idle_blank":if lock>0 { lock+30 } else { 0 },
        });
        if !self.legacy.get() {
            for kind in ["mouse", "touchpad"] {
                if !self.items.contains_key(kind) {
                    continue;
                }
                prefs[kind] = json!({
                    "speed":self.get::<f64>(kind,"speed").unwrap_or(0.).clamp(-1.,1.),
                    "natural_scroll":self.get::<bool>(kind,"natural-scroll").unwrap_or(false),
                    "left_handed":self.get::<bool>("mouse","left-handed").unwrap_or(false),
                });
                if kind == "touchpad" {
                    match self.text(kind, "left-handed").as_str() {
                        "left" => prefs[kind]["left_handed"] = true.into(),
                        "right" => prefs[kind]["left_handed"] = false.into(),
                        _ => {}
                    }
                    prefs[kind]["tap_to_click"] = self
                        .get::<bool>(kind, "tap-to-click")
                        .unwrap_or(false)
                        .into();
                    let events = self.text(kind, "send-events");
                    if matches!(
                        events.as_str(),
                        "enabled" | "disabled" | "disabled-on-external-mouse"
                    ) {
                        prefs[kind]["send_events"] = events.into();
                    }
                }
            }
            if !self.desktop_wallpaper.get() {
                let mut uri = self.text("background", "picture-uri-dark");
                if light || uri.is_empty() {
                    uri = self.text("background", "picture-uri");
                }
                if let Some(value) = image(&uri, &self.text("background", "picture-options")) {
                    prefs["background"] = value;
                }
            }
        }
        prefs
    }

    pub fn update(self: &Rc<Self>, event: &Value) {
        let locked = event["locked"] == true;
        let unlocked = self.locked.replace(locked) && !locked;
        let changed = event.get("wallpaper").is_some_and(|v| {
            let active = v.as_str().is_some();
            self.desktop_wallpaper.replace(active) != active
        });
        if unlocked || changed {
            self.request(unlocked);
        }
    }

    pub fn request(self: &Rc<Self>, force: bool) {
        self.generation.set(self.generation.get().wrapping_add(1));
        if force {
            self.applied.take();
        }
        if self.pending.replace(true) {
            return;
        }
        let prefs = self.clone();
        glib::spawn_future_local(async move {
            if !force {
                glib::timeout_future(Duration::from_millis(120)).await;
            }
            loop {
                let generation = prefs.generation.get();
                if !prefs.locked.get()
                    && let Err(error) = prefs.apply().await
                {
                    eprintln!("picklede-settings: {error}");
                }
                if prefs.generation.get() == generation {
                    break;
                }
            }
            prefs.pending.set(false);
        });
    }

    async fn apply(self: &Rc<Self>) -> Result<()> {
        let mut current = self.snapshot();
        if self.applied.borrow().as_ref() == Some(&current) {
            return Ok(());
        }
        if let Err(error) = self.ctl.send(&format!("settings {current}")).await {
            // Keep a newer bridge usable while an older compositor finishes its session.
            if self.legacy.get() || !error.to_string().contains("unknown field") {
                return Err(error);
            }
            self.legacy.set(true);
            current = self.snapshot();
            self.ctl.send(&format!("settings {current}")).await?;
        }
        self.applied.replace(Some(current));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_language() {
        let sources = [
            ("xkb".into(), "de+neo".into()),
            ("ibus".into(), "engine".into()),
            ("xkb".into(), "us".into()),
        ];
        assert_eq!(keyboard(&sources, 1), ("us", ""));
        assert_eq!(keyboard(&sources, 3), ("de", "neo"));
        assert_eq!(keyboard(&[], 0), ("us", ""));
        assert_eq!(
            binding("<Primary><Shift>T").as_deref(),
            Some("Ctrl+Shift+T")
        );
        assert!(binding("<Unknown>a").is_none());
        assert!(!valid_path("/bad//path/"));
        assert!(valid_path("/valid/path/"));
    }

    #[test]
    fn backgrounds_stay_local() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("wall paper.png");
        std::fs::write(&file, []).unwrap();
        let uri = glib::filename_to_uri(&file, None).unwrap();
        assert_eq!(image(&uri, "scaled").unwrap()["mode"], "fit");
        assert_eq!(image(&uri, "spanned").unwrap()["mode"], "span");
        assert!(image(&uri, "none").is_none());
        assert!(image(&uri.replace("file://", "file://remote"), "zoom").is_none());
        assert!(image("https://invalid/", "zoom").is_none());
    }
}

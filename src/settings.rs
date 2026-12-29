use crate::{ServerState, config};
use serde::Deserialize;
use smithay::input::keyboard::XkbConfig;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize, PartialEq, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct PointerSettings {
    pub speed: f64,
    pub natural_scroll: bool,
    pub left_handed: bool,
    #[serde(default)]
    pub tap_to_click: bool,
    #[serde(default = "enabled")]
    pub send_events: String,
}

fn enabled() -> String {
    "enabled".into()
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Background {
    pub path: String,
    pub mode: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    layout: String,
    variant: String,
    options: String,
    rate: i32,
    delay: i32,
    pub idle_lock: u64,
    pub idle_blank: u64,
    pub light: bool,
    pub shortcuts: BTreeMap<String, String>,
    pub mouse: Option<PointerSettings>,
    pub touchpad: Option<PointerSettings>,
    pub background: Option<Background>,
}

impl ServerState {
    // On demand only. Never expose custom commands, device names or paths.
    pub fn input_status(&self) -> String {
        let prefs = self.preferences.as_ref();
        #[cfg(feature = "standalone")]
        let devices = self.pointer_devices();
        #[cfg(not(feature = "standalone"))]
        let devices = serde_json::Value::Null;
        serde_json::json!({
            "mouse": prefs.and_then(|p| p.mouse.as_ref()),
            "touchpad": prefs.and_then(|p| p.touchpad.as_ref()),
            "keyboard": prefs.map(|p| serde_json::json!({
                "layout": p.layout, "variant": p.variant, "rate": p.rate, "delay": p.delay
            })),
            "devices": devices
        })
        .to_string()
    }

    pub fn preferences(&mut self, json: &str) -> Result<(), String> {
        let mut prefs: Preferences = serde_json::from_str(json).map_err(|e| e.to_string())?;
        if prefs.layout.is_empty()
            || [&prefs.layout, &prefs.variant, &prefs.options]
                .iter()
                .any(|s| {
                    s.len() > 512
                        || !s
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"-_:,".contains(&c))
                })
            || !(0..=250).contains(&prefs.rate)
            || !(0..=10000).contains(&prefs.delay)
            || prefs.shortcuts.len() > 64
            || prefs.mouse.iter().chain(&prefs.touchpad).any(|pointer| {
                !(-1.0..=1.0).contains(&pointer.speed)
                    || !matches!(
                        pointer.send_events.as_str(),
                        "enabled" | "disabled" | "disabled-on-external-mouse"
                    )
            })
        {
            return Err("invalid input settings".into());
        }
        if prefs.background.as_ref().is_some_and(|image| {
            !std::path::Path::new(&image.path).is_absolute()
                || image.path.len() >= 4096
                || image.path.contains('\0')
                || !matches!(
                    image.mode.as_str(),
                    "fill" | "fit" | "center" | "stretch" | "tile" | "span"
                )
        }) {
            return Err("invalid wallpaper settings".into());
        }
        for (key, command) in std::mem::take(&mut prefs.shortcuts) {
            config::argv(&command)?;
            let key = config::chord(key.split('+').collect())?;
            prefs.shortcuts.insert(key, format!("exec {command}"));
        }
        let keyboard = self.keyboard.clone();
        if self.preferences.as_ref().is_none_or(|p| {
            p.layout != prefs.layout || p.variant != prefs.variant || p.options != prefs.options
        }) {
            keyboard
                .set_xkb_config(
                    self,
                    XkbConfig {
                        rules: "evdev",
                        model: "pc105",
                        layout: &prefs.layout,
                        variant: &prefs.variant,
                        options: Some(prefs.options.clone()),
                    },
                )
                .map_err(|_| "invalid XKB keymap")?;
        }
        keyboard.change_repeat_info(prefs.rate, prefs.delay);
        // A narrow tab can change background without having a text label.
        if self.config.theme.is_none()
            && self.preferences.as_ref().is_some_and(|p| p.light) != prefs.light
        {
            self.frame_damage = None;
        }
        #[cfg(feature = "standalone")]
        if self
            .preferences
            .as_ref()
            .and_then(|p| p.background.as_ref())
            != prefs.background.as_ref()
        {
            self.background.set_local(prefs.background.as_ref());
            self.frame_damage = None;
        }
        self.preferences = Some(prefs);
        self.repaint = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::ServerState;
    use smithay::reexports::wayland_server::Display;
    #[test]
    fn live_settings_are_atomic_and_blocked_during_lock() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let msg = r#"settings {"layout":"gb","variant":"","options":"","delay":500,"rate":30,"shortcuts":{"Ctrl+Alt+t":"alacritty"},"light":true,"idle_lock":9,"idle_blank":15}"#;
        state.command(msg).unwrap();
        assert!(state.command(&msg.replace("500", "-1")).is_err());
        assert!(
            state
                .command(&msg.replace("Ctrl+Alt+t", "Invalid+q"))
                .is_err()
        );
        let prefs = state.preferences.as_ref().unwrap();
        assert_eq!(prefs.shortcuts["Ctrl+Alt+t"], "exec alacritty");
        assert_eq!(prefs.delay, 500);
        assert_eq!(prefs.idle_lock, 9);
        assert!(prefs.mouse.is_none() && prefs.touchpad.is_none() && prefs.background.is_none());
        let status: serde_json::Value = serde_json::from_str(&state.input_status()).unwrap();
        assert!(status["mouse"].is_null() && status["devices"].is_null());
        assert_eq!(status["keyboard"]["layout"], "gb");
        assert!(!state.input_status().contains("alacritty"));
        let mut native: serde_json::Value = serde_json::from_str(&msg[9..]).unwrap();
        native["mouse"] = serde_json::json!({
            "speed": 0.25, "natural_scroll": true, "left_handed": false
        });
        native["touchpad"] = serde_json::json!({
            "speed": -0.5, "natural_scroll": true, "left_handed": false,
            "tap_to_click": true, "send_events": "disabled-on-external-mouse"
        });
        native["background"] = serde_json::json!({"path": "/tmp/example.png", "mode": "fit"});
        state.preferences(&native.to_string()).unwrap();
        for (section, key, value) in [
            ("mouse", "speed", serde_json::json!(1.01)),
            ("touchpad", "send_events", serde_json::json!("invalid")),
            ("background", "path", serde_json::json!("relative.png")),
            ("background", "mode", serde_json::json!("invalid")),
        ] {
            let mut invalid = native.clone();
            invalid[section][key] = value;
            assert!(state.preferences(&invalid.to_string()).is_err());
        }
        let prefs = state.preferences.as_ref().unwrap();
        let status: serde_json::Value = serde_json::from_str(&state.input_status()).unwrap();
        assert_eq!(status["mouse"]["natural_scroll"], true);
        assert_eq!(status["touchpad"]["speed"], -0.5);
        assert!(status["devices"].is_null());
        assert!(!state.input_status().contains("example.png"));
        assert_eq!(prefs.mouse.as_ref().unwrap().send_events, "enabled");
        assert!(prefs.touchpad.as_ref().unwrap().tap_to_click);
        assert_eq!(prefs.background.as_ref().unwrap().mode, "fit");
        state.isolate();
        assert!(state.command(msg).is_err());
        state.shell.last_input -= std::time::Duration::from_secs(16);
        state.idle();
        assert!(state.shell.blank);
        state.activity();
        assert!(!state.shell.blank);
    }
}

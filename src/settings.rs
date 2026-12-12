use crate::{ServerState, config};
use serde::Deserialize;
use smithay::input::keyboard::XkbConfig;
use std::collections::BTreeMap;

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
}

impl ServerState {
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
        {
            return Err("invalid input settings".into());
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
        state.isolate();
        assert!(state.command(msg).is_err());
        state.shell.last_input -= std::time::Duration::from_secs(16);
        state.idle();
        assert!(state.shell.blank);
        state.activity();
        assert!(!state.shell.blank);
    }
}

use crate::{
    ServerState, output_size,
    space::{self, Command},
    tree::Id,
};
use smithay::{
    input::keyboard::{KeysymHandle, ModifiersState, xkb},
    utils::{Rectangle, SERIAL_COUNTER},
    wayland::shell::xdg::ToplevelSurface,
};

impl ServerState {
    pub fn focus_window(&mut self) {
        self.repaint = true;
        self.x11.pending_focus = None;
        if self.shell.locked || self.shell.exclusive().is_some() {
            return;
        }
        let focus = self
            .windows
            .iter()
            .find(|(i, _)| Some(*i) == self.desktop.current().focus)
            .map(|(_, top)| top.wl_surface().clone())
            .or_else(|| {
                let id = self.desktop.current().focus?;
                let surface = self.x11.window(id)?.wl_surface();
                // XWayland can associate a surface before it commits the first visible buffer.
                if surface
                    .as_ref()
                    .is_none_or(|s| self.mapped_root(s).is_none())
                {
                    self.x11.pending_focus = Some(id);
                    return None;
                }
                surface
            });
        self.keyboard
            .clone()
            .set_focus(self, focus, SERIAL_COUNTER.next_serial());
        self.clear_unfocused_clipboard();
        self.repaint = true;
    }

    pub fn select_window(&mut self, id: Id) {
        self.desktop.select(id);
        self.focus_window();
    }

    pub fn client_fullscreen(&mut self, top: &ToplevelSurface, enabled: bool) {
        if let Some(&(id, _)) = self.windows.iter().find(|(_, w)| w == top) {
            let mut expected = None;
            if !self.shell.locked
                && let Some(ws) = self.desktop.locate(id)
                && !self.desktop.spaces[ws].hidden(id)
            {
                let space = &mut self.desktop.spaces[ws];
                if (space.fullscreen == Some(id)) != enabled {
                    let select = enabled && space.focus != Some(id);
                    space.set_fullscreen(id, enabled);
                    if select && ws == self.desktop.active {
                        self.focus_window();
                    }
                    self.repaint = true;
                }
                if self.desktop.visible.contains(&ws) && self.desktop.spaces[ws].focus == Some(id) {
                    expected = Some(enabled);
                }
            }
            crate::layout::reply_to_state_request(top, expected);
        } else {
            // A client can request or cancel fullscreen before its first buffer.
            let changed = if enabled {
                self.initial_fullscreen.insert(top.wl_surface().clone())
            } else {
                self.initial_fullscreen.remove(top.wl_surface())
            };
            if top.is_initial_configure_sent() {
                if changed {
                    self.configure_new_toplevel(top);
                }
                crate::layout::reply_to_state_request(top, None);
            }
        }
    }

    pub fn command(&mut self, command: &str) -> Result<(), String> {
        if self.shell.locked {
            return Err("session locked".into());
        }
        if matches!(command, "resize-mode" | "resize-end") {
            self.resize_mode = command == "resize-mode" && !self.resize_mode;
            self.publish();
            return Ok(());
        }
        if command == "logout" {
            if std::env::var("PICKLEDE_SESSION").as_deref() != Ok("1")
                || std::env::var_os("PICKLEDE_PREVIEW_DIR").is_some()
            {
                return Err("Not a login session".into());
            }
            return self.frames.as_ref().ok_or("No login event loop")?.logout();
        }
        if command == "lock-session" {
            return self.start_locker();
        }
        if command == "preferences" {
            // Match the GTK launcher's policy without serializing all windows.
            let existing = self
                .windows
                .iter()
                .filter_map(|(id, top)| {
                    if !Self::settings_window(top) {
                        return None;
                    }
                    Some((*id, self.desktop.locate(*id)?))
                })
                .min_by_key(|(_, workspace)| *workspace != self.desktop.active);
            if let Some((id, workspace)) = existing {
                let previous = self.desktop.visible.clone();
                self.desktop.recall_settings(id, workspace);
                self.focus_after_navigation(&previous);
                return Ok(());
            }
            // The normal launcher serializes simultaneous first clicks.
            return self.command("exec picklede-preferences");
        }
        if let Some(json) = command.strip_prefix("settings ") {
            return self.preferences(json);
        }
        let words: Vec<_> = command.split_whitespace().collect();
        if let ["clipboard", "clear"] = words.as_slice() {
            self.clipboard.clear_history();
            return Ok(());
        }
        if let ["clipboard", "restore", id] = words.as_slice() {
            return self.restore(id.parse().map_err(|_| "invalid item number")?);
        }
        if command == "share start" {
            if self.previewing_outputs() {
                return Err("finish the display preview before screen sharing".into());
            }
            self.access.enabled = true;
            self.access.sessions.enable(self.desktop.visible.len());
            return Ok(());
        }
        if command == "share stop" {
            self.revoke_sharing();
            return Ok(());
        }
        if self.placement_command(&words, command)? {
            return Ok(());
        }
        match words.as_slice() {
            ["reload"] => return self.reload(true),
            ["retry", "xwayland"] => return self.start_xwayland(),
            ["retry", name] => return self.retry_service(name),
            ["restart", name] => return self.restart_service(name),
            ["launcher"] | ["exec", ..] => {
                let args = if words[0] == "launcher" {
                    self.config.launcher()
                } else {
                    crate::config::argv(
                        command
                            .trim_start()
                            .strip_prefix("exec")
                            .unwrap()
                            .trim_start(),
                    )?
                };
                self.reap();
                // Suppress repeated shortcuts even before the picker has mapped.
                if words[0] == "launcher" && self.launcher_pid.is_some() {
                    return Ok(());
                }
                if self.children.len() >= 256 {
                    return Err("too many running programs".into());
                }
                let child = self.launch(&args)?;
                if words[0] == "launcher" {
                    self.launcher_pid = Some(child.id());
                }
                self.children.push(child);
                return Ok(());
            }
            _ => {}
        }
        if self.desktop_command(&words)? {
            return Ok(());
        }
        let action = space::parse(&words)?;
        if action == Command::Close {
            if let Some(window) = self
                .desktop
                .current()
                .focus
                .and_then(|i| self.x11.window(i))
            {
                return window.close().map_err(|e| e.to_string());
            }
            let (_, top) = self
                .windows
                .iter()
                .find(|(i, _)| Some(*i) == self.desktop.current().focus)
                .ok_or("no focused window")?;
            top.send_close();
            return Ok(());
        }
        let effects = self.config.effects;
        let area = if matches!(action, Command::Resize(..))
            && (effects.inner_gap > 0 || effects.outer_gap > 0)
        {
            self.work_area(self.desktop.assigned[self.desktop.active])
        } else {
            Rectangle::from_size(output_size().into())
        };
        if self.config.sway_shortcuts
            && let Command::Move(direction) = action
            && self
                .desktop
                .current()
                .focus
                .is_some_and(|id| self.desktop.current().floating(id))
        {
            use crate::tree::Direction::*;
            let (dx, dy) = match direction {
                Left => (-10, 0),
                Right => (10, 0),
                Up => (0, -10),
                Down => (0, 10),
            };
            self.desktop
                .current_mut()
                .apply(Command::Offset(dx, dy), area)?;
        } else if self.resize_mode
            && let Command::Resize(dir, delta) = action
        {
            use crate::tree::Direction::*;
            let space = self.desktop.current_mut();
            if space.focus.is_some_and(|id| space.floating(id)) {
                let size = if matches!(dir, Left | Right) {
                    Command::Size(delta, 0)
                } else {
                    Command::Size(0, delta)
                };
                space.apply(size, area)?;
            } else if space.apply(action, area).is_err() {
                let opposite = match dir {
                    Left => Right,
                    Right => Left,
                    Up => Down,
                    Down => Up,
                };
                space.apply(Command::Resize(opposite, delta), area)?;
            }
        } else {
            self.desktop.current_mut().apply(action, area)?;
            if matches!(
                action,
                Command::Focus(_)
                    | Command::Cycle
                    | Command::ToggleFocus
                    | Command::Hide
                    | Command::Recall
            ) {
                self.desktop.manual_focus();
            }
        }
        self.focus_window();
        Ok(())
    }

    pub fn shortcut(&self, mods: &ModifiersState, key: KeysymHandle<'_>) -> Option<String> {
        let name = xkb::keysym_get_name(key.raw_latin_sym_or_raw_current_sym()?);
        if self.resize_mode && !mods.ctrl && !mods.alt && !mods.logo && !mods.shift {
            let cmd = match name.as_str() {
                "h" | "Left" => "resize left -10",
                "l" | "Right" => "resize right 10",
                "j" | "Down" => "resize down 10",
                "k" | "Up" => "resize up -10",
                "Escape" | "Return" => "resize-end",
                _ => return None,
            };
            return Some(cmd.into());
        }
        if let Some(command) = self
            .preferences
            .as_ref()
            .and_then(|p| p.shortcuts.get(&crate::config::binding(mods, &name)))
        {
            return Some(command.clone());
        }
        if !self.config.keymap.dispatch.is_empty()
            && let Some(command) = self
                .config
                .keymap
                .dispatch
                .get(&crate::config::binding(mods, &name))
        {
            return (command != "disabled").then(|| command.clone());
        }
        if let Some(cmd) = self
            .config
            .bindings
            .get(&crate::config::binding(mods, &name))
        {
            return (cmd != "disabled").then(|| cmd.clone());
        }
        if !mods.logo {
            return None;
        }
        if mods.ctrl || mods.alt {
            let (x, y) = match name.as_str() {
                "Left" => (-20, 0),
                "Right" => (20, 0),
                "Up" => (0, -20),
                "Down" => (0, 20),
                _ => return None,
            };
            if mods.alt {
                let command = if mods.shift { "resize" } else { "move" };
                return Some(format!("{command} {x} {y}"));
            }
            let amount = if mods.shift { -20 } else { 20 };
            return Some(format!("resize {} {amount}", name.to_lowercase()));
        }
        let action = match (name.as_str(), mods.shift) {
            ("Return", false) => "exec alacritty",
            ("l", false) => "lock-session",
            ("u", true) => "unlock",
            ("l", true) => "lock workspace",
            ("d", false) => "launcher",
            ("r", true) => "reload",
            ("0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9", shift) => {
                let cmd = if shift { "move workspace" } else { "workspace" };
                return Some(format!("{cmd} {}", if name == "0" { "10" } else { &name }));
            }
            ("h", false) => "split horizontal",
            ("v", false) => "split vertical",
            ("w", false) => "layout tabbed",
            ("s", false) => "layout stacked",
            ("e", false) => "layout horizontal",
            ("e", true) => "layout vertical",
            ("space", true) => "floating",
            ("space", false) => "focus next",
            ("f", false) => "fullscreen",
            ("q", true) => "close",
            ("minus", true) => "scratchpad hide",
            ("minus", false) => "scratchpad show",
            ("Left" | "Right" | "Up" | "Down", shift) => {
                let cmd = if shift { "move" } else { "focus" };
                return Some(format!("{cmd} {}", name.to_ascii_lowercase()));
            }
            _ => return None,
        };
        Some(action.into())
    }
}

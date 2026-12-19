use smithay::{
    backend::{
        input::{ButtonState, KeyState},
        renderer::utils::with_renderer_surface_state,
    },
    desktop::{WindowSurfaceType, utils::under_from_surface_tree},
    input::{
        keyboard::{FilterResult, Keycode},
        pointer::{ButtonEvent, Focus, MotionEvent},
    },
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Point, SERIAL_COUNTER},
    wayland::compositor::get_parent,
};

use crate::ServerState;

impl ServerState {
    pub(super) fn mapped_root(&self, surface: &WlSurface) -> Option<WlSurface> {
        let mut root = surface.clone();
        loop {
            if !root.is_alive()
                || !with_renderer_surface_state(&root, |state| state.buffer().is_some())
                    .unwrap_or(false)
            {
                return None;
            }
            let Some(parent) = get_parent(&root) else {
                break;
            };
            root = parent;
        }
        self.shell
            .views
            .iter()
            .any(|v| v.surface == root)
            .then_some(root)
    }

    fn surface_under(
        &self,
        location: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        self.shell.views.iter().rev().find_map(|tile| {
            if !tile.rect.to_f64().contains(location) {
                return None;
            }
            self.mapped_root(&tile.surface)?;
            under_from_surface_tree(&tile.surface, location, tile.origin, WindowSurfaceType::ALL)
                .map(|(surface, origin)| (surface, origin.to_f64()))
        })
    }

    pub(super) fn pointer_leave(&mut self) {
        self.pointer_outside = true;
        self.refresh_input_focus(false);
    }

    pub(super) fn refresh_input_focus(&mut self, layout_changed: bool) {
        let keyboard = self.keyboard.clone();
        if keyboard
            .current_focus()
            .is_some_and(|surface| self.mapped_root(&surface).is_none())
        {
            keyboard.set_focus(self, None, SERIAL_COUNTER.next_serial());
            self.clear_unfocused_clipboard();
        }
        let pointer = self.pointer.clone();
        let time = self.started.elapsed().as_millis() as u32;
        if self.pointer_outside
            && !pointer.is_grabbed()
            && self.pressed_buttons.is_empty()
            && pointer.current_focus().is_none()
        {
            return;
        }
        if self.pointer_outside
            || pointer
                .grab_start_data()
                .and_then(|grab| grab.focus)
                .is_some_and(|(surface, _)| self.mapped_root(&surface).is_none())
        {
            if pointer.is_grabbed() {
                pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), time);
            }
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location: pointer.current_location(),
                    serial: SERIAL_COUNTER.next_serial(),
                    time,
                },
            );
            // Clear Smithay's held buttons without delivering releases to a new client.
            for button in std::mem::take(&mut self.pressed_buttons) {
                pointer.button(
                    self,
                    &ButtonEvent {
                        button,
                        state: ButtonState::Released,
                        serial: SERIAL_COUNTER.next_serial(),
                        time,
                    },
                );
            }
            pointer.frame(self);
            if self.pointer_outside {
                return;
            }
        }
        let location = pointer.current_location();
        if layout_changed
            || (!pointer.is_grabbed()
                && pointer.current_focus()
                    != self.surface_under(location).map(|(surface, _)| surface))
        {
            self.pointer_motion(location, time);
        }
    }

    pub(super) fn reset_lock_keyboard(&mut self) {
        let keyboard = self.keyboard.clone();
        keyboard.unset_grab(self);
        keyboard.set_focus(self, None, SERIAL_COUNTER.next_serial());
        self.clear_unfocused_clipboard();
        // wl_keyboard.enter includes held keys. Release them with no client focused.
        let time = self.started.elapsed().as_millis() as u32;
        for key in keyboard.pressed_keys() {
            self.keys_across_lock.insert(key);
            keyboard.input::<(), _>(
                self,
                key,
                KeyState::Released,
                SERIAL_COUNTER.next_serial(),
                time,
                |_, _, _| FilterResult::Forward,
            );
        }
        self.intercepted.clear();
        self.desktop.current_mut().finish_switch();
    }

    // Native input and headless tests share this routing path.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn keyboard_key(&mut self, key: Keycode, state: KeyState, time: u32) {
        // A fresh press also retires a release lost outside the parent surface.
        if self.keys_across_lock.remove(&key) && state == KeyState::Released {
            return;
        }
        self.activity();
        if self.shell.locked && self.keyboard.is_grabbed() {
            self.keyboard.clone().unset_grab(self)
        }
        let action = self.keyboard.clone().input(
            self,
            key,
            state,
            SERIAL_COUNTER.next_serial(),
            time,
            |data, mods, sym| {
                if state == KeyState::Released && !mods.alt {
                    data.desktop.current_mut().finish_switch();
                }
                if let Some(i) = data.intercepted.iter().position(|k| *k == key) {
                    if state == KeyState::Released {
                        data.intercepted.swap_remove(i);
                    }
                    return FilterResult::Intercept(None);
                }
                if state == KeyState::Pressed
                    && !data.shell.locked
                    && let Some(cmd) = data.shortcut(mods, sym)
                {
                    data.intercepted.push(key);
                    return FilterResult::Intercept(Some(cmd));
                }
                FilterResult::Forward
            },
        );
        if let Some(Some(cmd)) = action {
            if let Err(error) = self.command(&cmd) {
                eprintln!("shortcut: {error}");
            }
            // A shortcut such as "share stop" must reach subscribers even on an idle desktop.
            if !self.repaint {
                self.publish();
            }
        }
    }

    pub(super) fn pointer_motion(&mut self, location: Point<f64, Logical>, time: u32) {
        if self.pointer_outside {
            return;
        }
        let pointer = self.pointer.clone();
        let focus = self.surface_under(location);
        pointer.motion(
            self,
            focus,
            &MotionEvent {
                location,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        pointer.frame(self);
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn pointer_button(&mut self, button: u32, state: ButtonState, time: u32) {
        if self.pointer_outside {
            return;
        }
        let pointer = self.pointer.clone();
        let serial = SERIAL_COUNTER.next_serial();
        let was_grabbed = pointer.is_grabbed();
        if state == ButtonState::Pressed {
            let focus = pointer
                .current_focus()
                .and_then(|surface| self.mapped_root(&surface));
            if let Some(menu) = self.shell.menus.last()
                && focus.as_ref() != Some(menu.wl_surface())
                // An exclusive layer above the menu needs the first press of a drag.
                && !self.shell.views.iter().rev()
                    .take_while(|view| &view.surface != menu.wl_surface())
                    .any(|view| view.exclusive && Some(&view.surface) == focus.as_ref())
            {
                let keep = self
                    .shell
                    .menus
                    .iter()
                    .position(|menu| focus.as_ref() == Some(menu.wl_surface()))
                    .map_or(0, |index| index + 1);
                let keyboard = self.keyboard.current_focus();
                let parent = self.shell.menus[0].get_parent_surface();
                let mut restore = false;
                for menu in self.shell.menus.drain(keep..).rev() {
                    restore |= keyboard.as_ref() == Some(menu.wl_surface());
                    crate::shell::dismiss_menu(&menu);
                }
                self.repaint = true;
                if keep == 0 {
                    if restore {
                        if let Some(parent) = parent
                            && !self.shell.passive_panel(&parent)
                            && self.shell.exclusive().is_none()
                            && self.mapped_root(&parent).is_some()
                        {
                            self.keyboard.clone().set_focus(self, Some(parent), serial);
                        } else {
                            self.focus_window();
                        }
                    }
                    return;
                }
            }
            if !was_grabbed
                && !self.shell.locked
                && self.shell.exclusive().is_none()
                && !self
                    .shell
                    .views
                    .iter()
                    .skip(self.shell.background_count)
                    .any(|v| Some(&v.surface) == focus.as_ref())
                && let Some(&(id, _, _)) = self
                    .headers
                    .iter()
                    .find(|(_, rect, _)| rect.to_f64().contains(pointer.current_location()))
            {
                self.select_window(id);
                return;
            }
            if self.pressed_buttons.len() >= 32 || self.pressed_buttons.contains(&button) {
                return;
            }
            self.pressed_buttons.push(button);
            let focus = self.shell.exclusive().or(focus);
            if let Some((id, _)) = self
                .x11
                .views
                .iter()
                .find(|(_, v)| Some(&v.surface) == focus.as_ref())
            {
                self.desktop.select(*id);
                self.repaint = true;
            }
            if let Some((id, _)) = self
                .windows
                .iter()
                .find(|(_, top)| Some(top.wl_surface()) == focus.as_ref())
            {
                self.desktop.select(*id);
                self.repaint = true;
            }
            if !focus.as_ref().is_some_and(|s| self.shell.passive_panel(s)) {
                self.x11.pending_focus = None;
                self.keyboard.clone().set_focus(self, focus, serial);
                self.clear_unfocused_clipboard();
            }
        } else {
            let Some(index) = self.pressed_buttons.iter().position(|held| *held == button) else {
                return;
            };
            self.pressed_buttons.remove(index);
        }
        pointer.button(
            self,
            &ButtonEvent {
                button,
                state,
                serial,
                time,
            },
        );
        if state == ButtonState::Pressed
            && !was_grabbed
            && let Some(start) = pointer.grab_start_data()
        {
            pointer.set_grab(
                self,
                crate::input_grab::TilingGrab::new(start),
                serial,
                Focus::Keep,
            );
        }
        pointer.frame(self);
        if state == ButtonState::Released {
            self.pointer_motion(pointer.current_location(), time);
        }
    }
}

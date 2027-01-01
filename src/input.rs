use smithay::{
    backend::{
        input::{ButtonState, KeyState},
        renderer::utils::with_renderer_surface_state,
    },
    desktop::{WindowSurfaceType, utils::under_from_surface_tree},
    input::{
        keyboard::{FilterResult, Keycode, Keysym},
        pointer::{ButtonEvent, Focus, MotionEvent},
    },
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Point, SERIAL_COUNTER},
    wayland::{compositor::get_parent, selection::data_device::DnDGrab},
};

use crate::ServerState;

pub(super) struct MenuPress {
    pub serial: smithay::utils::Serial,
    pub owner: WlSurface,
    pub released: Option<std::time::Instant>,
}

impl ServerState {
    /// An ungrabbed popup accepts pointer events but leaves keyboard input with its owner.
    /// A focus change can dismiss an extension panel before button release.
    pub(super) fn menu_keyboard_target(&self, surface: &WlSurface) -> WlSurface {
        let mut target = surface.clone();
        let popups = self.xdg_shell.popup_surfaces();
        for _ in 0..popups.len() {
            let Some(menu) = popups.iter().find(|p| p.wl_surface() == &target) else {
                break;
            };
            if self.shell.menus.contains(menu) {
                break;
            }
            let Some(parent) = menu.get_parent_surface().and_then(|s| self.mapped_root(&s)) else {
                break;
            };
            target = parent;
        }
        target
    }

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

    // A painted border belongs to the compositor, outside the client's input area.
    pub(super) fn border_hit(&self, view: &crate::shell::View, at: Point<f64, Logical>) -> bool {
        let Some(border) = self
            .decorations
            .visible_border(view, self.config.effects.style())
        else {
            return false;
        };
        if self.shell.locked || self.shell.blank || view.rect.to_f64().contains(at) {
            return false;
        }
        let width = border.width;
        let mut outer = view.rect;
        outer.loc.x -= width;
        outer.loc.y -= width;
        outer.size.w += 2 * width;
        outer.size.h += 2 * width;
        outer.to_f64().contains(at)
    }

    pub(super) fn surface_under(
        &self,
        location: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        if let Some(view) = self.shell.views.iter().rev().find(|v| {
            v.click_through
                && Some(&v.surface) == self.shell.hover_notice.as_ref()
                && v.rect.to_f64().contains(location)
        }) {
            return Some((view.surface.clone(), view.origin.to_f64()));
        }
        if self.floating_title_at(location).is_some() {
            return None;
        }
        self.shell
            .views
            .iter()
            .rev()
            .filter(|tile| !tile.click_through)
            .take_while(|tile| !self.border_hit(tile, location))
            .find_map(|tile| {
                if !tile.rect.to_f64().contains(location) {
                    return None;
                }
                self.mapped_root(&tile.surface)?;
                under_from_surface_tree(
                    &tile.surface,
                    location,
                    tile.origin,
                    WindowSurfaceType::ALL,
                )
                .map(|(surface, origin)| (surface, origin.to_f64()))
            })
    }

    pub(super) fn pointer_leave(&mut self) {
        self.repaint |= self.title_hit(self.pointer.current_location()).is_some();
        self.decorations.pressed = None;
        self.menu_press = None;
        if self.shell.hover_notice.take().is_some() {
            self.focus_window();
        }
        self.pointer_outside = true;
        self.refresh_input_focus(false);
    }

    pub(super) fn refresh_input_focus(&mut self, layout_changed: bool) {
        if layout_changed
            && self
                .menu_press
                .as_ref()
                .is_some_and(|press| self.mapped_root(&press.owner).is_none())
        {
            self.menu_press = None;
        }
        let keyboard = self.keyboard.clone();
        if keyboard
            .current_focus()
            .is_some_and(|surface| self.mapped_root(&surface).is_none())
        {
            // The Wayland surface can vanish before the X11 UnmapNotify arrives.
            // Restore the visible owner before clearing the popup's X11 focus record.
            if self.x11.popup_focused() && !self.shell.locked && self.shell.exclusive().is_none() {
                self.focus_window();
            } else {
                keyboard.set_focus(self, None, SERIAL_COUNTER.next_serial());
                self.clear_unfocused_clipboard();
            }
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
            #[cfg(feature = "standalone")]
            self.track_motion_focus(None);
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
        } else {
            #[cfg(feature = "standalone")]
            self.refresh_constraints();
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
        self.resize_mode = false;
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
        let mut cancel_drag = false;
        let passive_menu = !self.shell.locked
            && self
                .shell
                .menus
                .last()
                .is_some_and(|menu| self.shell.passive_panel(menu.wl_surface()))
            && self.shell.exclusive().is_none()
            && !self.keyboard.is_grabbed();
        let serial = SERIAL_COUNTER.next_serial();
        let action =
            self.keyboard
                .clone()
                .input(self, key, state, serial, time, |data, mods, sym| {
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
                        && sym.modified_sym() == Keysym::Escape
                        && !mods.ctrl
                        && !mods.alt
                        && !mods.logo
                        && !mods.shift
                        && data.pointer.with_grab(|_, grab| {
                            grab.downcast_ref::<DnDGrab<ServerState>>().is_some()
                        }) == Some(true)
                    {
                        data.intercepted.push(key);
                        cancel_drag = true;
                        return FilterResult::Intercept(None);
                    }
                    // The focused app must not receive the Escape that closes a passive popup.
                    if passive_menu
                        && state == KeyState::Pressed
                        && !mods.ctrl
                        && !mods.alt
                        && !mods.logo
                        && !mods.shift
                        && sym.modified_sym() == Keysym::Escape
                        && let Some(menu) = data.shell.menus.pop()
                    {
                        crate::shell::dismiss_menu(&menu);
                        data.repaint = true;
                        data.intercepted.push(key);
                        return FilterResult::Intercept(None);
                    }
                    if state == KeyState::Pressed
                        && !data.shell.locked
                        && !data.greeter
                        && let Some(cmd) = data.shortcut(mods, sym)
                    {
                        data.intercepted.push(key);
                        return FilterResult::Intercept(Some(cmd));
                    }
                    FilterResult::Forward
                });
        if cancel_drag {
            // Smithay completes a client drag on ungrab. Leave the destination
            // first so the old offer is invalidated and the source gets cancelled.
            let pointer = self.pointer.clone();
            let location = pointer.current_location();
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location,
                    serial: SERIAL_COUNTER.next_serial(),
                    time,
                },
            );
            pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), time);
            self.menu_press = None;
            self.menu_key = None;
            // Clear held buttons while no surface has pointer focus. Their physical
            // releases must not be delivered to the client under the pointer.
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
            self.pointer_motion(location, time);
            return;
        }
        if state == KeyState::Pressed {
            self.menu_key = (action.is_none() && !self.shell.locked && !self.keyboard.is_grabbed())
                .then(|| (serial, std::time::Instant::now(), None));
        } else if action.is_none()
            && !self.shell.locked
            && !self.keyboard.is_grabbed()
            && let Some((_, _, release)) = self.menu_key.as_mut()
        {
            // GTK may have read the key-up (including Shift in Shift+F10) by the
            // time it shows a menu. It shares the press's expiry and one-shot use.
            *release = Some(serial);
        }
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
        if self.config.title_bar.enabled() || self.floating_headers > 0 {
            self.repaint |= self.title_hit(pointer.current_location()) != self.title_hit(location);
        }
        // A new banner under a stationary pointer cannot acquire either device.
        if !pointer.is_grabbed() && self.pressed_buttons.is_empty() {
            let previous = pointer.current_location();
            let next = self
                .shell
                .views
                .iter()
                .rev()
                .find(|v| {
                    v.click_through
                        && !self.shell.locked
                        && self.shell.exclusive().is_none()
                        && self.shell.menus.is_empty()
                        && v.rect.to_f64().contains(location)
                        && (Some(&v.surface) == self.shell.hover_notice.as_ref()
                            || (location != previous && !v.rect.to_f64().contains(previous)))
                })
                .map(|v| v.surface.clone());
            if next != self.shell.hover_notice {
                self.shell.hover_notice = next.clone();
                if next.is_some() {
                    self.keyboard
                        .clone()
                        .set_focus(self, next, SERIAL_COUNTER.next_serial());
                } else {
                    self.focus_window();
                }
            }
        }
        let focus = self.surface_under(location);
        #[cfg(feature = "standalone")]
        if self.direct_motion.is_some() {
            self.track_motion_focus(focus.as_ref());
            if location == pointer.current_location() && self.refresh_constraints() {
                return;
            }
        }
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
        #[cfg(feature = "standalone")]
        self.refresh_constraints();
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn pointer_button(&mut self, button: u32, state: ButtonState, time: u32) {
        if self.pointer_outside {
            return;
        }
        let pointer = self.pointer.clone();
        let serial = SERIAL_COUNTER.next_serial();
        let was_grabbed = pointer.is_grabbed();
        if button == 0x110
            && state == ButtonState::Released
            && let Some(start) = self.decorations.pressed.take()
        {
            self.title_release(start);
            return;
        }
        if state == ButtonState::Pressed {
            if was_grabbed
                && pointer
                    .with_grab(|_, grab| {
                        grab.downcast_ref::<crate::input_grab::TilingGrab>()
                            .is_some_and(|g| g.is_drag())
                    })
                    .unwrap_or(false)
            {
                return;
            }
            self.menu_press = None;
            self.menu_key = None;
            let focus = pointer
                .current_focus()
                .and_then(|surface| self.mapped_root(&surface))
                .map(|surface| self.menu_keyboard_target(&surface));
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
                && focus.is_none()
                && self.floating_title_at(pointer.current_location()).is_none()
                && let Some((border, body)) = self
                    .shell
                    .views
                    .iter()
                    .rev()
                    .find(|view| self.border_hit(view, pointer.current_location()))
                    .and_then(|view| view.border.map(|border| (border, view.rect)))
            {
                if self.shell.exclusive().is_none() {
                    self.select_window(border.id);
                    if button == 0x110 {
                        self.drag_frame(border.id, Some(body), serial, time);
                    }
                }
                return;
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
                && let Some((id, _, _)) = self.header_at(pointer.current_location())
            {
                if button == 0x110
                    && let Some(hit) = self.title_hit(pointer.current_location())
                {
                    self.decorations.pressed = Some(hit);
                    return;
                }
                self.select_window(id);
                if button == 0x110 && self.floating_title_at(pointer.current_location()).is_some() {
                    self.drag_frame(id, None, serial, time);
                }
                return;
            }
            if self.pressed_buttons.len() >= 32 || self.pressed_buttons.contains(&button) {
                return;
            }
            self.pressed_buttons.push(button);
            let mut focus = self.shell.exclusive().or(focus);
            if let Some((owner, accepts_keys)) =
                focus.as_ref().and_then(|s| self.x11.popup_input(s))
            {
                if let Some(id) = owner {
                    self.desktop.select(id);
                    self.repaint = true;
                }
                if !accepts_keys {
                    // Keep clipboard access with the application during menu actions.
                    focus = owner
                        .and_then(|id| self.x11.window(id)?.wl_surface())
                        .or_else(|| self.keyboard.current_focus());
                }
            }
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
            if self.pressed_buttons.is_empty()
                && let Some(press) = &mut self.menu_press
                && pointer.has_grab(press.serial)
            {
                press.released = Some(std::time::Instant::now());
            }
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
            if !self.shell.locked
                && let Some((surface, _)) = &start.focus
                && let Some(owner) = self.mapped_root(surface)
            {
                self.menu_press = Some(MenuPress {
                    serial,
                    owner,
                    released: None,
                });
            }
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

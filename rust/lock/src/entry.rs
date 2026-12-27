use crate::{
    auth::Secret,
    view::{Mode, Status},
};
use std::{
    env,
    time::{Duration, Instant},
};
use wayland_client::{
    WEnum,
    protocol::wl_keyboard::{Event, KeyState, KeymapFormat},
};
use xkbcommon::xkb::{self, compose, keysyms::*};
use zeroize::Zeroize;

const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct Entry {
    pub status: Status,
    keyboard: Option<xkb::State>,
    composition: Option<compose::State>,
    value: Option<Secret>,
    deadline: Option<Instant>,
}

impl Entry {
    pub fn clear(&mut self) {
        self.value = None;
        if let Some(state) = self.composition.as_mut() {
            state.reset();
        }
        if self.status.mode != Mode::Checking {
            self.status.mode = Mode::Ready;
        }
        self.deadline = None;
    }

    pub fn timeout(&mut self) -> Option<Duration> {
        let left = self.deadline?.checked_duration_since(Instant::now());
        if left.is_none() {
            self.clear();
        }
        left
    }

    pub fn failed(&mut self) {
        self.status.mode = Mode::Failure;
        self.deadline = Some(Instant::now() + TIMEOUT);
    }

    pub fn event(&mut self, event: Event, locked: bool) -> Option<Secret> {
        match event {
            Event::Keymap { format, fd, size } => {
                self.clear();
                self.keyboard = None;
                self.composition = None;
                if format != WEnum::Value(KeymapFormat::XkbV1) || !(1..=16_777_216).contains(&size)
                {
                    return None;
                }
                let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
                // The compositor passes a read-only keymap fd. xkbcommon maps a private copy.
                let map = unsafe {
                    xkb::Keymap::new_from_fd(
                        &context,
                        fd,
                        size as usize,
                        xkb::KEYMAP_FORMAT_TEXT_V1,
                        xkb::KEYMAP_COMPILE_NO_FLAGS,
                    )
                }
                .ok()??;
                self.keyboard = Some(xkb::State::new(&map));
                let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
                    .iter()
                    .find_map(|name| env::var_os(name).filter(|value| !value.is_empty()))
                    .unwrap_or_else(|| "C.UTF-8".into());
                self.composition =
                    compose::Table::new_from_locale(&context, &locale, compose::COMPILE_NO_FLAGS)
                        .ok()
                        .map(|table| compose::State::new(&table, compose::STATE_NO_FLAGS));
            }
            Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                let state = self.keyboard.as_mut()?;
                state.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                self.status.caps =
                    state.mod_name_is_active(&xkb::MOD_NAME_CAPS, xkb::STATE_MODS_LOCKED);
            }
            Event::Leave { .. } => self.clear(),
            Event::Key {
                key,
                state: WEnum::Value(KeyState::Pressed),
                ..
            } if locked => {
                let state = self.keyboard.as_ref()?;
                let symbol = state.key_get_one_sym(xkb::Keycode::new(key.checked_add(8)?));
                let ctrl = state.mod_name_is_active(&xkb::MOD_NAME_CTRL, xkb::STATE_MODS_EFFECTIVE);
                return self.press(symbol, ctrl);
            }
            _ => (),
        }
        None
    }

    #[allow(non_upper_case_globals)] // XKB keysym names distinguish lowercase and uppercase keys.
    fn press(&mut self, symbol: xkb::Keysym, control: bool) -> Option<Secret> {
        if self.status.mode == Mode::Checking {
            return None;
        }
        self.timeout();
        let key = symbol.raw();
        if key == KEY_Escape || control && matches!(key, KEY_u | KEY_U) {
            self.clear();
            return None;
        }
        if control || matches!(self.status.mode, Mode::Overflow | Mode::Unavailable) {
            return None;
        }
        self.deadline = Some(Instant::now() + TIMEOUT);
        match key {
            KEY_Return | KEY_KP_Enter => {
                if let Some(state) = self.composition.as_mut() {
                    state.reset();
                }
                let value = self.value.take().filter(|secret| !secret.is_empty())?;
                self.status.mode = Mode::Checking;
                self.deadline = None;
                return Some(value);
            }
            KEY_BackSpace | KEY_Delete => {
                if let Some(state) = self.composition.as_mut() {
                    state.reset();
                }
                let value = self.value.as_mut()?;
                value.pop();
                if value.is_empty() {
                    self.clear();
                }
            }
            _ => {
                let mut ch = if let Some(state) = self.composition.as_mut() {
                    let _ = state.feed(symbol);
                    match state.status() {
                        compose::Status::Composing => return None,
                        compose::Status::Cancelled => {
                            state.reset();
                            return None;
                        }
                        compose::Status::Composed => {
                            let sym = state.keysym();
                            state.reset();
                            char::from_u32(xkb::keysym_to_utf32(sym?))?
                        }
                        compose::Status::Nothing => char::from_u32(xkb::keysym_to_utf32(symbol))?,
                    }
                } else {
                    char::from_u32(xkb::keysym_to_utf32(symbol))?
                };
                if ch.is_control() {
                    return None;
                }
                if self.value.is_none() {
                    self.value = Secret::new().ok();
                }
                self.status.mode = match self.value.as_mut() {
                    None => Mode::Unavailable,
                    Some(secret) => {
                        if secret.push(ch) {
                            Mode::Input
                        } else {
                            self.value = None;
                            Mode::Overflow
                        }
                    }
                };
                ch.zeroize();
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xkb::Keysym;

    #[test]
    fn wayland_keymap_requires_a_confirmed_lock() {
        use rustix::fs::{MemfdFlags, memfd_create};
        use std::{fs::File, io::Write};
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let map = xkb::Keymap::new_from_names(
            &context,
            "evdev",
            "pc105",
            "us",
            "",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .unwrap();
        let contents = map.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
        let mut file = File::from(memfd_create("test-keymap", MemfdFlags::CLOEXEC).unwrap());
        file.write_all(contents.as_bytes()).unwrap();
        file.write_all(&[0]).unwrap();
        let mut entry = Entry::default();
        entry.event(
            Event::Keymap {
                format: WEnum::Value(KeymapFormat::XkbV1),
                fd: file.into(),
                size: contents.len() as u32 + 1,
            },
            false,
        );
        let press = |key| Event::Key {
            serial: 2,
            time: 10,
            key,
            state: WEnum::Value(KeyState::Pressed),
        };
        entry.event(press(30), false);
        assert!(entry.event(press(28), true).is_none());
        entry.event(press(30), true);
        entry.event(press(14), true);
        assert!(entry.event(press(28), true).is_none());
        entry.event(press(30), true);
        assert!(entry.event(press(28), true).is_some());
    }

    #[test]
    fn empty_repeated_and_expired_input_cannot_submit() {
        let mut entry = Entry::default();
        let enter = Keysym::new(KEY_Return);
        assert!(entry.press(enter, false).is_none());
        entry.press(Keysym::new(KEY_a), false);
        entry.press(Keysym::new(KEY_Escape), false);
        assert!(entry.press(enter, false).is_none());
        entry.press(Keysym::new(KEY_a), false);
        entry.deadline = Some(Instant::now() - TIMEOUT);
        assert!(entry.press(enter, false).is_none());
        entry.press(Keysym::new(KEY_a), false);
        assert!(entry.press(enter, false).is_some());
        entry.press(Keysym::new(KEY_b), false);
        assert!(entry.press(enter, false).is_none());
        assert!(entry.value.is_none());
    }
}

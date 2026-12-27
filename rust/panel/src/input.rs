//! Panel actions use fixed native IPC messages. Config files supply no executable code.
use crate::{
    App,
    config::Item::{self, *},
    display::Point,
    feed,
    model::Target,
    paint::Kind,
};
use std::time::Duration;

pub const LEFT: u32 = 0x110;
pub const RIGHT: u32 = 0x111;
pub const MIDDLE: u32 = 0x112;

fn next_workspace(active: u8, scroll: i32) -> u8 {
    (i32::from(active) - 1 + scroll).rem_euclid(10) as u8 + 1
}

fn widget_action(item: Item, button: u32) -> Option<&'static str> {
    Some(match (item, button) {
        (Settings, LEFT) => "preferences",
        (Settings, RIGHT) => "exec picklede-preferences --health",
        (Power, LEFT) => "exec picklede-tools power",
        (Start, LEFT) => "launcher",
        (Start, RIGHT) => "exec picklede-tools place",
        (Picker | Spaces, LEFT) => "exec picklede-tools workspace",
        (Picker | Spaces, RIGHT) => "exec picklede-tools windows",
        (Audio | Volume, LEFT) => "exec picklede-preferences --sound",
        (Bluetooth, LEFT) => "exec picklede-preferences --bluetooth",
        (Network | Traffic | Ping, LEFT) | (Network | Traffic, RIGHT) => {
            "exec picklede-preferences --network"
        }
        (Cpu | Ram | Load | Memory | Disk | Storage | Gpu | Temp, LEFT) => {
            "exec picklede-tools tasks"
        }
        (Battery | Backlight, LEFT) => "exec picklede-tools power",
        (Clock, RIGHT) => "exec picklede-preferences --panel",
        _ => return None,
    })
}

impl App {
    fn cancel_timer(&mut self) {
        if let Some(timer) = self.hover_timer.take() {
            timer.remove();
        }
    }
    pub(crate) fn clear_popup(&mut self) {
        self.cancel_timer();
        self.hover = None;
        self.screen.dismiss();
        self.tray.cancel_menu();
    }
    pub(crate) fn motion(&mut self, point: Option<Point>) {
        self.screen.pointer_at = point;
        if self.model.state.locked {
            return;
        }
        let target = point.and_then(|p| self.screen.chip(p).map(|c| (p.head, p.kind, c.target)));
        if self.screen.popup() == Some(Kind::Calendar) || self.screen.radio_open() {
            if self.hover != target {
                self.hover = target;
                self.redraw();
            }
            return;
        }
        if self.screen.popup() == Some(Kind::Menu) {
            self.cancel_timer();
            if !point.is_some_and(|p| p.kind == Kind::Menu) {
                // Cross the gap between a tray icon and its menu without collapsing it.
                let weak = self.weak.clone();
                self.hover_timer = Some(glib::timeout_add_local_once(
                    Duration::from_millis(420),
                    move || {
                        if let Some(rc) = weak.upgrade() {
                            let mut app = rc.borrow_mut();
                            app.hover_timer = None;
                            app.clear_popup();
                            let point = app.screen.pointer_at;
                            app.motion(point);
                            app.redraw();
                        }
                    },
                ));
            }
            if self.hover != target {
                self.hover = target;
                self.redraw();
            }
            return;
        }
        if self.hover == target {
            return;
        }
        self.cancel_timer();
        self.screen.dismiss();
        self.hover = target;
        self.redraw();
        if self.model.cfg.delay == 0 || target.is_none() {
            return;
        }
        let delay = Duration::from_millis(self.model.cfg.delay);
        let weak = self.weak.clone();
        self.hover_timer = Some(glib::timeout_add_local_once(delay, move || {
            let Some(rc) = weak.upgrade() else {
                return;
            };
            let mut app = rc.borrow_mut();
            app.hover_timer = None;
            app.tooltip();
        }));
    }

    fn tooltip_label(&self, chip: &crate::model::Chip) -> String {
        if chip.target == Target::Widget(Radio) && self.radio.active().is_none() {
            format!(
                "{} · Volume {}%",
                self.model.detail(chip),
                self.radio.volume()
            )
        } else {
            self.model.detail(chip).to_owned()
        }
    }
    fn tooltip(&mut self) {
        let Some(p) = self.screen.pointer_at else {
            return;
        };
        if self.model.state.locked || self.screen.popup().is_some() {
            return;
        }
        let Some(chip) = self.screen.chip(p) else {
            return;
        };
        if self.hover != Some((p.head, p.kind, chip.target)) || self.model.detail(chip).is_empty() {
            return;
        }
        let tip = self.tooltip_label(chip);
        self.screen.show(p, &self.model.cfg, Some(&tip), vec![]);
        self.flush();
    }

    pub(crate) fn refresh_hover(&mut self) {
        if self.model.state.locked
            || matches!(self.screen.popup(), Some(Kind::Menu | Kind::Calendar))
        {
            return;
        }
        let Some(point) = self.screen.pointer_at else {
            return;
        };
        let chip = self.screen.chip(point);
        if self.hover != chip.map(|c| (point.head, point.kind, c.target)) {
            self.motion(Some(point));
            return;
        }
        if let (Some(current), Some(chip)) = (self.screen.tip_text(), chip) {
            let text = self.tooltip_label(chip);
            if current == text {
                return;
            }
            if text.is_empty() {
                self.screen.dismiss();
            } else {
                self.screen
                    .show(point, &self.model.cfg, Some(&text), vec![]);
            }
            self.redraw();
        }
    }

    pub(crate) fn click(&mut self, button: u32, scroll: i32, serial: u32) {
        if self.model.state.locked {
            return;
        }
        let Some(p) = self.screen.pointer_at else {
            return;
        };
        let Some(target) = self.screen.chip(p).map(|chip| chip.target) else {
            return;
        };
        self.cancel_timer();
        if p.kind == Kind::Calendar {
            if button == LEFT && self.screen.update_calendar(&self.model.cfg, Some(target)) {
                self.redraw();
            }
            return;
        }
        if target == Target::Widget(Radio) && button == LEFT {
            if self.screen.radio_open() {
                self.clear_popup();
            } else {
                self.open_radio(p, serial);
            }
            self.redraw();
            return;
        }
        if target == Target::Widget(Clock) && button == LEFT {
            if self.screen.popup() == Some(Kind::Calendar) {
                self.clear_popup();
            } else {
                self.screen.open_calendar(p, &self.model.cfg, serial);
                self.open_holidays();
            }
            self.redraw();
            return;
        }
        if target == Target::RadioVolume {
            if scroll != 0 {
                self.change_radio_volume(-scroll);
            } else if button == LEFT
                && let Some(step) = self.screen.radio_volume_step(p)
            {
                self.change_radio_volume(step);
            }
            return;
        }
        if target == Target::Widget(Radio) && scroll != 0 {
            self.change_radio_volume(-scroll);
            if self.model.cfg.delay != 0 && self.screen.popup().is_none() {
                self.tooltip();
            }
            return;
        }
        if p.kind == Kind::Menu {
            let direction = match target {
                Target::Page(direction) if button == LEFT => direction,
                _ => scroll,
            };
            if direction != 0 && self.screen.scroll_menu(direction, button == LEFT) {
                self.redraw();
                return;
            }
        }
        if p.kind != Kind::Menu && self.screen.popup().is_some() {
            self.screen.dismiss();
        }
        if p.kind == Kind::Menu && scroll == 0 {
            self.screen.dismiss();
            self.hover = None;
        }
        match target {
            Target::Widget(Volume | Audio) if scroll != 0 || button == RIGHT => {
                if let Some(pulse) = &mut self.pulse {
                    pulse.adjust(-scroll * self.model.cfg.step);
                }
            }
            Target::Widget(Radio) | Target::StopRadio if button == RIGHT || button == LEFT => {
                self.stop_radio()
            }
            Target::Station(i) if matches!(button, LEFT | RIGHT) => {
                self.select_radio(i, button == RIGHT)
            }
            Target::Widget(Media) => self.bus.control(button, scroll),
            Target::Widget(Tibo) if button == LEFT => feed::open_latest(),
            Target::Widget(Spaces | Picker) | Target::Workspace(_) if scroll != 0 => {
                let next = next_workspace(self.model.state.active, scroll);
                feed::action(&format!("workspace {next}"));
            }
            Target::Workspace(id) if button == LEFT => feed::action(&format!("workspace {id}")),
            Target::Workspace(_) if button == RIGHT => feed::action("exec picklede-tools windows"),
            Target::Widget(item) => {
                if let Some(cmd) = widget_action(item, button) {
                    feed::action(cmd);
                }
            }
            Target::Tray(id) => self.tray.click(
                id,
                p,
                self.screen.coordinates(p),
                button,
                scroll,
                self.weak.clone(),
            ),
            Target::Option(choice) if button == LEFT => self.tray.activate(choice),
            Target::Shortcut(id) if button == LEFT => {
                if let Some(command) = [
                    "launcher",
                    "exec picklede-terminal",
                    "exec picklede-tools files",
                    "exec picklede-preferences --theme",
                    "preferences",
                ]
                .get(id)
                {
                    feed::action(command);
                }
            }
            Target::Share if button == LEFT => feed::action("share stop"),
            Target::Resize if button == LEFT => feed::action("resize-end"),
            Target::More if button == LEFT => {
                let mut items = self.screen.overflow(p);
                for chip in &mut items {
                    if chip.text.is_empty() {
                        chip.text = chip.tip.lines().next().unwrap_or("Item").to_string();
                    }
                }
                if !items.is_empty() {
                    self.screen.show(p, &self.model.cfg, None, items);
                }
            }
            _ => {}
        }
        self.redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workspace_wheel_wraps_in_both_directions() {
        assert_eq!(next_workspace(1, -1), 10);
        assert_eq!(next_workspace(10, 1), 1);
        assert_eq!(next_workspace(5, 1), 6);
    }
    #[test]
    fn settings_and_actions_are_fixed_native_commands() {
        assert_eq!(widget_action(Settings, LEFT), Some("preferences"));
        assert_eq!(widget_action(Settings, 0), None);
        assert_eq!(widget_action(Clock, LEFT), None);
        for (item, button, action) in [
            (Settings, RIGHT, "exec picklede-preferences --health"),
            (Audio, LEFT, "exec picklede-preferences --sound"),
            (Volume, LEFT, "exec picklede-preferences --sound"),
            (Bluetooth, LEFT, "exec picklede-preferences --bluetooth"),
            (Traffic, RIGHT, "exec picklede-preferences --network"),
            (Network, LEFT, "exec picklede-preferences --network"),
            (Clock, RIGHT, "exec picklede-preferences --panel"),
        ] {
            assert_eq!(widget_action(item, button), Some(action));
        }
        assert_eq!(
            widget_action(Power, LEFT),
            Some("exec picklede-tools power")
        );
    }
}

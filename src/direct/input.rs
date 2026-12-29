//! Seat-local libinput events. No input descriptors are inherited by applications.
use super::{Handle, Seat};
use crate::{
    ServerState,
    settings::{PointerSettings, Preferences},
};
use smithay::{
    backend::{
        input::{
            AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputEvent, KeyState,
            KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent, TouchEvent,
            TouchSlot,
        },
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        session::Session,
    },
    input::pointer::{AxisFrame, RelativeMotionEvent},
    reexports::input::{Device, DeviceCapability, DeviceConfigResult, Libinput, SendEventsMode},
    utils::{Logical, Point},
};
use std::io;

pub struct Input {
    pub context: Libinput,
    devices: Vec<Device>,
    mouse: Option<PointerSettings>,
    pad: Option<PointerSettings>,
    touch: Option<TouchSlot>,
}

impl Input {
    pub fn attach(seat: &Seat, handle: &Handle) -> Result<Self, Box<dyn std::error::Error>> {
        let mut context =
            Libinput::new_with_udev(LibinputSessionInterface::from(seat.session.clone()));
        context
            .udev_assign_seat(&seat.session.seat())
            .map_err(|_| io::Error::other("cannot assign the login seat to libinput"))?;
        handle.insert_source(
            LibinputInputBackend::new(context.clone()),
            |event, _, (_, state)| {
                state.direct_input(event);
            },
        )?;
        Ok(Self {
            context,
            devices: Vec::new(),
            mouse: None,
            pad: None,
            touch: None,
        })
    }

    pub fn apply(&mut self, prefs: Option<&Preferences>) {
        let Some(prefs) = prefs else { return };
        if self.mouse != prefs.mouse || self.pad != prefs.touchpad {
            self.mouse.clone_from(&prefs.mouse);
            self.pad.clone_from(&prefs.touchpad);
            for device in &mut self.devices {
                configure(device, &self.mouse, &self.pad);
            }
        }
    }

    pub fn suspend(&mut self) {
        self.touch = None;
        self.devices.clear();
        self.context.suspend();
    }
}

fn configure(device: &mut Device, mouse: &Option<PointerSettings>, pad: &Option<PointerSettings>) {
    let touchpad = device.config_tap_finger_count() > 0;
    let Some(cfg) = (if touchpad { pad } else { mouse }) else {
        return;
    };
    if !device.has_capability(DeviceCapability::Pointer) {
        return;
    }
    let report = |key: &str, result: DeviceConfigResult| {
        if let Err(error) = result {
            let kind = if touchpad { "touchpad" } else { "mouse" };
            eprintln!("PickleDE: libinput rejected {kind} {key} ({error:?})");
        }
    };
    if device.config_accel_is_available() {
        report("speed", device.config_accel_set_speed(cfg.speed));
    }
    if device.config_scroll_has_natural_scroll() {
        report(
            "natural scrolling",
            device.config_scroll_set_natural_scroll_enabled(cfg.natural_scroll),
        );
    }
    if device.config_left_handed_is_available() {
        report("handedness", device.config_left_handed_set(cfg.left_handed));
    }
    if touchpad {
        report(
            "tap to click",
            device.config_tap_set_enabled(cfg.tap_to_click),
        );
        report(
            "send events",
            device.config_send_events_set_mode(match cfg.send_events.as_str() {
                "disabled" => SendEventsMode::DISABLED,
                "disabled-on-external-mouse" => SendEventsMode::DISABLED_ON_EXTERNAL_MOUSE,
                _ => SendEventsMode::ENABLED,
            }),
        );
    }
}

fn clamp(mut location: Point<f64, Logical>, size: (i32, i32)) -> Point<f64, Logical> {
    location.x = location.x.clamp(0., f64::from(size.0) - 0.001);
    location.y = location.y.clamp(0., f64::from(size.1) - 0.001);
    location
}

fn vt(key: u32) -> Option<i32> {
    match key.checked_sub(8)? {
        k @ 59..=68 => Some(k as i32 - 58),
        k @ 87..=88 => Some(k as i32 - 76),
        _ => None,
    }
}

impl ServerState {
    pub(crate) fn pointer_devices(&self) -> serde_json::Value {
        let Some(backend) = self.direct.as_ref().filter(|d| !d.paused) else {
            return serde_json::Value::Null;
        };
        serde_json::Value::Array(backend.input.devices.iter()
            .filter(|d| d.has_capability(DeviceCapability::Pointer))
            .map(|d| {
                let pad = d.config_tap_finger_count() > 0;
                serde_json::json!({
                    "kind": if pad { "touchpad" } else { "mouse" },
                    "speed": d.config_accel_is_available().then(|| d.config_accel_speed()),
                    "natural_scroll": d.config_scroll_has_natural_scroll().then(|| d.config_scroll_natural_scroll_enabled()),
                    "left_handed": d.config_left_handed_is_available().then(|| d.config_left_handed()),
                    "tap_to_click": pad.then(|| d.config_tap_enabled())
                })
            }).collect())
    }

    fn direct_input(&mut self, event: InputEvent<LibinputInputBackend>) {
        let Some(backend) = self.direct.as_mut().filter(|d| !d.paused) else {
            return;
        };
        let input = &mut backend.input;
        let size = self.desktop.size();
        match event {
            InputEvent::DeviceAdded { mut device } => {
                configure(&mut device, &input.mouse, &input.pad);
                input.devices.push(device);
            }
            InputEvent::DeviceRemoved { device } => {
                input.devices.retain(|d| d != &device);
            }
            InputEvent::Keyboard { event } => {
                let key = event.key_code();
                let pressed = event.state() == KeyState::Pressed;
                if event.count() != u32::from(pressed) {
                    return;
                }
                let mods = self.keyboard.modifier_state();
                if pressed
                    && mods.ctrl
                    && mods.alt
                    && let Some(index) = vt(key.raw())
                {
                    if let Err(e) = backend.session.change_vt(index) {
                        eprintln!("PickleDE: cannot change virtual terminal: {e}");
                    }
                    return;
                }
                self.keyboard_key(key, event.state(), event.time_msec());
            }
            InputEvent::PointerMotion { event } => {
                let relative = RelativeMotionEvent {
                    delta: event.delta(),
                    delta_unaccel: event.delta_unaccel(),
                    utime: event.time(),
                };
                let location = self.pointer.current_location() + relative.delta;
                self.direct_move(clamp(location, size), event.time_msec(), Some(relative));
            }
            InputEvent::PointerMotionAbsolute { event } => {
                self.direct_move(
                    clamp(event.position_transformed(size.into()), size),
                    event.time_msec(),
                    None,
                );
            }
            InputEvent::PointerButton { event } => {
                if event.seat_button_count() == u32::from(event.state() == ButtonState::Pressed) {
                    self.activity();
                    self.pointer_button(event.button_code(), event.state(), event.time_msec());
                }
            }
            InputEvent::PointerAxis { event } => {
                self.activity();
                let mut frame = AxisFrame::new(event.time_msec()).source(event.source());
                for axis in [Axis::Horizontal, Axis::Vertical] {
                    let wheel = event.amount_v120(axis);
                    let value = event.amount(axis).or_else(|| wheel.map(|v| v / 120. * 15.));
                    frame = frame.relative_direction(axis, event.relative_direction(axis));
                    if let Some(amount) = value {
                        if amount != 0. {
                            frame = frame.value(axis, amount);
                        } else if event.source() == AxisSource::Finger {
                            frame = frame.stop(axis);
                        }
                    }
                    if let Some(amount) = wheel.filter(|v| *v != 0.) {
                        frame = frame.v120(axis, amount.round() as i32);
                    }
                }
                let pointer = self.pointer.clone();
                pointer.axis(self, frame);
                pointer.frame(self);
            }
            InputEvent::TouchDown { event } if input.touch.is_none() => {
                input.touch = Some(event.slot());
                self.direct_move(
                    clamp(event.position_transformed(size.into()), size),
                    event.time_msec(),
                    None,
                );
                self.pointer_button(0x110, ButtonState::Pressed, event.time_msec());
            }
            InputEvent::TouchMotion { event } if input.touch == Some(event.slot()) => {
                self.direct_move(
                    clamp(event.position_transformed(size.into()), size),
                    event.time_msec(),
                    None,
                );
            }
            InputEvent::TouchUp { event } if input.touch == Some(event.slot()) => {
                input.touch = None;
                self.pointer_button(0x110, ButtonState::Released, event.time_msec());
            }
            InputEvent::TouchCancel { event } if input.touch == Some(event.slot()) => {
                input.touch = None;
                self.pointer_button(0x110, ButtonState::Released, event.time_msec());
            }
            _ => (),
        }
    }
    pub(super) fn suspend_input(&mut self) {
        self.resize_mode = false;
        self.reset_lock_keyboard();
        let time = self.started.elapsed().as_millis() as u32;
        for code in self.pressed_buttons.clone() {
            self.pointer_button(code, ButtonState::Released, time);
        }
        self.pointer_leave();
    }
}

#[test]
fn boundaries_and_vt_keycodes_follow_libinput() {
    let point = clamp((4000., -0.2).into(), (1920, 1080));
    assert_eq!((point.x as i32, point.y as i32), (1919, 0));
    assert_eq!(vt(67), Some(1));
    assert_eq!(vt(96), Some(12));
    assert_eq!(vt(84), None);
}

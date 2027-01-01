//! Observe client events, including input dispatched before the next repaint.
use super::*;
use InputEvent::*;
use smithay::{
    backend::input::{Axis, AxisSource},
    input::pointer::AxisFrame,
};

fn scroll(s: &mut ServerState) {
    let p = s.pointer.clone();
    p.axis(
        s,
        AxisFrame::new(9)
            .source(AxisSource::Wheel)
            .value(Axis::Vertical, 15.)
            .v120(Axis::Vertical, 120),
    );
    p.frame(s);
}
fn sent(e: &InputEvent) -> bool {
    matches!(e, Key(..) | Motion(..) | Button(..) | Axis(..))
}
fn active(w: &Window) -> bool {
    w.client
        .toplevel_states()
        .contains(&(xdg_toplevel::State::Activated as u32))
}
fn typed(ev: &[InputEvent]) {
    for k in [
        wl_keyboard::KeyState::Pressed,
        wl_keyboard::KeyState::Released,
    ] {
        assert_eq!(ev.iter().filter(|e| **e == Key(30, k)).count(), 1, "{ev:?}");
    }
}
fn mouse(ev: &[InputEvent]) {
    assert!(ev.iter().any(|e| matches!(e, Motion(..))), "{ev:?}");
    assert!(ev.contains(&Axis(15.)), "{ev:?}");
    for b in [
        wl_pointer::ButtonState::Pressed,
        wl_pointer::ButtonState::Released,
    ] {
        assert_eq!(
            ev.iter().filter(|e| **e == Button(LEFT, b)).count(),
            1,
            "{ev:?}"
        );
    }
}
fn input(s: &mut ServerState) {
    key_pair(s, 30);
    s.pointer_motion((42., 12.).into(), 5);
    s.pointer_motion((43., 12.).into(), 6);
    scroll(s);
    click(s);
}
struct Pair {
    d: Display<ServerState>,
    s: ServerState,
    a: Window,
    b: Window,
}
impl Pair {
    fn new(keep: bool) -> Self {
        let d = Display::new().unwrap();
        let mut s = ServerState::new(&d.handle()).unwrap();
        if keep {
            s.config.rules.insert(
                0,
                toml::from_str("app_id='test.game'\nfocus_policy='keep-active'")
                    .expect("Keep Active rule"),
            );
        }
        Self::with_config(d, s)
    }
    fn with_config(mut d: Display<ServerState>, mut s: ServerState) -> Self {
        let a = Window::named(&mut d, &mut s, false, "test.game");
        s.command("workspace 2").unwrap();
        let b = Window::named(&mut d, &mut s, false, "test.editor");
        let mut p = Self { d, s, a, b };
        p.s.command("workspace 1").unwrap();
        p.s.select_window(1);
        p.s.pointer_motion((40., 10.).into(), 1);
        p.events();
        assert!(active(&p.a) && !active(&p.b));
        assert_eq!(p.s.pointer.current_focus(), p.s.keyboard.current_focus());
        p
    }
    fn events(&mut self) -> (Vec<InputEvent>, Vec<InputEvent>) {
        let a = self.a.events(&mut self.d, &mut self.s);
        let b = self.b.events(&mut self.d, &mut self.s);
        (a, b)
    }
    fn switch(&mut self) {
        self.s.command("workspace 2").unwrap();
    }
}
#[test]
fn fb01_single_keyboard_recipient() {
    let mut p = Pair::new(false);
    key_pair(&mut p.s, 30);
    let (a, b) = p.events();
    typed(&a);
    assert!(!b.iter().any(sent));
    p.switch();
    key_pair(&mut p.s, 30);
    let (a, b) = p.events();
    typed(&b);
    assert!(!a.iter().any(sent));
}
#[test]
fn fb02_hidden_client_gets_no_keys() {
    for keep in [false, true] {
        let mut p = Pair::new(keep);
        p.switch();
        let (a, _) = p.events();
        assert!(a.contains(&KeyboardLeave(p.a.surface.clone())));
        assert_eq!(active(&p.a), keep);
        key_pair(&mut p.s, 30);
        let (a, b) = p.events();
        typed(&b);
        assert!(!a.iter().any(sent));
    }
}
#[test]
fn fb03_hidden_client_gets_no_pointer_input() {
    for keep in [false, true] {
        let mut p = Pair::new(keep);
        p.switch();
        p.events();
        input(&mut p.s);
        let (a, b) = p.events();
        mouse(&b);
        assert!(!a.iter().any(sent));
        assert_eq!(active(&p.a), keep);
    }
}
#[test]
fn fb04_hidden_client_releases_grab() {
    let mut p = Pair::new(false);
    p.s.pointer_button(LEFT, ButtonState::Pressed, 1);
    assert!(p.s.pointer.is_grabbed());
    p.switch();
    p.events();
    assert!(!p.s.pointer.is_grabbed());
    p.s.pointer_button(LEFT, ButtonState::Released, 2);
    let (a, b) = p.events();
    assert!(!a.iter().chain(&b).any(sent));
}
#[test]
fn fb05_switch_isolates_before_next_frame() {
    let mut p = Pair::new(false);
    p.switch();
    scroll(&mut p.s);
    key_pair(&mut p.s, 30);
    let (a, b) = p.events();
    assert!(!a.iter().any(sent), "{a:?}");
    typed(&b);
    assert!(b.contains(&Axis(15.)));
}
#[test]
fn fb06_held_input_does_not_stick_after_switch() {
    let mut p = Pair::new(false);
    p.s.keyboard_key(Keycode::from(38u32), KeyState::Pressed, 1);
    p.s.pointer_button(LEFT, ButtonState::Pressed, 2);
    p.events();
    p.switch();
    p.events();
    p.s.keyboard_key(Keycode::from(38u32), KeyState::Released, 3);
    p.s.pointer_button(LEFT, ButtonState::Released, 4);
    let (a, b) = p.events();
    assert!(!a.iter().any(sent));
    assert!(!b.contains(&Button(LEFT, wl_pointer::ButtonState::Released)));
    assert!(p.s.pressed_buttons.is_empty() && !p.s.pointer.is_grabbed());
    input(&mut p.s);
    let (_, b) = p.events();
    typed(&b);
    mouse(&b);
}
#[test]
fn fb07_activation_never_grants_clipboard_focus() {
    for keep in [false, true] {
        let mut p = Pair::new(keep);
        p.a.client.transfers(false);
        p.b.client.transfers(false);
        for _ in 0..3 {
            p.events();
        }
        p.switch();
        p.events();
        key_pair(&mut p.s, 30);
        p.events();
        p.b.client.copy("text/plain", b"editor", None);
        for _ in 0..4 {
            p.events();
        }
        assert!(p.b.client.has_selection());
        assert!(!p.a.client.has_selection());
        assert_eq!(active(&p.a), keep);
    }
}
#[test]
fn fb08_lock_overrides_every_policy() {
    for keep in [false, true] {
        let mut p = Pair::new(keep);
        p.switch();
        p.events();
        assert_eq!(active(&p.a), keep);
        p.s.isolate();
        p.events();
        input(&mut p.s);
        let (a, b) = p.events();
        assert!(!active(&p.a) && !active(&p.b));
        assert!(!a.iter().chain(&b).any(sent));
        assert!(p.s.keyboard.current_focus().is_none() && p.s.pointer.current_focus().is_none());
    }
}
#[test]
fn fb09_disconnect_and_policy_removal_restore_default() {
    let mut p = Pair::new(true);
    p.switch();
    p.events();
    assert!(active(&p.a));
    p.a.client.disconnect();
    p.b.events(&mut p.d, &mut p.s);
    assert_eq!(p.s.windows.len(), 1);
    p.s.config.rules.clear();
    p.s.command("workspace 1").unwrap();
    p.a = Window::named(&mut p.d, &mut p.s, false, "test.game");
    p.s.select_window(p.s.windows.last().unwrap().0);
    p.events();
    assert!(active(&p.a));
    p.switch();
    p.events();
    assert!(!active(&p.a) && active(&p.b));
}
#[test]
fn fb09_invalid_policy_cannot_enable_keep_active() {
    assert!(
        toml::from_str::<crate::placement::Rule>("app_id='test.game'\nfocus_policy='unknown'")
            .is_err()
    );
    let mut p = Pair::new(false);
    p.switch();
    p.events();
    assert!(!active(&p.a) && active(&p.b));
}

#[test]
fn fb11_settings_reach_only_the_matching_app() {
    let d = Display::new().unwrap();
    let mut s = ServerState::new(&d.handle()).unwrap();
    s.config.apply_app_workspaces(std::collections::BTreeMap::from([
        ("test.game".into(),serde_json::json!({"workspace":1,"children":false,"lock":false,"focus_policy":"keep-active"})),
        ("test.editor".into(),serde_json::json!({"workspace":2,"children":false,"lock":false,"focus_policy":"default"})),
    ]));
    let mut p = Pair::with_config(d, s);
    p.switch();
    p.events();
    assert!(active(&p.a) && active(&p.b));
    key_pair(&mut p.s, 30);
    let (a, b) = p.events();
    typed(&b);
    assert!(!a.iter().any(sent));
    p.s.command("workspace 1").unwrap();
    p.events();
    assert!(active(&p.a) && !active(&p.b));
}

#[test]
fn fb11_default_and_unmatched_apps_deactivate() {
    for keep in [false, true] {
        let mut p = Pair::new(keep);
        p.switch();
        let (a, _) = p.events();
        assert_eq!(active(&p.a), keep);
        assert!(a.contains(&KeyboardLeave(p.a.surface.clone())));
        assert!(active(&p.b));
        p.s.command("workspace 3").unwrap();
        let (_, b) = p.events();
        assert!(!active(&p.b));
        assert!(b.contains(&KeyboardLeave(p.b.surface.clone())));
        assert!(p.s.keyboard.current_focus().is_none());
    }
}

use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::ZwlrLayerSurfaceV1;
pub(crate) fn notice(
    c: &mut XdgClient,
    d: &mut Display<ServerState>,
    s: &mut ServerState,
) -> (wl_surface::WlSurface, ZwlrLayerSurfaceV1) {
    let surface = c.create_surface();
    let role = c.named_panel(&surface, true, "picklede-notifications");
    roundtrip(c, d, s);
    s.shell.register_test_notice();
    let buffer = c.create_solid_buffer((1280, 30), 0xff334455);
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    roundtrip(c, d, s);
    assert!(
        s.shell
            .views
            .iter()
            .any(|v| s.shell.passive_panel(&v.surface))
    );
    (surface, role)
}
impl Pair {
    fn show(&mut self) -> (wl_surface::WlSurface, ZwlrLayerSurfaceV1) {
        notice(&mut self.b.client, &mut self.d, &mut self.s)
    }
}
#[test]
fn fb12_notice_preserves_per_app_activation() {
    let mut p = Pair::new(true);
    p.switch();
    p.events();
    assert!(active(&p.a) && active(&p.b));
    let (surface, _) = p.show();
    key_pair(&mut p.s, 30);
    let (a, b) = p.events();
    typed(&b);
    assert!(!a.iter().any(sent));
    assert!(active(&p.a) && active(&p.b));
    surface.attach(None, 0, 0);
    surface.commit();
    p.events();
    assert!(active(&p.a) && active(&p.b));
}
#[test]
fn nt01_notice_never_redirects_keys() {
    let mut p = Pair::new(false);
    p.show();
    click(&mut p.s);
    key_pair(&mut p.s, 30);
    let (a, b) = p.events();
    typed(&a);
    assert!(!b.iter().any(|e| matches!(e, Key(..) | KeyboardEnter(..))));
    assert!(active(&p.a));
}
#[test]
fn nt02_notice_under_stationary_pointer_keeps_target() {
    let mut p = Pair::new(false);
    let old = p.s.pointer.current_focus().unwrap();
    p.show();
    assert_eq!(p.s.pointer.current_focus(), Some(old));
    let (_, b) = p.events();
    assert!(!b.iter().any(|e| matches!(e, PointerEnter(..))));
}
#[test]
fn nt03_outside_motion_scroll_and_click_pass_through() {
    let mut p = Pair::new(false);
    p.show();
    p.events();
    p.s.pointer_motion((42., 90.).into(), 5);
    scroll(&mut p.s);
    click(&mut p.s);
    let (a, b) = p.events();
    mouse(&a);
    assert!(!b.iter().any(sent));
}
#[test]
fn nt04_notice_preserves_drag_until_release() {
    let mut p = Pair::new(false);
    p.s.pointer_button(LEFT, ButtonState::Pressed, 2);
    assert!(p.s.pointer.is_grabbed());
    p.show();
    assert!(p.s.pointer.is_grabbed());
    p.s.pointer_motion((55., 15.).into(), 3);
    p.s.pointer_button(LEFT, ButtonState::Released, 4);
    let (a, b) = p.events();
    assert!(a.contains(&Button(LEFT, wl_pointer::ButtonState::Pressed)));
    assert!(a.contains(&Button(LEFT, wl_pointer::ButtonState::Released)));
    assert!(a.iter().any(|e| matches!(e, Motion(..))));
    assert!(!b.iter().any(sent));
    assert!(!p.s.pointer.is_grabbed());
}
#[test]
fn nt05_animation_reposition_and_removal_do_not_redirect_input() {
    let mut p = Pair::new(false);
    let events = calloop::EventLoop::try_new().unwrap();
    p.s.frames = Some(crate::frames::FrameClock::new(
        events.handle(),
        events.get_signal(),
    ));
    p.s.config.effects.animation = crate::config::Animation::SlideUp;
    p.s.config.effects.duration_ms = 500;
    p.s.config.notification_motion = true;
    let (surface, role) = p.show();
    assert!(p.s.shell.animating_notice);
    for n in [0, 70, 0, -1] {
        if n < 0 {
            surface.attach(None, 0, 0);
        } else {
            role.set_margin(n, 0, 0, 0);
        }
        surface.commit();
        p.events();
        if n == 70 {
            p.s.config.notification_motion = false;
        }
        input(&mut p.s);
        let (a, b) = p.events();
        typed(&a);
        mouse(&a);
        assert!(!b.iter().any(sent));
    }
}
#[test]
fn nt06_no_transient_leave_or_deactivation() {
    let mut p = Pair::new(false);
    let (surface, _) = p.show();
    let (mut a, _) = p.events();
    assert!(active(&p.a));
    surface.attach(None, 0, 0);
    surface.commit();
    a.extend(p.events().0);
    assert!(active(&p.a));
    assert!(
        !a.iter().any(|e| matches!(
            e,
            KeyboardLeave(..) | PointerLeave(..) | KeyboardEnter(..) | PointerEnter(..)
        )),
        "{a:?}"
    );
}

#[test]
fn fb10_xwayland_and_wayland_isolate_input_in_both_directions() {
    use smithay::reexports::x11rb::{
        self,
        connection::Connection as _,
        protocol::{
            Event,
            xproto::{ConnectionExt, CreateWindowAux, EventMask, WindowClass},
        },
        rust_connection::RustConnection,
    };
    use std::time::{Duration, Instant};
    let mut events = calloop::EventLoop::try_new().unwrap();
    let d = Display::new().unwrap();
    let mut s = ServerState::new(&d.handle()).unwrap();
    s.x11.enabled = Some(true);
    s.x11.event_loop = Some(events.handle());
    s.start_xwayland().unwrap();
    let mut pair = (d, s);
    let mut pump = |pair: &mut (Display<ServerState>, ServerState)| {
        events
            .dispatch(Some(Duration::from_millis(4)), pair)
            .unwrap();
        pair.0.dispatch_clients(&mut pair.1).unwrap();
        pair.1.render_if_needed().unwrap();
        pair.0.flush_clients().unwrap();
    };
    let deadline = Instant::now() + Duration::from_secs(12);
    while pair.1.x11.display.is_none() {
        assert!(Instant::now() < deadline, "private XWayland unavailable");
        pump(&mut pair);
    }
    let name = pair.1.x11.display.as_deref().unwrap();
    assert!(name.strip_prefix(':').unwrap().parse::<u32>().unwrap() >= 1000);
    let (x, screen) = RustConnection::connect(Some(name)).unwrap();
    let id = x.generate_id().unwrap();
    let mask = EventMask::KEY_PRESS
        | EventMask::KEY_RELEASE
        | EventMask::BUTTON_PRESS
        | EventMask::BUTTON_RELEASE
        | EventMask::POINTER_MOTION
        | EventMask::FOCUS_CHANGE;
    x.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        id,
        x.setup().roots[screen].root,
        0,
        0,
        160,
        120,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new().event_mask(mask),
    )
    .unwrap();
    x.map_window(id).unwrap();
    x.flush().unwrap();
    while pair.1.x11.views.is_empty() {
        assert!(Instant::now() < deadline, "private X11 window did not map");
        pump(&mut pair);
    }
    let xid = pair.1.x11.windows[0].0;
    pair.1.select_window(xid);
    let drain = || {
        x.get_input_focus().unwrap().reply().unwrap();
        let mut result = vec![];
        while let Some(e) = x.poll_for_event().unwrap() {
            result.push(e);
        }
        result
    };
    let xinput = |e: &Event| {
        matches!(
            e,
            Event::KeyPress(_)
                | Event::KeyRelease(_)
                | Event::ButtonPress(_)
                | Event::ButtonRelease(_)
                | Event::MotionNotify(_)
        )
    };
    let xreceived = |v: &[Event]| {
        assert!(
            v.iter()
                .any(|e| matches!(e,Event::KeyPress(k) if k.detail==38)),
            "{v:?}"
        );
        assert!(
            v.iter()
                .any(|e| matches!(e,Event::ButtonPress(b) if b.detail==1)),
            "{v:?}"
        );
    };
    for _ in 0..8 {
        pump(&mut pair);
    }
    input(&mut pair.1);
    for _ in 0..8 {
        pump(&mut pair);
    }
    xreceived(&drain());
    assert_eq!(x.get_input_focus().unwrap().reply().unwrap().focus, id);
    pair.1.command("workspace 2").unwrap();
    let mut w = Window::named(&mut pair.0, &mut pair.1, false, "test.editor");
    let wid = pair.1.windows[0].0;
    pair.1.select_window(wid);
    for _ in 0..8 {
        pump(&mut pair);
    }
    let mut lost = drain();
    let until = Instant::now() + Duration::from_millis(500);
    while Instant::now() < until && !lost.iter().any(|e| matches!(e, Event::FocusOut(_))) {
        pump(&mut pair);
        lost.extend(drain());
    }
    w.events(&mut pair.0, &mut pair.1);
    input(&mut pair.1);
    for _ in 0..8 {
        pump(&mut pair);
    }
    let received = w.events(&mut pair.0, &mut pair.1);
    typed(&received);
    mouse(&received);
    assert!(!drain().iter().any(xinput));
    pair.1.command("workspace 1").unwrap();
    for _ in 0..8 {
        pump(&mut pair);
    }
    w.events(&mut pair.0, &mut pair.1);
    input(&mut pair.1);
    for _ in 0..8 {
        pump(&mut pair);
    }
    xreceived(&drain());
    assert!(!w.events(&mut pair.0, &mut pair.1).iter().any(sent));
    assert!(
        lost.iter().any(|e| matches!(e, Event::FocusOut(_))),
        "missing X11 FocusOut: {lost:?}"
    );
}


#[test]
fn nt07_user_entry_routes_both_devices_until_exit_or_dismissal() {
    for dismiss in [false, true] {
        let mut p = Pair::new(false);
        let original = p.s.keyboard.current_focus().unwrap();
        p.s.pointer_motion((40., 90.).into(), 2);
        let (surface, _role) = p.show();
        p.events();
        p.s.pointer_motion((40., 10.).into(), 3);
        input(&mut p.s);
        let (a, b) = p.events();
        typed(&b);
        mouse(&b);
        assert!(!a.iter().any(sent));
        assert_ne!(p.s.keyboard.current_focus(), Some(original.clone()));
        if dismiss {
            surface.attach(None, 0, 0);
            surface.commit();
        } else {
            p.s.pointer_motion((40., 90.).into(), 10);
        }
        p.events();
        assert_eq!(p.s.keyboard.current_focus(), Some(original.clone()));
        assert_eq!(p.s.pointer.current_focus(), Some(original));
        key_pair(&mut p.s, 30);
        scroll(&mut p.s);
        click(&mut p.s);
        let (a, b) = p.events();
        typed(&a);
        assert!(a.contains(&Axis(15.)));
        assert!(a.contains(&Button(LEFT, wl_pointer::ButtonState::Pressed)));
        assert!(!b.iter().any(sent));
    }
}

#[test]
fn nt08_passive_dismissal_respects_manual_workspace_switch() {
    let mut p = Pair::new(false);
    let (surface, _role) = p.show();
    p.switch();
    p.events();
    let selected = p.s.keyboard.current_focus().unwrap();
    surface.attach(None, 0, 0);
    surface.commit();
    p.events();
    assert_eq!(p.s.keyboard.current_focus(), Some(selected));
    key_pair(&mut p.s, 30);
    let (a, b) = p.events();
    typed(&b);
    assert!(!a.iter().any(sent));
}

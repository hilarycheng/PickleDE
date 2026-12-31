use std::{os::unix::net::UnixStream, sync::Arc};

use smithay::{
    backend::input::{ButtonState, KeyState},
    input::keyboard::Keycode,
    reexports::wayland_server::Display,
};
use wayland_client::{
    Connection,
    protocol::{wl_buffer, wl_keyboard, wl_pointer, wl_surface},
};
use wayland_protocols::xdg::shell::client::{xdg_popup, xdg_surface, xdg_toplevel};

use crate::{
    ClientState, ServerState,
    tests::roundtrip,
    xdg_client::{InputEvent, WINDOW_SIZE, XdgClient},
};

const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;

struct Window {
    client: XdgClient,
    surface: wl_surface::WlSurface,
    shell: xdg_surface::XdgSurface,
    role: xdg_toplevel::XdgToplevel,
    buffer: wl_buffer::WlBuffer,
}

impl Window {
    fn new(
        display: &mut Display<ServerState>,
        state: &mut ServerState,
        small_input_region: bool,
    ) -> Self {
        Self::named(display, state, small_input_region, "")
    }

    fn named(
        display: &mut Display<ServerState>,
        state: &mut ServerState,
        small_input_region: bool,
        app: &str,
    ) -> Self {
        let (server, client) = UnixStream::pair().unwrap();
        display
            .handle()
            .insert_client(server, Arc::new(ClientState::default()))
            .unwrap();
        let mut client = XdgClient::new(Connection::from_socket(client).unwrap());
        client.discover_globals();
        for _ in 0..3 {
            roundtrip(&mut client, display, state);
        }
        assert!(client.input_ready(), "missing seat capabilities or keymap");
        let surface = client.create_surface();
        let (shell, role) = client.create_toplevel(&surface);
        if !app.is_empty() {
            role.set_app_id(app.into());
        }
        surface.commit();
        roundtrip(&mut client, display, state);
        shell.ack_configure(client.configure_serials()[0]);
        let buffer = if app.is_empty() {
            client.create_buffer()
        } else {
            client.create_solid_buffer((160, 120), 0xff224466)
        };
        if small_input_region {
            client.set_input_region(&surface, 1, 1);
        }
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, WINDOW_SIZE.0, WINDOW_SIZE.1);
        client.request_frame(&surface);
        surface.commit();
        roundtrip(&mut client, display, state);
        Self {
            client,
            surface,
            shell,
            role,
            buffer,
        }
    }

    fn events(
        &mut self,
        display: &mut Display<ServerState>,
        state: &mut ServerState,
    ) -> Vec<InputEvent> {
        roundtrip(&mut self.client, display, state);
        self.client.take_input_events()
    }

    fn open_menu(
        &mut self,
        display: &mut Display<ServerState>,
        state: &mut ServerState,
        parent: Option<&xdg_surface::XdgSurface>,
    ) -> (xdg_surface::XdgSurface, xdg_popup::XdgPopup) {
        state.pointer_button(LEFT, ButtonState::Pressed, 2);
        self.events(display, state);
        let (menu, shell, popup) = self.client.menu(parent.unwrap_or(&self.shell), true);
        roundtrip(&mut self.client, display, state);
        shell.ack_configure(*self.client.configure_serials().last().unwrap());
        let buffer = self.client.create_solid_buffer((150, 90), 0xff336699);
        menu.attach(Some(&buffer), 0, 0);
        menu.commit();
        roundtrip(&mut self.client, display, state);
        state.pointer_button(LEFT, ButtonState::Released, 3);
        self.events(display, state);
        (shell, popup)
    }

    fn destroy(&mut self, display: &mut Display<ServerState>, state: &mut ServerState) {
        self.role.destroy();
        self.shell.destroy();
        self.surface.destroy();
        self.buffer.destroy();
        roundtrip(&mut self.client, display, state);
    }
}

fn key_pair(state: &mut ServerState, evdev_key: u32) {
    state.keyboard_key(Keycode::from(evdev_key + 8), KeyState::Pressed, 10);
    state.keyboard_key(Keycode::from(evdev_key + 8), KeyState::Released, 11);
}

#[test]
fn sway_move_and_resize_float_without_changing_the_tile() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let _tile = Window::new(&mut display, &mut state, false);
    let _floating = Window::new(&mut display, &mut state, false);
    state.command("focus window 2").unwrap();
    state.command("floating").unwrap();
    assert!(state.command("move left").is_err());
    state.config.sway_shortcuts = true;
    crate::shortcuts::add_sway_bindings(&mut state.config);
    let scene = |s: &ServerState| {
        s.desktop
            .current()
            .scene(crate::tree::Rect::from_size(crate::output_size().into()))
            .windows
    };
    let before = scene(&state);
    let logo = Keycode::from(125u32 + 8);
    let shift = Keycode::from(42u32 + 8);
    state.keyboard_key(logo, KeyState::Pressed, 9);
    state.keyboard_key(shift, KeyState::Pressed, 9);
    key_pair(&mut state, 35);
    key_pair(&mut state, 108);
    state.keyboard_key(shift, KeyState::Released, 12);
    key_pair(&mut state, 19);
    state.keyboard_key(logo, KeyState::Released, 12);
    key_pair(&mut state, 38);
    key_pair(&mut state, 37);
    key_pair(&mut state, 1);
    let after = scene(&state);
    assert_eq!(before[0], after[0]);
    let mut expected = before[1].1;
    expected.loc.x -= 10;
    expected.loc.y += 10;
    expected.size.w += 10;
    expected.size.h -= 10;
    assert_eq!(after[1], (2, expected));
    state.command("focus mode_toggle").unwrap();
    assert_eq!(state.desktop.current().focus, Some(1));
    state.command("focus mode_toggle").unwrap();
    assert_eq!(state.desktop.current().focus, Some(2));
}

#[test]
fn sway_resize_consumes_only_the_modal_keys_until_escape_or_return() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state, false);
    state.command("focus window 1").unwrap();
    crate::shortcuts::add_sway_bindings(&mut state.config);
    for exit in [1, 28] {
        let logo = Keycode::from(125u32 + 8);
        state.keyboard_key(logo, KeyState::Pressed, 9);
        key_pair(&mut state, 19);
        state.keyboard_key(logo, KeyState::Released, 12);
        assert!(state.resize_mode);
        key_pair(&mut state, 35);
        key_pair(&mut state, 106);
        key_pair(&mut state, exit);
        assert!(!state.resize_mode);
        let events = window.events(&mut display, &mut state);
        assert!(
            !events
                .iter()
                .any(|evt| matches!(evt, InputEvent::Key(19 | 35 | 106 | 1 | 28, _)))
        );
        key_pair(&mut state, 35);
        let events = window.events(&mut display, &mut state);
        assert_eq!(
            events
                .iter()
                .filter(|evt| matches!(evt, InputEvent::Key(35, _)))
                .count(),
            2
        );
    }
}

#[test]
fn remapped_shortcuts_consume_the_new_key_and_release_the_old_one() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state, false);
    state.command("focus window 1").unwrap();
    state.config.keymap =
        crate::shortcuts::prepare(&state.config, [("Super+f".into(), "f2".into())].into()).unwrap();
    let toggle = |state: &mut ServerState| {
        let logo = Keycode::from(125u32 + 8);
        state.keyboard_key(logo, KeyState::Pressed, 9);
        key_pair(state, 33);
        state.keyboard_key(logo, KeyState::Released, 12);
    };
    toggle(&mut state);
    assert_eq!(state.desktop.current().fullscreen, None);
    key_pair(&mut state, 60);
    assert_eq!(state.desktop.current().fullscreen, Some(1));
    let events = window.events(&mut display, &mut state);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, InputEvent::Key(33, _)))
            .count(),
        2
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, InputEvent::Key(60, _)))
    );
    state.config.keymap = Default::default();
    key_pair(&mut state, 60);
    assert_eq!(state.desktop.current().fullscreen, Some(1));
    toggle(&mut state);
    assert_eq!(state.desktop.current().fullscreen, None);
}

#[test]
fn alt_tab_switches_recent_windows_without_forwarding_tab_or_starting_a_menu() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let profile = tempfile::NamedTempFile::new().unwrap();
    let defaults = include_str!("../session/config.toml");
    let mut config = String::from("default_layout='tabbed'\nfocus_on_map=true\n[bindings]\n");
    for line in defaults.lines().filter(|line| line.starts_with("\"Alt+")) {
        config.push_str(line);
        config.push('\n');
    }
    std::fs::write(profile.path(), config).unwrap();
    state.config_path = Some(profile.path().to_owned());
    state.reload(true).unwrap();
    let mut clients: Vec<_> = (0..4)
        .map(|_| Window::new(&mut display, &mut state, false))
        .collect();
    state.command("scratchpad hide").unwrap();
    state.command("focus window 1").unwrap();
    let modifier = |state: &mut ServerState, code: u32, pressed| {
        state.keyboard_key(
            Keycode::from(code + 8),
            if pressed {
                KeyState::Pressed
            } else {
                KeyState::Released
            },
            10,
        );
    };
    let tab = |state: &mut ServerState, id| {
        key_pair(state, 15);
        state.render_if_needed().unwrap();
        assert_eq!(state.desktop.current().focus, Some(id));
        assert_eq!(
            state.keyboard.current_focus().as_ref(),
            Some(state.windows[id as usize - 1].1.wl_surface())
        );
    };
    modifier(&mut state, 56, true);
    tab(&mut state, 3);
    tab(&mut state, 2);
    tab(&mut state, 1);
    modifier(&mut state, 42, true);
    tab(&mut state, 2);
    modifier(&mut state, 42, false);
    modifier(&mut state, 56, false);
    // Only the final choice moves to the front of the history.
    modifier(&mut state, 56, true);
    tab(&mut state, 1);
    modifier(&mut state, 56, false);
    for client in &mut clients {
        assert!(
            !client
                .events(&mut display, &mut state)
                .iter()
                .any(|event| matches!(event, InputEvent::Key(15, _)))
        );
    }
    assert!(state.desktop.current().hidden(4));
    assert!(state.children.is_empty());
    state.command("fullscreen").unwrap();
    state.command("switch next").unwrap();
    assert_eq!(state.desktop.current().focus, Some(2));
    assert!(state.desktop.current().fullscreen.is_none());
    state.command("move workspace 2").unwrap();
    clients[2].destroy(&mut display, &mut state);
    state.command("switch next").unwrap();
    assert_eq!(state.desktop.current().focus, Some(1));
    state.command("workspace 2").unwrap();
    state.command("switch previous").unwrap();
    assert_eq!(state.desktop.current().focus, Some(2));
    state.isolate();
    assert!(state.command("switch next").is_err());
}

#[test]
fn settings_dropdown_can_use_its_press_once_after_release() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state, false);
    state.pointer_motion((1., 1.).into(), 1);
    state.pointer_button(LEFT, ButtonState::Pressed, 2);
    window.events(&mut display, &mut state);
    // Queue both requests with the serial GTK recorded on press.
    state.pointer_button(LEFT, ButtonState::Released, 3);
    let (_, _, _) = window.client.menu(&window.shell, true);
    let (_, _, duplicate) = window.client.menu(&window.shell, true);
    window.events(&mut display, &mut state);
    assert_eq!(state.shell.menus.len(), 1);
    assert_eq!(window.client.take_popup_done(), [duplicate]);
    assert!(state.menu_press.is_none());
}

#[test]
fn keyboard_menu_uses_the_focused_parent_once_even_with_the_pointer_outside() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state, false);
    state.pointer_motion((1., 1.).into(), 1);
    click(&mut state);
    state.pointer_motion((600., 400.).into(), 2);
    assert!(state.pointer.current_focus().is_none());
    key_pair(&mut state, 127); // KEY_COMPOSE, usually the menu key.
    window.events(&mut display, &mut state);
    let (_, _, _) = window.client.menu(&window.shell, true);
    let (_, _, replay) = window.client.menu(&window.shell, true);
    window.events(&mut display, &mut state);
    assert_eq!(state.shell.menus.len(), 1);
    assert_eq!(window.client.take_popup_done(), [replay]);
    assert!(state.menu_key.is_none());
}

#[test]
fn gtk_can_use_the_latest_release_once_without_renewing_the_key_press() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state, false);
    state.pointer_motion((1., 1.).into(), 1);
    click(&mut state);
    for expired in [true, false] {
        let shift = Keycode::from(42u32 + 8);
        state.keyboard_key(shift, KeyState::Pressed, 9);
        key_pair(&mut state, 68);
        if expired {
            state.menu_key.as_mut().unwrap().1 -= std::time::Duration::from_secs(2);
        }
        state.keyboard_key(shift, KeyState::Released, 12);
        window.events(&mut display, &mut state);
        window.client.use_key_release_for_menu();
        let (_, _, popup) = window.client.menu(&window.shell, true);
        window.events(&mut display, &mut state);
        if expired {
            assert!(state.shell.menus.is_empty());
            assert_eq!(window.client.take_popup_done(), [popup]);
        } else {
            assert_eq!(state.shell.menus.len(), 1);
            let (_, _, replay) = window.client.menu(&window.shell, true);
            window.events(&mut display, &mut state);
            assert_eq!(window.client.take_popup_done(), [replay]);
            assert!(state.menu_key.is_none());
        }
    }
}

#[test]
fn a_menu_key_cannot_be_replayed_after_a_focus_round_trip_or_timeout() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state, false);
    state.pointer_motion((1., 1.).into(), 1);
    click(&mut state);
    for switch in [false, true] {
        key_pair(&mut state, 139);
        window.events(&mut display, &mut state);
        if switch {
            state.command("workspace 2").unwrap();
            state.command("workspace 1").unwrap();
        } else {
            state.menu_key.as_mut().unwrap().1 -= std::time::Duration::from_secs(2);
        }
        let (_, _, popup) = window.client.menu(&window.shell, true);
        window.events(&mut display, &mut state);
        assert!(state.shell.menus.is_empty());
        assert_eq!(window.client.take_popup_done(), [popup]);
    }
}

#[test]
fn a_held_button_can_only_grab_one_menu_on_its_parent() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state, false);
    state.pointer_motion((1., 1.).into(), 1);
    state.pointer_button(RIGHT, ButtonState::Pressed, 2);
    window.events(&mut display, &mut state);
    let (_, _, _) = window.client.menu(&window.shell, true);
    let (_, _, replay) = window.client.menu(&window.shell, true);
    window.events(&mut display, &mut state);
    assert_eq!(state.shell.menus.len(), 1);
    assert_eq!(window.client.take_popup_done(), [replay]);
}

#[test]
fn a_released_menu_click_expires_and_cannot_follow_the_pointer_outside() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state, false);
    for leave in [false, true] {
        state.pointer_motion((1., 1.).into(), 1);
        state.pointer_button(LEFT, ButtonState::Pressed, 2);
        window.events(&mut display, &mut state);
        state.pointer_button(LEFT, ButtonState::Released, 3);
        if leave {
            state.pointer_leave();
        } else {
            let press = state.menu_press.as_mut().unwrap();
            *press.released.as_mut().unwrap() -= std::time::Duration::from_secs(2);
        }
        let (_, _, popup) = window.client.menu(&window.shell, true);
        window.events(&mut display, &mut state);
        assert!(state.shell.menus.is_empty());
        assert_eq!(window.client.take_popup_done(), [popup]);
    }
}

#[test]
fn workspace_change_dismisses_menus_before_the_next_click() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state, false);
    state.pointer_motion((1., 1.).into(), 1);
    let (first, parent) = window.open_menu(&mut display, &mut state, None);
    state.pointer_motion((50., 60.).into(), 4);
    let (_, child) = window.open_menu(&mut display, &mut state, Some(&first));
    assert_eq!(state.shell.menus.len(), 2);
    state.command("workspace 2").unwrap();
    window.events(&mut display, &mut state);
    assert!(state.shell.menus.is_empty());
    assert_eq!(window.client.take_popup_done(), [child, parent]);
    let mut other = Window::new(&mut display, &mut state, false);
    state.pointer_motion((1., 1.).into(), 5);
    click(&mut state);
    let events = other.events(&mut display, &mut state);
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Pressed)));
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Released)));
    // A delayed client may keep both popup buffers attached after popup_done.
    state.command("workspace 1").unwrap();
    window.events(&mut display, &mut state);
    assert_eq!(state.shell.views.len(), 1);
    state.pointer_motion((100., 110.).into(), 6);
    assert!(state.pointer.current_focus().is_none());
    assert!(window.client.take_popup_done().is_empty());
}

#[test]
fn ungrabbed_browser_popup_receives_full_click_without_blurring_its_owner() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state, false);
    state.pointer_motion((1., 1.).into(), 1);
    click(&mut state);
    window.events(&mut display, &mut state);
    let owner = state.keyboard.current_focus().unwrap();
    let (menu, shell, _popup) = window.client.menu(&window.shell, false);
    roundtrip(&mut window.client, &mut display, &mut state);
    shell.ack_configure(*window.client.configure_serials().last().unwrap());
    let buffer = window.client.create_solid_buffer((150, 90), 0xff336699);
    menu.attach(Some(&buffer), 0, 0);
    menu.commit();
    window.events(&mut display, &mut state);
    state.pointer_motion((50., 60.).into(), 4);
    click(&mut state);
    let events = window.events(&mut display, &mut state);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, InputEvent::PointerEnter(s, ..) if *s == menu))
    );
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Pressed)));
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Released)));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, InputEvent::KeyboardLeave(_)))
    );
    assert_eq!(state.keyboard.current_focus(), Some(owner));
    assert!(window.client.take_popup_done().is_empty());
}

#[test]
fn clicking_a_parent_menu_only_closes_its_descendants() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state, false);
    state.pointer_motion((1., 1.).into(), 1);
    let (first, parent) = window.open_menu(&mut display, &mut state, None);
    let owner = state.keyboard.current_focus().unwrap();
    state.pointer_motion((50., 60.).into(), 4);
    let (_, child) = window.open_menu(&mut display, &mut state, Some(&first));
    assert_eq!(state.shell.menus.len(), 2);
    state.pointer_motion((100., 110.).into(), 5);
    click(&mut state);
    window.events(&mut display, &mut state);
    assert_eq!(
        state.keyboard.current_focus().as_ref(),
        Some(state.shell.menus[1].wl_surface())
    );
    state.pointer_motion((50., 60.).into(), 6);
    click(&mut state);
    let events = window.events(&mut display, &mut state);
    assert_eq!(window.client.take_popup_done(), [child]);
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Pressed)));
    assert_eq!(state.shell.menus.len(), 1);
    assert_eq!(state.shell.views.len(), 2);
    assert_eq!(
        state.keyboard.current_focus().as_ref(),
        Some(state.shell.menus[0].wl_surface())
    );
    state.pointer_motion((1., 1.).into(), 7);
    click(&mut state);
    window.events(&mut display, &mut state);
    assert_eq!(window.client.take_popup_done(), [parent]);
    assert_eq!(state.shell.views.len(), 1);
    assert_eq!(state.keyboard.current_focus(), Some(owner));
}

#[test]
fn lock_dismisses_a_grabbed_menu_even_if_the_client_keeps_its_buffer() {
    use smithay::wayland::session_lock::SessionLockHandler;

    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state, false);
    state.pointer_motion((1., 1.).into(), 1);
    let (_, popup) = window.open_menu(&mut display, &mut state, None);
    assert_eq!(state.shell.menus.len(), 1);
    state.isolate();
    window.events(&mut display, &mut state);
    assert!(state.shell.menus.is_empty());
    assert_eq!(window.client.take_popup_done(), [popup]);
    state.shell.lock_confirmed = true;
    state.unlock();
    window.events(&mut display, &mut state);
    assert_eq!(state.shell.views.len(), 1);
    assert!(window.client.take_popup_done().is_empty());
}

#[test]
fn desktop_protocols_slurp_selects_across_outputs_and_cancels() {
    use smithay::reexports::wayland_server::ListeningSocket;
    use std::{
        path::Path,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };

    let tool = Path::new("/usr/bin/slurp");
    if !tool.is_file() {
        eprintln!("skipping region selection: slurp unavailable");
        return;
    }
    let runtime = tempfile::tempdir().unwrap();
    let socket = ListeningSocket::bind_absolute(runtime.path().join("wayland-test")).unwrap();
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.outputs(2, false).unwrap();
    let mut window = Window::new(&mut display, &mut state, false);
    let color = window
        .client
        .create_solid_buffer(crate::OUTPUT_SIZE, 0xff226644);
    window.surface.attach(Some(&color), 0, 0);
    window.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
    window.surface.commit();
    roundtrip(&mut window.client, &mut display, &mut state);
    state.pointer_motion((0., 0.).into(), 1);
    state.pointer_button(LEFT, ButtonState::Pressed, 2);
    roundtrip(&mut window.client, &mut display, &mut state);
    let focus = state.keyboard.current_focus().unwrap();
    // Keep a grabbed application menu open while invoking the screenshot shortcut.
    let (menu, shell, _popup) = window.client.menu(&window.shell, true);
    roundtrip(&mut window.client, &mut display, &mut state);
    shell.ack_configure(*window.client.configure_serials().last().unwrap());
    let menu_buffer = window.client.create_solid_buffer((150, 90), 0xff556677);
    menu.attach(Some(&menu_buffer), 0, 0);
    menu.commit();
    roundtrip(&mut window.client, &mut display, &mut state);
    state.pointer_button(LEFT, ButtonState::Released, 3);
    assert_eq!(state.shell.menus.len(), 1);
    let capture = |state: &mut ServerState, bounds: &str| {
        let image = state.screenshot(&format!("screenshot {bounds}")).unwrap();
        let mut bytes = Vec::new();
        image.png(&mut bytes).unwrap();
        bytes
    };
    let before = capture(&mut state, "1200 100 200 80");
    assert_ne!(
        capture(&mut state, "1279 100 1 1"),
        capture(&mut state, "1280 100 1 1")
    );
    let region = ["-f", "%x %y %w %h"].as_slice();
    let output = ["-f", "%o", "-or"].as_slice();
    for (args, cancel, stationary) in [
        (region, false, false),
        (region, true, false),
        (output, false, false),
        (output, false, true),
        (output, true, false),
    ] {
        let mut child = Command::new(tool)
            .args(args)
            .env_clear()
            .env("HOME", runtime.path())
            .env("XDG_RUNTIME_DIR", runtime.path())
            .env("WAYLAND_DISPLAY", "wayland-test")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut sent = false;
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("slurp timed out, sent input: {sent}");
            }
            if let Some(stream) = socket.accept().unwrap() {
                display
                    .handle()
                    .insert_client(stream, Arc::new(ClientState::default()))
                    .unwrap();
            }
            display.dispatch_clients(&mut state).unwrap();
            state.render_if_needed().unwrap();
            if !sent && state.shell.views.iter().filter(|v| v.exclusive).count() == 2 {
                if stationary {
                    // A second request can arrive while the pointer is still on the same output.
                    assert_eq!(state.pointer.current_location(), (1600., 200.).into());
                    assert!(state.pressed_buttons.is_empty());
                } else {
                    state.pointer_motion((44., 60.).into(), 9);
                }
                let target = state.pointer.current_focus().unwrap();
                assert!(
                    state
                        .shell
                        .views
                        .iter()
                        .any(|v| v.surface == target && v.exclusive)
                );
                if cancel {
                    key_pair(&mut state, 1);
                } else if args == output {
                    if !stationary {
                        state.pointer_motion((1600., 200.).into(), 10);
                    }
                    click(&mut state);
                } else {
                    state.pointer_motion((1200., 100.).into(), 10);
                    state.pointer_button(LEFT, ButtonState::Pressed, 11);
                    // Slurp includes both endpoints in the selected rectangle.
                    state.pointer_motion((1399., 179.).into(), 12);
                    state.pointer_button(LEFT, ButtonState::Released, 13);
                }
                sent = true;
            }
            display.flush_clients().unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
        let result = child.wait_with_output().unwrap();
        assert!(sent);
        assert_eq!(result.status.success(), !cancel);
        roundtrip(&mut window.client, &mut display, &mut state);
        assert_eq!(state.keyboard.current_focus().as_ref(), Some(&focus));
        assert!(!state.pointer.is_grabbed());
        assert_eq!(state.shell.views.len(), 2);
        assert_eq!(state.shell.menus.len(), 1);
        if cancel {
            assert!(result.stdout.is_empty());
        } else if args == output {
            assert_eq!(
                std::str::from_utf8(&result.stdout).unwrap().trim(),
                "HEADLESS-2"
            );
        } else {
            let bounds = std::str::from_utf8(&result.stdout).unwrap().trim();
            assert_eq!(bounds, "1200 100 200 80");
            assert!(capture(&mut state, bounds) == before);
        }
    }
    state.pointer_motion((44., 60.).into(), 20);
    assert_eq!(
        state.pointer.current_focus().unwrap(),
        state.shell.menus[0].wl_surface().clone()
    );
    state.pointer_motion((300., 200.).into(), 21);
    click(&mut state);
    assert!(state.shell.menus.is_empty());
}

#[test]
fn disconnected_client_releases_its_window_and_grab() {
    use crate::tests::assert_framebuffer;
    use smithay::reexports::wayland_server::Resource;

    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut first = Window::new(&mut display, &mut state, false);
    let mut second = Window::new(&mut display, &mut state, false);
    let first_surface = state.xdg_shell.toplevel_surfaces()[0].wl_surface().clone();
    let second_surface = state.xdg_shell.toplevel_surfaces()[1].wl_surface().clone();
    state.pointer_motion((640.0, 0.0).into(), 0);
    state.pointer_button(LEFT, ButtonState::Pressed, 1);
    assert_eq!(state.keyboard.current_focus(), Some(second_surface.clone()));
    assert!(state.pointer.is_grabbed());
    first.events(&mut display, &mut state);
    second.events(&mut display, &mut state);

    second.client.disconnect();
    let events = first.events(&mut display, &mut state);
    assert!(!second_surface.is_alive());
    assert!(display.handle().get_client(second_surface.id()).is_err());
    assert_eq!(state.xdg_shell.toplevel_surfaces().len(), 1);
    assert_eq!(
        state.xdg_shell.toplevel_surfaces()[0].wl_surface(),
        &first_surface
    );
    assert!(first_surface.is_alive());
    assert!(state.keyboard.current_focus().is_none());
    assert!(!state.pointer.is_grabbed());
    assert!(state.pressed_buttons.is_empty());
    assert!(events.is_empty());
    assert!(state.pointer.current_focus().is_none());
    assert_framebuffer(&mut state, true);

    // Releasing a button held by the disconnected client must not reach the survivor.
    state.pointer_button(LEFT, ButtonState::Released, 2);
    assert!(first.events(&mut display, &mut state).is_empty());
    state.pointer_motion((0.0, 0.0).into(), 3);
    state.pointer_button(LEFT, ButtonState::Pressed, 3);
    state.pointer_button(LEFT, ButtonState::Released, 4);
    key_pair(&mut state, 30);
    let events = first.events(&mut display, &mut state);
    assert!(events.contains(&InputEvent::PointerEnter(first.surface.clone(), 0.0, 0.0)));
    assert!(events.contains(&InputEvent::KeyboardEnter(first.surface.clone())));
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Pressed)));
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Released)));
    assert!(events.contains(&InputEvent::Key(30, wl_keyboard::KeyState::Pressed)));
    assert!(events.contains(&InputEvent::Key(30, wl_keyboard::KeyState::Released)));
    first.client.request_frame(&first.surface);
    first.surface.commit();
    first.events(&mut display, &mut state);
    assert_eq!(first.client.frames(), 2);

    first.client.disconnect();
    display.dispatch_clients(&mut state).unwrap();
    state.render_if_needed().unwrap();
    display.flush_clients().unwrap();
    assert!(!first_surface.is_alive());
    assert!(display.handle().get_client(first_surface.id()).is_err());
    assert!(state.xdg_shell.toplevel_surfaces().is_empty());
    assert!(state.keyboard.current_focus().is_none());
    assert!(state.pointer.current_focus().is_none());
    assert!(!state.pointer.is_grabbed());
    assert!(state.pressed_buttons.is_empty());
    assert_framebuffer(&mut state, false);
}

fn click(state: &mut ServerState) {
    state.pointer_button(LEFT, ButtonState::Pressed, 1);
    state.pointer_button(LEFT, ButtonState::Released, 2);
}

#[test]
fn floating_focus_border_blocks_clicks_on_the_window_and_title_below() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.config.effects.border = 2;
    state.config.title_bar = crate::titlebar::Mode::Compact;
    state.desktop.current_mut().title_bar = state.config.title_bar;
    let mut back = Window::new(&mut display, &mut state, false);
    let pixels = back.client.create_solid_buffer((480, 260), 0xff223344);
    back.surface.attach(Some(&pixels), 0, 0);
    back.surface.commit();
    back.events(&mut display, &mut state);
    let _front = Window::new(&mut display, &mut state, false);
    state.command("focus window 2").unwrap();
    state.command("floating").unwrap();
    state.render_if_needed().unwrap();
    let owner = state.keyboard.current_focus().unwrap();
    // The left edge covers x = 320 and 321. The pixel immediately outside still goes through.
    state.pointer_motion((320.5, 182.5).into(), 1);
    assert!(state.pointer.current_focus().is_none());
    click(&mut state);
    assert_eq!(state.keyboard.current_focus(), Some(owner.clone()));
    assert!(
        !back
            .events(&mut display, &mut state)
            .iter()
            .any(|e| matches!(e, InputEvent::Button(..)))
    );
    state.pointer_motion((319.5, 182.5).into(), 2);
    click(&mut state);
    assert!(
        back.events(&mut display, &mut state)
            .contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Pressed))
    );
    state.command("focus window 2").unwrap();
    let close = (1265., 0.5).into();
    state.render_if_needed().unwrap();
    assert!(state.title_hit(close).is_some());
    state.command("move 640 -360").unwrap();
    state.render_if_needed().unwrap();
    assert!(state.title_hit(close).is_none());
    state.pointer_motion(close, 3);
    click(&mut state);
    back.events(&mut display, &mut state);
    assert!(!back.client.close_requested());
    assert_eq!(state.keyboard.current_focus(), Some(owner));
}

#[test]
fn passive_panels_receive_clicks_without_taking_keyboard_focus() {
    use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::KeyboardInteractivity;
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state, false);
    let surface = window.client.create_surface();
    let panel = window.client.panel(&surface, false);
    roundtrip(&mut window.client, &mut display, &mut state);
    let buffer = window.client.create_solid_buffer((1280, 30), 0xff112233);
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    roundtrip(&mut window.client, &mut display, &mut state);
    state.select_window(1);
    let owner = state.keyboard.current_focus().unwrap();
    state.pointer_motion((40., 10.).into(), 0);
    let bar = state.pointer.current_focus().unwrap();
    assert_ne!(bar, owner);
    window.events(&mut display, &mut state);
    click(&mut state);
    key_pair(&mut state, 30);
    let events = window.events(&mut display, &mut state);
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Pressed)));
    assert!(events.contains(&InputEvent::Key(30, wl_keyboard::KeyState::Pressed)));
    assert_eq!(state.keyboard.current_focus().as_ref(), Some(&owner));
    panel.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
    surface.commit();
    roundtrip(&mut window.client, &mut display, &mut state);
    click(&mut state);
    assert_eq!(state.keyboard.current_focus().as_ref(), Some(&bar));
    window.role.unset_fullscreen();
    roundtrip(&mut window.client, &mut display, &mut state);
    assert_eq!(state.keyboard.current_focus().as_ref(), Some(&bar));
    panel.set_keyboard_interactivity(KeyboardInteractivity::None);
    surface.commit();
    roundtrip(&mut window.client, &mut display, &mut state);
    assert_eq!(state.keyboard.current_focus().as_ref(), Some(&owner));
    panel.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
    surface.commit();
    roundtrip(&mut window.client, &mut display, &mut state);
    click(&mut state);
    assert_eq!(state.keyboard.current_focus(), Some(bar));
    surface.attach(None, 0, 0);
    surface.commit();
    roundtrip(&mut window.client, &mut display, &mut state);
    assert_eq!(state.keyboard.current_focus(), Some(owner));
}

#[test]
fn empty_space_deactivates_the_window_until_the_next_focus() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut first = Window::new(&mut display, &mut state, false);
    let mut second = Window::new(&mut display, &mut state, true);
    let active = xdg_toplevel::State::Activated as u32;
    state.pointer_motion((1., 1.).into(), 1);
    click(&mut state);
    first.events(&mut display, &mut state);
    assert!(first.client.toplevel_states().contains(&active));
    state.pointer_motion((642., 1.).into(), 2);
    click(&mut state);
    assert!(state.keyboard.current_focus().is_none());
    let events = first.events(&mut display, &mut state);
    assert!(events.contains(&InputEvent::KeyboardLeave(first.surface.clone())));
    assert!(!first.client.toplevel_states().contains(&active));
    let count = first.client.toplevel_configures();
    click(&mut state);
    first.events(&mut display, &mut state);
    assert_eq!(first.client.toplevel_configures(), count);
    state.pointer_motion((640.25, 0.25).into(), 3);
    click(&mut state);
    second.events(&mut display, &mut state);
    assert!(second.client.toplevel_states().contains(&active));
    first.destroy(&mut display, &mut state);
    second.destroy(&mut display, &mut state);
}

#[test]
fn input_routes_to_the_focused_client_and_clears_on_unmap() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut first = Window::new(&mut display, &mut state, false);
    let mut second = Window::new(&mut display, &mut state, true);
    first.events(&mut display, &mut state);
    second.events(&mut display, &mut state);

    // The second buffer extends beyond its input region, leaving this point unfocused.
    state.pointer_motion((642.0, 1.0).into(), 0);
    assert!(state.pointer.current_focus().is_none());
    click(&mut state);
    assert!(state.keyboard.current_focus().is_none());
    for events in [
        first.events(&mut display, &mut state),
        second.events(&mut display, &mut state),
    ] {
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, InputEvent::Button(..)))
        );
    }
    state.pointer_motion((640.25, 0.25).into(), 0);
    assert_eq!(
        second.events(&mut display, &mut state),
        [InputEvent::PointerEnter(second.surface.clone(), 0.25, 0.25)]
    );
    assert!(first.events(&mut display, &mut state).is_empty());

    state.pointer_motion((2.0, 1.0).into(), 0);
    click(&mut state);
    let events = first.events(&mut display, &mut state);
    assert!(events.contains(&InputEvent::PointerEnter(first.surface.clone(), 2.0, 1.0)));
    assert!(events.contains(&InputEvent::KeyboardEnter(first.surface.clone())));
    let activated = xdg_toplevel::State::Activated as u32;
    assert!(first.client.toplevel_states().contains(&activated));
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Pressed)));
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Released)));
    assert_eq!(
        second.events(&mut display, &mut state),
        [InputEvent::PointerLeave(second.surface.clone())]
    );

    key_pair(&mut state, 30);
    assert_eq!(
        first.events(&mut display, &mut state),
        [
            InputEvent::Key(30, wl_keyboard::KeyState::Pressed),
            InputEvent::Key(30, wl_keyboard::KeyState::Released),
        ]
    );
    assert!(second.events(&mut display, &mut state).is_empty());

    state.pointer_motion((640.25, 0.25).into(), 12);
    click(&mut state);
    assert_eq!(
        first.events(&mut display, &mut state),
        [
            InputEvent::PointerLeave(first.surface.clone()),
            InputEvent::KeyboardLeave(first.surface.clone()),
        ]
    );
    let events = second.events(&mut display, &mut state);
    assert!(events.contains(&InputEvent::PointerEnter(
        second.surface.clone(),
        0.25,
        0.25
    )));
    assert!(!first.client.toplevel_states().contains(&activated));
    assert!(second.client.toplevel_states().contains(&activated));
    assert!(events.contains(&InputEvent::KeyboardEnter(second.surface.clone())));
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Pressed)));
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Released)));
    key_pair(&mut state, 48);
    assert!(first.events(&mut display, &mut state).is_empty());
    assert_eq!(
        second.events(&mut display, &mut state),
        [
            InputEvent::Key(48, wl_keyboard::KeyState::Pressed),
            InputEvent::Key(48, wl_keyboard::KeyState::Released),
        ]
    );

    second.surface.attach(None, 0, 0);
    second.surface.commit();
    let events = second.events(&mut display, &mut state);
    assert!(events.contains(&InputEvent::KeyboardLeave(second.surface.clone())));
    assert!(events.contains(&InputEvent::PointerLeave(second.surface.clone())));
    first.events(&mut display, &mut state);
    key_pair(&mut state, 30);
    assert!(first.events(&mut display, &mut state).is_empty());
    assert!(second.events(&mut display, &mut state).is_empty());

    state.pointer_motion((2.0, 1.0).into(), 13);
    click(&mut state);
    first.destroy(&mut display, &mut state);
    second.destroy(&mut display, &mut state);
    assert!(state.keyboard.current_focus().is_none());
    assert!(state.pointer.current_focus().is_none());
    assert!(state.xdg_shell.toplevel_surfaces().is_empty());
}

#[test]
fn cursor_commits_do_not_repaint_the_desktop() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state, false);
    state.pointer_motion((1., 1.).into(), 1);
    window.events(&mut display, &mut state);
    let cursor = window.client.create_surface();
    window.client.set_cursor(Some(&cursor));
    let image = window.client.create_solid_buffer((18, 18), 0xff123456);
    for buffer in [Some(&image), None, Some(&image)] {
        cursor.attach(buffer, 0, 0);
        cursor.damage(0, 0, 18, 18);
        cursor.commit();
        window.client.roundtrip(|| {
            display.dispatch_clients(&mut state).unwrap();
            assert!(!state.render_if_needed().unwrap());
            display.flush_clients().unwrap();
        });
    }
    cursor.destroy();
    window.destroy(&mut display, &mut state);
}

#[test]
fn pointer_reentry_delivers_the_first_click_after_a_lost_release() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut first = Window::new(&mut display, &mut state, false);
    let mut second = Window::new(&mut display, &mut state, true);
    state.pointer_motion((2., 1.).into(), 0);
    state.pointer_button(LEFT, ButtonState::Pressed, 1);
    first.events(&mut display, &mut state);
    second.events(&mut display, &mut state);

    // The parent loses pointer focus without a release or a keyboard leave.
    state.pointer_leave();
    state.refresh_input_focus(true);
    assert!(state.pointer.current_focus().is_none());
    let keyboard = state.keyboard.current_focus().unwrap();
    let mut previous = first.events(&mut display, &mut state);
    assert_eq!(
        previous.last(),
        Some(&InputEvent::PointerLeave(first.surface.clone()))
    );
    state.pointer_outside = false;
    state.pointer_motion((640.25, 0.25).into(), 2);
    state.pointer_button(LEFT, ButtonState::Pressed, 3);
    state.pointer_button(LEFT, ButtonState::Released, 4);
    let events = second.events(&mut display, &mut state);
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Pressed)));
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Released)));
    assert_ne!(keyboard, state.keyboard.current_focus().unwrap());
    previous.extend(first.events(&mut display, &mut state));
    assert!(
        !previous
            .iter()
            .any(|event| matches!(event, InputEvent::Button(..)))
    );
    assert!(!state.pointer.is_grabbed());
    assert!(state.pressed_buttons.is_empty());
    first.destroy(&mut display, &mut state);
    second.destroy(&mut display, &mut state);
}

#[test]
fn pointer_grab_keeps_release_on_its_original_client() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut first = Window::new(&mut display, &mut state, false);
    let mut second = Window::new(&mut display, &mut state, true);
    state.pointer_motion((2.0, 1.0).into(), 0);
    state.pointer_button(LEFT, ButtonState::Pressed, 1);
    let events = first.events(&mut display, &mut state);
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Pressed)));
    second.events(&mut display, &mut state);

    state.pointer_motion((640.25, 0.25).into(), 2);
    assert_eq!(
        first.events(&mut display, &mut state),
        [InputEvent::Motion(640.25, 0.25)]
    );
    assert!(second.events(&mut display, &mut state).is_empty());
    state.pointer_button(LEFT, ButtonState::Released, 3);
    let events = first.events(&mut display, &mut state);
    assert!(events.contains(&InputEvent::Button(LEFT, wl_pointer::ButtonState::Released)));
    assert_eq!(
        second.events(&mut display, &mut state),
        [InputEvent::PointerEnter(second.surface.clone(), 0.25, 0.25)]
    );
    key_pair(&mut state, 30);
    assert_eq!(
        first.events(&mut display, &mut state),
        [
            InputEvent::Key(30, wl_keyboard::KeyState::Pressed),
            InputEvent::Key(30, wl_keyboard::KeyState::Released),
        ]
    );
    assert!(second.events(&mut display, &mut state).is_empty());

    state.pointer_button(LEFT, ButtonState::Pressed, 4);
    second.surface.attach(None, 0, 0);
    second.surface.commit();
    second.events(&mut display, &mut state);
    first.events(&mut display, &mut state);
    assert!(!state.pointer.is_grabbed());
    state.pointer_motion((2.0, 1.0).into(), 5);
    state.pointer_button(RIGHT, ButtonState::Pressed, 5);
    assert!(
        first
            .events(&mut display, &mut state)
            .contains(&InputEvent::Button(RIGHT, wl_pointer::ButtonState::Pressed),)
    );
    second.events(&mut display, &mut state);
    state.pointer_button(LEFT, ButtonState::Released, 6);
    for events in [
        first.events(&mut display, &mut state),
        second.events(&mut display, &mut state),
    ] {
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, InputEvent::Button(..)))
        );
    }
    assert!(
        state.pointer.is_grabbed(),
        "stale release ended the new grab"
    );
    state.pointer_button(RIGHT, ButtonState::Released, 7);
    assert!(
        first
            .events(&mut display, &mut state)
            .contains(&InputEvent::Button(
                RIGHT,
                wl_pointer::ButtonState::Released
            ),)
    );
    assert!(second.events(&mut display, &mut state).is_empty());
    assert!(!state.pointer.is_grabbed());
    assert!(state.pressed_buttons.is_empty());
    first.destroy(&mut display, &mut state);
    second.destroy(&mut display, &mut state);
}

#[cfg(all(feature = "native-input", target_os = "linux"))]
#[test]
fn native_records_route_through_headless_wayland_clients() {
    use crate::native_input::{DeviceKind, Reader, encode_event};
    use std::{io::Write, os::fd::AsFd};

    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut first = Window::new(&mut display, &mut state, false);
    let mut second = Window::new(&mut display, &mut state, true);
    first.events(&mut display, &mut state);
    second.events(&mut display, &mut state);
    let mut keyboard = Reader::new(DeviceKind::Keyboard);
    let mut pointer = Reader::new(DeviceKind::Pointer);
    let (mut sender, receiver) = UnixStream::pair().unwrap();
    receiver.set_nonblocking(true).unwrap();
    let mut send = |reader: &mut Reader, events: &[(u16, u16, i32)], state: &mut ServerState| {
        let bytes: Vec<_> = events
            .iter()
            .flat_map(|&(kind, code, value)| encode_event(kind, code, value))
            .collect();
        sender.write_all(&bytes).unwrap();
        reader.read_ready(receiver.as_fd(), state).unwrap();
    };

    // REL_X/Y must move focus before the button press, even before SYN_REPORT.
    send(
        &mut pointer,
        &[(2, 0, 2), (2, 1, 1), (1, LEFT as u16, 1), (0, 0, 0)],
        &mut state,
    );
    send(
        &mut keyboard,
        &[(1, 30, 1), (1, 30, 2), (1, 30, 0), (0, 0, 0)],
        &mut state,
    );
    send(
        &mut pointer,
        &[(2, 0, 638), (2, 1, -1), (1, LEFT as u16, 0), (0, 0, 0)],
        &mut state,
    );
    let routed: Vec<_> = first
        .events(&mut display, &mut state)
        .into_iter()
        .filter(|event| matches!(event, InputEvent::Key(..) | InputEvent::Button(..)))
        .collect();
    assert_eq!(
        routed,
        [
            InputEvent::Button(LEFT, wl_pointer::ButtonState::Pressed),
            InputEvent::Key(30, wl_keyboard::KeyState::Pressed),
            InputEvent::Key(30, wl_keyboard::KeyState::Released),
            InputEvent::Button(LEFT, wl_pointer::ButtonState::Released),
        ]
    );
    assert!(
        !second
            .events(&mut display, &mut state)
            .iter()
            .any(|event| matches!(event, InputEvent::Key(..) | InputEvent::Button(..)))
    );

    send(
        &mut pointer,
        &[(1, LEFT as u16, 1), (1, LEFT as u16, 0)],
        &mut state,
    );
    send(&mut keyboard, &[(1, 48, 1), (1, 48, 0)], &mut state);
    assert!(
        !first
            .events(&mut display, &mut state)
            .iter()
            .any(|event| matches!(event, InputEvent::Key(..) | InputEvent::Button(..)))
    );
    let routed: Vec<_> = second
        .events(&mut display, &mut state)
        .into_iter()
        .filter(|event| matches!(event, InputEvent::Key(..) | InputEvent::Button(..)))
        .collect();
    assert_eq!(
        routed,
        [
            InputEvent::Button(LEFT, wl_pointer::ButtonState::Pressed),
            InputEvent::Button(LEFT, wl_pointer::ButtonState::Released),
            InputEvent::Key(48, wl_keyboard::KeyState::Pressed),
            InputEvent::Key(48, wl_keyboard::KeyState::Released),
        ]
    );

    send(
        &mut pointer,
        &[(2, 0, i32::MAX), (2, 1, i32::MIN), (0, 0, 0)],
        &mut state,
    );
    assert_eq!(
        state.pointer.current_location(),
        ((crate::OUTPUT_SIZE.0 - 1) as f64, 0.0).into()
    );
    first.events(&mut display, &mut state);
    second.events(&mut display, &mut state);
    send(&mut pointer, &[(1, 30, 1), (1, 30, 0)], &mut state);
    send(
        &mut keyboard,
        &[
            (1, LEFT as u16, 1),
            (1, LEFT as u16, 0),
            (2, 0, -1),
            (0, 0, 0),
        ],
        &mut state,
    );
    assert!(first.events(&mut display, &mut state).is_empty());
    assert!(second.events(&mut display, &mut state).is_empty());
    assert_eq!(
        state.pointer.current_location(),
        ((crate::OUTPUT_SIZE.0 - 1) as f64, 0.0).into()
    );

    let dropped: Vec<_> = [(0, 3, 0), (1, 30, 1)]
        .into_iter()
        .flat_map(|(kind, code, value)| encode_event(kind, code, value))
        .collect();
    assert!(keyboard.process_records(&dropped, &mut state).is_err());
    assert!(first.events(&mut display, &mut state).is_empty());
    assert!(second.events(&mut display, &mut state).is_empty());
    let mut malformed = Reader::new(DeviceKind::Keyboard);
    assert!(
        malformed
            .process_records(&encode_event(1, 30, 1)[1..], &mut state)
            .is_err()
    );
    assert!(
        malformed
            .process_records(&encode_event(1, 30, 3), &mut state)
            .is_err()
    );
    // An idle nonblocking descriptor is harmless; disconnect ends native input.
    assert!(keyboard.read_ready(receiver.as_fd(), &mut state).is_ok());
    drop(sender);
    assert_eq!(
        keyboard
            .read_ready(receiver.as_fd(), &mut state)
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::UnexpectedEof
    );
    first.destroy(&mut display, &mut state);
    second.destroy(&mut display, &mut state);
}

#[test]
fn headless_workload_input_roundtrip() {
    use std::time::Instant;
    #[cfg(target_os = "linux")]
    let thread_ns = || {
        use smithay::reexports::rustix::time::{ClockId, clock_gettime};
        std::time::Duration::try_from(clock_gettime(ClockId::ThreadCPUTime))
            .unwrap()
            .as_nanos()
    };
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut client = Window::new(&mut display, &mut state, false);
    click(&mut state);
    client.events(&mut display, &mut state);
    let mut samples = Vec::with_capacity(256);
    #[cfg(target_os = "linux")]
    let mut costs = Vec::with_capacity(256);
    for i in 0..288 {
        let start = Instant::now();
        #[cfg(target_os = "linux")]
        let cpu_start = thread_ns();
        key_pair(&mut state, 30);
        let events = client.events(&mut display, &mut state);
        #[cfg(target_os = "linux")]
        let cpu = thread_ns() - cpu_start;
        let elapsed = start.elapsed().as_nanos();
        assert_eq!(
            events,
            [
                InputEvent::Key(30, wl_keyboard::KeyState::Pressed),
                InputEvent::Key(30, wl_keyboard::KeyState::Released),
            ]
        );
        if i >= 32 {
            samples.push(elapsed);
            #[cfg(target_os = "linux")]
            costs.push((elapsed, cpu));
        }
        assert!(state.pressed_buttons.is_empty());
        assert!(state.intercepted.is_empty());
        assert_eq!(state.placement.groups.len(), 1);
    }
    samples.sort_unstable();
    println!(
        "headless input: {} pairs, median {:.1} us, p95 {:.1} us, maximum {:.1} us",
        samples.len(),
        samples[127] as f64 / 1000.,
        samples[243] as f64 / 1000.,
        samples[255] as f64 / 1000.
    );
    #[cfg(target_os = "linux")]
    {
        // Keep the two clocks paired when examining the slowest round trips.
        costs.sort_unstable();
        let tail = &costs[243..];
        let off_cpu: u128 = tail
            .iter()
            .map(|(wall, cpu)| wall.saturating_sub(*cpu))
            .sum();
        let total: u128 = tail.iter().map(|(wall, _)| wall).sum();
        let count = tail.len();
        costs.sort_unstable_by_key(|&(_, cpu)| cpu);
        println!(
            "headless thread CPU: median {:.1} us, p95 {:.1} us, slowest {count} pairs {:.1}% off CPU",
            costs[127].1 as f64 / 1000.,
            costs[243].1 as f64 / 1000.,
            100. * off_cpu as f64 / total.max(1) as f64
        );
    }
    client.destroy(&mut display, &mut state);
    assert!(state.placement.groups.is_empty());
    assert!(state.windows.is_empty());
}

#[test]
fn floating_ssd_respects_client_mode_fullscreen_and_button_targets() {
    use smithay::wayland::shell::xdg::decoration::XdgDecorationHandler;
    use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode;
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut back = Window::new(&mut display, &mut state, false);
    let mut front = Window::new(&mut display, &mut state, false);
    state.command("focus window 2").unwrap();
    state.command("floating").unwrap();
    let top = state
        .windows
        .iter()
        .find(|(id, _)| *id == 2)
        .unwrap()
        .1
        .clone();
    state.request_mode(top.clone(), Mode::ClientSide);
    state.render_if_needed().unwrap();
    assert_eq!(state.floating_headers, 0);
    state.unset_mode(top.clone());
    state.render_if_needed().unwrap();
    assert_eq!(state.floating_headers, 1);
    for expected in [true, false] {
        let bar = state.headers.last().unwrap().1;
        state.pointer_motion(
            (
                f64::from(bar.loc.x + bar.size.w - 36),
                f64::from(bar.loc.y + 8),
            )
                .into(),
            1,
        );
        assert!(state.pointer.current_focus().is_none());
        click(&mut state);
        state.render_if_needed().unwrap();
        assert_eq!(state.desktop.current().is_maximized(2), expected);
    }
    state.command("fullscreen").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.floating_headers, 0);
    state.command("fullscreen").unwrap();
    state.render_if_needed().unwrap();
    let bar = state.headers.last().unwrap().1;
    state.pointer_motion(
        (
            f64::from(bar.loc.x + bar.size.w - 58),
            f64::from(bar.loc.y + 8),
        )
            .into(),
        2,
    );
    click(&mut state);
    state.render_if_needed().unwrap();
    assert_eq!(state.floating_headers, 0);
    state.command("scratchpad show").unwrap();
    state.render_if_needed().unwrap();
    state.pointer_motion(
        (
            f64::from(bar.loc.x + bar.size.w - 15),
            f64::from(bar.loc.y + 8),
        )
            .into(),
        3,
    );
    click(&mut state);
    front.events(&mut display, &mut state);
    back.events(&mut display, &mut state);
    assert!(front.client.close_requested());
    assert!(!back.client.close_requested());
}

#[path = "../tests/support/focus_boundaries.rs"]
pub(crate) mod boundaries;

#[path = "../tests/hard_rules/app_workspaces.rs"]
mod app_workspaces;

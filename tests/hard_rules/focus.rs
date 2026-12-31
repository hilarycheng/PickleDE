use super::{Display, InputEvent, ServerState, Window, roundtrip};
use crate::{desktop::Desktop, tree::Mode};
use smithay::{backend::input::KeyState, input::keyboard::Keycode};

fn seat() -> (Display<ServerState>, ServerState) {
    let display = Display::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.config.focus_on_map = true;
    (display, state)
}

fn map(display: &mut Display<ServerState>, state: &mut ServerState, app: &str) -> Window {
    let mut window = Window::new(display, state);
    window.role.set_app_id(app.into());
    window.role.set_title(
        match app {
            "org.picklede.Preferences" => "PickleDE Settings",
            "org.picklede.Launcher" => "PickleDE Launcher",
            _ => app,
        }
        .into(),
    );
    window.paint(display, state, 0xff123456, 0);
    window
}

fn close(window: &mut Window, display: &mut Display<ServerState>, state: &mut ServerState) {
    window.surface.attach(None, 0, 0);
    window.surface.commit();
    roundtrip(&mut window.client, display, state);
}

#[test]
fn fc01_restore_by_recency_across_layouts() {
    for mode in [
        Mode::Horizontal,
        Mode::Vertical,
        Mode::Tabbed,
        Mode::Stacked,
    ] {
        for previous in 1..=4 {
            let mut desktop = Desktop::default();
            desktop.current_mut().set_default_layout(mode);
            for id in 1..=4 {
                desktop.current_mut().insert(id);
            }
            desktop.select(previous);
            desktop.current_mut().insert(5);
            desktop.unmap(5);
            assert_eq!(desktop.current().focus, Some(previous), "{mode:?}");
        }
    }
}

#[test]
fn fc02_settings_close_restores_the_invoking_window() {
    let (mut display, mut state) = seat();
    let _editor = map(&mut display, &mut state, "editor");
    let _other = map(&mut display, &mut state, "other");
    state.command("focus window 1").unwrap();
    let mut settings = map(&mut display, &mut state, "org.picklede.Preferences");
    assert_eq!(state.desktop.current().focus, Some(3));
    close(&mut settings, &mut display, &mut state);
    assert_eq!(state.desktop.current().focus, Some(1));
}

#[test]
fn fc03_clipboard_returns_to_float_above_maximized_tile() {
    let (mut display, mut state) = seat();
    state.config.rules.push(crate::placement::Rule {
        app_id: "org.picklede.Launcher".into(),
        floating: true,
        ..Default::default()
    });
    let _tile = map(&mut display, &mut state, "tile");
    let _editor = map(&mut display, &mut state, "editor");
    state.command("floating").unwrap();
    state.desktop.current_mut().maximized = Some(1);
    let mut picker = map(&mut display, &mut state, "org.picklede.Launcher");
    assert!(state.desktop.current().floating(3));
    close(&mut picker, &mut display, &mut state);
    assert_eq!(state.desktop.current().focus, Some(2));
    assert_eq!(state.desktop.current().maximized, Some(1));
}

#[test]
fn fc04_launcher_cancel_skips_hidden_scratchpad() {
    let mut desktop = Desktop::default();
    for id in 1..=3 {
        desktop.current_mut().insert(id);
    }
    desktop.select(1);
    desktop.select(3);
    desktop
        .current_mut()
        .apply(
            crate::space::Command::Hide,
            crate::tree::Rect::from_size((800, 600).into()),
        )
        .unwrap();
    desktop.current_mut().insert(4);
    desktop.unmap(4);
    assert_eq!(desktop.current().focus, Some(1));
    assert!(desktop.current().hidden(3));
}

#[test]
fn fc05_dialog_prefers_its_parent_over_an_unrelated_recent_window() {
    let (_, mut state) = seat();
    state.place_app(1, "owner".into(), None, None, None, None);
    state.place_app(2, "other".into(), None, None, None, None);
    state.place_app(3, "dialog".into(), Some(1), Some(1), None, None);
    state.desktop.unmap(3);
    assert_eq!(state.desktop.current().focus, Some(1));
    assert!(state.desktop.current().transient_for.is_empty());
}

#[test]
fn fc06_nested_dialogs_unwind_in_reverse_order() {
    let (_, mut state) = seat();
    state.place_app(1, "owner".into(), None, None, None, None);
    for id in 2..=5 {
        let parent = Some(id - 1);
        state.place_app(id, "dialog".into(), parent, parent, None, None);
        state.desktop.select(1);
        state.desktop.select(id);
    }
    for id in (2..=5).rev() {
        state.desktop.unmap(id);
        assert_eq!(state.desktop.current().focus, Some(id - 1));
    }
}

#[test]
fn fc07_missing_owner_falls_back_to_last_live_window() {
    let mut d = Desktop::default();
    for id in 1..=3 {
        d.current_mut().insert(id);
    }
    d.select(1);
    d.select(2);
    d.current_mut().insert(4);
    d.unmap(2);
    d.unmap(4);
    assert_eq!(d.current().focus, Some(1));
    d.unmap(1);
    d.unmap(3);
    assert_eq!(d.current().focus, None);
}

#[test]
fn fc08_background_close_does_not_change_focus() {
    let mut d = Desktop::default();
    for id in 1..=4 {
        d.current_mut().insert(id);
    }
    d.select(2);
    d.unmap(1);
    d.unmap(4);
    assert_eq!(d.current().focus, Some(2));
}

#[test]
fn fc09_manual_workspace_switch_cancels_settings_return() {
    let (mut display, mut state) = seat();
    let mut settings = map(&mut display, &mut state, "org.picklede.Preferences");
    state.command("workspace 3").unwrap();
    let _origin = map(&mut display, &mut state, "origin");
    state.command("preferences").unwrap();
    state.command("workspace 4").unwrap();
    let _other = map(&mut display, &mut state, "other");
    state.command("workspace 1").unwrap();
    close(&mut settings, &mut display, &mut state);
    assert_eq!(state.desktop.active, 0);
    assert_eq!(state.desktop.current().focus, None);
}

#[test]
fn fc10_both_settings_entry_points_return_across_outputs() {
    for action in ["preferences", "focus window 1"] {
        let (mut display, mut state) = seat();
        state.outputs(2, false).unwrap();
        let mut settings = map(&mut display, &mut state, "org.picklede.Preferences");
        state.command("workspace 2").unwrap();
        let _origin = map(&mut display, &mut state, "origin");
        state.command(action).unwrap();
        assert_eq!(state.desktop.active, 0);
        close(&mut settings, &mut display, &mut state);
        assert_eq!(state.desktop.active, 1, "{action}");
        assert_eq!(state.desktop.current().focus, Some(2));
        assert_eq!(state.desktop.visible, [0, 1]);
        assert_eq!(
            state.keyboard.current_focus().as_ref(),
            Some(state.windows[0].1.wl_surface())
        );
    }
}

#[test]
fn fc11_launcher_close_preserves_the_new_app_in_either_mapping_order() {
    for close_first in [true, false] {
        let (mut display, mut state) = seat();
        let _origin = map(&mut display, &mut state, "origin");
        let mut launcher = map(&mut display, &mut state, "org.picklede.Launcher");
        if close_first {
            close(&mut launcher, &mut display, &mut state);
        }
        let _app = map(&mut display, &mut state, "chosen");
        if !close_first {
            close(&mut launcher, &mut display, &mut state);
        }
        assert_eq!(state.desktop.current().focus, Some(3));
    }
}

#[test]
fn fc12_next_key_reaches_only_the_original_wayland_client() {
    let (mut display, mut state) = seat();
    let mut editor = map(&mut display, &mut state, "editor");
    let mut other = map(&mut display, &mut state, "other");
    state.command("focus window 1").unwrap();
    let mut picker = map(&mut display, &mut state, "org.picklede.Launcher");
    close(&mut picker, &mut display, &mut state);
    for key in [KeyState::Pressed, KeyState::Released] {
        state.keyboard_key(Keycode::from(38u32), key, 42);
    }
    for (client, expected) in [
        (&mut other.client, 0),
        (&mut picker.client, 0),
        (&mut editor.client, 2),
    ] {
        roundtrip(client, &mut display, &mut state);
        assert_eq!(
            client
                .take_input_events()
                .iter()
                .filter(|e| matches!(e, InputEvent::Key(30, _)))
                .count(),
            expected
        );
    }
}

#[test]
fn fc09_selecting_another_window_disarms_an_old_return_even_after_refocus() {
    let (mut display, mut state) = seat();
    let mut settings = map(&mut display, &mut state, "org.picklede.Preferences");
    let _local = map(&mut display, &mut state, "local");
    state.command("workspace 2").unwrap();
    let _origin = map(&mut display, &mut state, "origin");
    state.command("preferences").unwrap();
    state.command("focus window 2").unwrap();
    state.command("focus window 1").unwrap();
    close(&mut settings, &mut display, &mut state);
    assert_eq!(
        (state.desktop.active, state.desktop.current().focus),
        (0, Some(2))
    );
}

#[test]
fn fc10_origin_closed_while_settings_is_open_uses_surviving_focus() {
    let (mut display, mut state) = seat();
    let mut settings = map(&mut display, &mut state, "org.picklede.Preferences");
    state.command("workspace 7").unwrap();
    let _fallback = map(&mut display, &mut state, "fallback");
    let mut origin = map(&mut display, &mut state, "origin");
    state.command("preferences").unwrap();
    close(&mut origin, &mut display, &mut state);
    assert_eq!(state.desktop.current().focus, Some(1));
    close(&mut settings, &mut display, &mut state);
    assert_eq!(
        (state.desktop.active, state.desktop.current().focus),
        (6, Some(2))
    );
}

#[test]
fn sp11_repeated_shortcuts_do_not_spawn_even_before_the_first_window_maps() {
    use std::process::{Command, Stdio};
    let (_display, mut state) = seat();
    let child = Command::new("/usr/bin/cat")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    state.launcher_pid = Some(child.id());
    state.children.push(child);
    for _ in 0..3 {
        state.command("launcher").unwrap();
        assert_eq!(state.children.len(), 1);
    }
    state.children[0].wait().unwrap();
    state.reap();
    assert_eq!(state.launcher_pid, None);
    assert!(state.children.is_empty());
}

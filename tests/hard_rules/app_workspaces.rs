//! Placement at the compositor boundary. The tenth workspace is labelled 0.
use super::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const GAME: &str = "steam_app_1942280";
const OTHER: &str = "steam_app_570";
const ZERO: usize = 9;

fn rules(locked: bool) -> BTreeMap<String, serde_json::Value> {
    BTreeMap::from([
        (
            "Steam".into(),
            json!({"workspace":2,"children":true,"lock":locked}),
        ),
        (GAME.into(), json!({"workspace":10,"children":true})),
        (OTHER.into(), json!(4)),
    ])
}

fn seat(locked: bool) -> (Display<ServerState>, ServerState) {
    let d = Display::new().unwrap();
    let mut s = ServerState::new(&d.handle()).unwrap();
    s.config.focus_on_map = true;
    s.config.apply_app_workspaces(rules(locked));
    s.command("workspace 2").unwrap();
    (d, s)
}

// Hidden clients may never receive a frame callback. Synchronize on protocol dispatch.
fn map(d: &mut Display<ServerState>, s: &mut ServerState, app: &str) -> Window {
    let (server, client) = UnixStream::pair().unwrap();
    d.handle()
        .insert_client(server, Arc::new(ClientState::default()))
        .unwrap();
    let mut c = XdgClient::new(Connection::from_socket(client).unwrap());
    c.discover_globals();
    for _ in 0..3 {
        roundtrip(&mut c, d, s);
    }
    let surface = c.create_surface();
    let (shell, role) = c.create_toplevel(&surface);
    if !app.is_empty() {
        role.set_app_id(app.into());
    }
    surface.commit();
    roundtrip(&mut c, d, s);
    shell.ack_configure(c.configure_serials()[0]);
    let buffer = c.create_solid_buffer((160, 120), 0xff982341);
    surface.attach(Some(&buffer), 0, 0);
    surface.damage_buffer(0, 0, 160, 120);
    surface.commit();
    roundtrip(&mut c, d, s);
    Window {
        client: c,
        surface,
        shell,
        role,
        buffer,
    }
}

fn steam(d: &mut Display<ServerState>, s: &mut ServerState) -> Window {
    let mut w = Window::named(d, s, false, "Steam");
    s.select_window(1);
    w.events(d, s);
    assert_eq!(s.desktop.locate(1), Some(1));
    assert_eq!(s.desktop.current().focus, Some(1));
    w
}

fn place(s: &mut ServerState, id: u64, app: &str, owner: Option<u64>) {
    s.place_app(id, app.into(), None, owner, None, None);
}

#[test]
fn aw05_detached_shortcut_uses_game_destination() {
    let (_d, mut s) = seat(false);
    s.command("workspace 6").unwrap();
    place(&mut s, 1, GAME, None);
    assert_eq!(s.desktop.locate(1), Some(ZERO));
    assert_eq!(s.desktop.active, 5);
}

#[test]
fn aw06_already_running_steam_without_launcher() {
    let (mut d, mut s) = seat(false);
    let _owner = steam(&mut d, &mut s);
    let _game = map(&mut d, &mut s, GAME);
    assert_eq!(s.desktop.locate(2), Some(ZERO));
    assert_eq!(s.desktop.locate(1), Some(1));
}

#[test]
fn aw07_independent_groups_survive_moving_steam() {
    let (_d, mut s) = seat(false);
    place(&mut s, 1, "Steam", None);
    place(&mut s, 2, GAME, None);
    assert_ne!(s.placement.members[&1], s.placement.members[&2]);
    s.command("move workspace 5").unwrap();
    assert_eq!(s.desktop.locate(1), Some(4));
    assert_eq!(s.desktop.locate(2), Some(ZERO));
}

#[test]
fn aw08_explicit_game_beats_follow_children() {
    let (_d, mut s) = seat(false);
    place(&mut s, 1, "Steam", None);
    place(&mut s, 2, "steamwebhelper", Some(1));
    assert_eq!(s.placement.members[&1], s.placement.members[&2]);
    place(&mut s, 3, GAME, Some(1));
    assert_eq!(s.desktop.locate(3), Some(ZERO));
    assert_ne!(s.placement.members[&1], s.placement.members[&3]);
}

#[test]
fn aw09_game_does_not_inherit_steam_lock() {
    let (_d, mut s) = seat(true);
    place(&mut s, 1, "Steam", None);
    place(&mut s, 2, GAME, Some(1));
    assert!(s.placement.group(1).unwrap().locked);
    assert_eq!(s.desktop.locate(2), Some(ZERO));
    assert!(!s.placement.group(2).unwrap().locked);
    assert!(s.command("move workspace 3").is_err());
}

#[test]
fn aw10_dialog_and_descendants_follow_game() {
    let (_d, mut s) = seat(false);
    place(&mut s, 1, "Steam", None);
    place(&mut s, 2, GAME, Some(1));
    s.place_app(3, "dialog".into(), Some(2), Some(2), None, None);
    place(&mut s, 4, "helper", Some(3));
    for id in 2..=4 {
        assert_eq!(s.desktop.locate(id), Some(ZERO));
        assert_eq!(s.placement.members[&id], s.placement.members[&2]);
    }
}

#[test]
fn aw11_two_games_are_independent_in_both_orders() {
    for order in [[GAME, OTHER], [OTHER, GAME]] {
        let (mut d, mut s) = seat(false);
        let _owner = steam(&mut d, &mut s);
        let _a = map(&mut d, &mut s, order[0]);
        let _b = map(&mut d, &mut s, order[1]);
        for (id, app) in [(2, order[0]), (3, order[1])] {
            assert_eq!(
                s.desktop.locate(id),
                Some(if app == GAME { ZERO } else { 3 })
            );
        }
        assert_ne!(s.placement.members[&2], s.placement.members[&3]);
    }
}

#[test]
fn aw12_relaunch_after_client_disconnect() {
    let (mut d, mut s) = seat(false);
    let mut owner = steam(&mut d, &mut s);
    let first = map(&mut d, &mut s, GAME);
    let initial = s.desktop.locate(2);
    first.client.disconnect();
    owner.events(&mut d, &mut s);
    assert_eq!(s.desktop.locate(2), None);
    s.command("workspace 6").unwrap();
    let _again = map(&mut d, &mut s, GAME);
    assert_eq!((initial, s.desktop.locate(3)), (Some(ZERO), Some(ZERO)));
}

#[test]
fn aw13_fullscreen_never_moves_the_game() {
    let (mut d, mut s) = seat(false);
    let _owner = steam(&mut d, &mut s);
    let mut game = map(&mut d, &mut s, GAME);
    game.role.set_fullscreen(None);
    game.events(&mut d, &mut s);
    assert_eq!(s.desktop.spaces[ZERO].fullscreen, Some(2));
    assert_eq!(s.desktop.spaces[1].fullscreen, None);
    game.role.unset_fullscreen();
    game.events(&mut d, &mut s);
    assert_eq!(s.desktop.spaces[ZERO].fullscreen, None);
    assert_eq!(s.desktop.locate(2), Some(ZERO));
}

#[test]
fn aw14_xwayland_class_and_wayland_app_id_agree() {
    use smithay::reexports::x11rb::{
        self,
        connection::Connection as _,
        protocol::xproto::{AtomEnum, ConnectionExt, CreateWindowAux, PropMode, WindowClass},
        rust_connection::RustConnection,
        wrapper::ConnectionExt as _,
    };
    let mut events = calloop::EventLoop::try_new().unwrap();
    let (mut d, mut s) = seat(false);
    let _owner = steam(&mut d, &mut s);
    s.x11.enabled = Some(true);
    s.x11.event_loop = Some(events.handle());
    s.start_xwayland().unwrap();
    let mut pair = (d, s);
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut pump = |pair: &mut (Display<ServerState>, ServerState)| {
        assert!(Instant::now() < deadline, "private XWayland timed out");
        events
            .dispatch(Some(Duration::from_millis(4)), pair)
            .unwrap();
        pair.0.dispatch_clients(&mut pair.1).unwrap();
        pair.1.render_if_needed().unwrap();
        pair.0.flush_clients().unwrap();
    };
    while pair.1.x11.display.is_none() {
        pump(&mut pair);
    }
    let name = pair.1.x11.display.as_deref().unwrap();
    assert!(name.strip_prefix(':').unwrap().parse::<u32>().unwrap() >= 1000);
    let (x, screen) = RustConnection::connect(Some(name)).unwrap();
    let id = x.generate_id().unwrap();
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
        &CreateWindowAux::new(),
    )
    .unwrap();
    x.change_property8(
        PropMode::REPLACE,
        id,
        AtomEnum::WM_CLASS,
        AtomEnum::STRING,
        b"game\0steam_app_1942280\0",
    )
    .unwrap();
    x.map_window(id).unwrap();
    x.flush().unwrap();
    while pair.1.x11.windows.is_empty() {
        pump(&mut pair);
    }
    let xid = pair.1.x11.windows[0].0;
    assert_eq!(pair.1.x11.windows[0].1.class(), GAME);
    let _wayland = map(&mut pair.0, &mut pair.1, GAME);
    let wid = pair.1.windows.last().unwrap().0;
    assert_ne!(xid, wid);
    assert_eq!(
        (pair.1.desktop.locate(xid), pair.1.desktop.locate(wid)),
        (Some(ZERO), Some(ZERO))
    );
}

#[test]
fn aw15_remove_override_restores_steam_inheritance() {
    let (mut d, mut s) = seat(false);
    let mut owner = steam(&mut d, &mut s);
    let game = map(&mut d, &mut s, GAME);
    let before = s.desktop.locate(2);
    game.client.disconnect();
    owner.events(&mut d, &mut s);
    let mut remaining = rules(false);
    remaining.remove(GAME);
    s.config.rules.clear();
    s.config.apply_app_workspaces(remaining);
    let _again = map(&mut d, &mut s, GAME);
    assert_eq!(s.desktop.locate(3), Some(1));
    assert_eq!(s.placement.members[&1], s.placement.members[&3]);
    assert_eq!(before, Some(ZERO));
}

#[test]
fn aw16_title_and_similar_ids_cannot_claim_a_game() {
    let (mut d, mut s) = seat(false);
    s.command("workspace 6").unwrap();
    for app in ["", "steam_app_19422801", "steam_app_194228", "unknown"] {
        let mut w = map(&mut d, &mut s, app);
        w.role.set_title("Brotato".into());
        w.surface.commit();
        w.events(&mut d, &mut s);
        assert_eq!(s.desktop.locate(s.windows.last().unwrap().0), Some(5));
    }
}

#[test]
fn aw17_first_frame_and_keyboard_never_leak() {
    let (mut d, mut s) = seat(false);
    let mut owner = steam(&mut d, &mut s);
    let focus = s.keyboard.current_focus().unwrap();
    let mut game = map(&mut d, &mut s, GAME);
    assert_eq!(s.desktop.active, 1);
    assert_eq!(s.keyboard.current_focus(), Some(focus));
    assert_eq!(s.tiles.len(), 1);
    assert_eq!(s.tiles[0].toplevel, s.windows[0].1);
    key_pair(&mut s, 30);
    let a = owner.events(&mut d, &mut s);
    let b = game.events(&mut d, &mut s);
    assert!(!a.iter().any(|e| matches!(e, InputEvent::KeyboardLeave(..))));
    assert!(a.iter().any(|e| matches!(e, InputEvent::Key(30, _))));
    assert!(
        !b.iter()
            .any(|e| matches!(e, InputEvent::KeyboardEnter(..) | InputEvent::Key(..)))
    );
    s.command("workspace 10").unwrap();
    game.events(&mut d, &mut s);
    assert_eq!(s.tiles.len(), 1);
    assert_eq!(s.tiles[0].toplevel, s.windows[1].1);
}

#[test]
fn aw18_default_stays_on_current_workspace() {
    let (mut d, mut s) = seat(false);
    s.command("workspace 5").unwrap();
    let _editor = map(&mut d, &mut s, "editor");
    s.select_window(1);
    let _game = map(&mut d, &mut s, GAME);
    assert_eq!(s.desktop.locate(2), Some(ZERO));
    assert_eq!(s.desktop.active, 4);
    assert_eq!(s.desktop.current().focus, Some(1));
}

#[test]
fn aw18_follow_is_per_app_and_only_on_launch() {
    check_follow(true);
}

#[test]
fn aw18_explicit_off_stays_on_current_workspace() {
    check_follow(false);
}

fn check_follow(follow: bool) {
    let (mut d, mut s) = seat(false);
    let mut entries = rules(false);
    entries.insert(
        GAME.into(),
        json!({"workspace":10,"follow_on_launch":follow}),
    );
    s.config.rules.clear();
    s.config.apply_app_workspaces(entries);
    let mut game = map(&mut d, &mut s, GAME);
    assert_eq!(s.desktop.locate(1), Some(ZERO));
    assert_eq!(s.desktop.active, if follow { ZERO } else { 1 });
    if follow {
        assert_eq!(s.desktop.current().focus, Some(1));
    }
    s.command("workspace 6").unwrap();
    game.surface.commit();
    game.events(&mut d, &mut s);
    let _other = map(&mut d, &mut s, OTHER);
    assert_eq!(s.desktop.locate(2), Some(3));
    assert_eq!(s.desktop.active, 5);
}

#[test]
fn aw06_steam_process_identity_without_game_class() {
    use std::process::Command;
    let (_d, mut s) = seat(false);
    place(&mut s, 1, "Steam", None);
    let mut child = Command::new("/usr/bin/sleep")
        .arg("10")
        .env_clear()
        .env("SteamAppId", "1942280")
        .spawn()
        .unwrap();
    s.place_app(
        2,
        "generic-game".into(),
        None,
        Some(1),
        Some(child.id()),
        None,
    );
    let _ = child.kill();
    child.wait().unwrap();
    assert_eq!(s.desktop.locate(2), Some(ZERO));
}

#[test]
fn aw17_late_identity_never_flashes() {
    delayed_identity(true);
}

#[test]
fn aw17_anonymous_windows_are_not_held_forever() {
    delayed_identity(false);
}

fn delayed_identity(identified: bool) {
    // Submit a buffer before set_app_id. Inspect each render, including the first.
    let (mut d, mut s) = seat(false);
    let mut owner = steam(&mut d, &mut s);
    let mut game = map(&mut d, &mut s, "");
    let Window {
        client: c,
        surface,
        role,
        ..
    } = &mut game;
    let deadline = Instant::now() + Duration::from_secs(2);
    if identified {
        assert!(s.tiles.iter().all(|t| t.toplevel == s.windows[0].1));
        assert!(
            !owner
                .events(&mut d, &mut s)
                .iter()
                .any(|e| matches!(e, InputEvent::KeyboardLeave(..)))
        );
        role.set_app_id(GAME.into());
        surface.commit();
    }
    loop {
        roundtrip(c, &mut d, &mut s);
        if identified {
            assert!(s.tiles.iter().all(|t| t.toplevel == s.windows[0].1));
            assert!(
                !c.take_input_events()
                    .iter()
                    .any(|e| matches!(e, InputEvent::KeyboardEnter(..)))
            );
            if s.desktop.locate(2) == Some(ZERO) {
                break;
            }
        } else if s.desktop.locate(2) == Some(1)
            && s.tiles.iter().any(|t| t.toplevel == s.windows[1].1)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "unresolved placement, identified={identified}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

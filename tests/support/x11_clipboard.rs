use super::*;
use smithay::reexports::x11rb::{
    self,
    connection::Connection as XConnection,
    protocol::{Event, xproto::*},
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};
use std::io::Read;

#[path = "x11_clipboard/browser.rs"]
mod browser;

struct Desktop {
    _server: Server,
    dir: tempfile::TempDir,
    client: xdg_client::XdgClient,
    x: RustConnection,
    window: Window,
}

impl Desktop {
    fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let config = path.join("test.toml");
        let programs = std::env::var_os("PATH").unwrap();
        let search = std::env::join_paths(
            std::iter::once(path.to_owned()).chain(std::env::split_paths(&programs)),
        )
        .unwrap();
        fs::write(&config, "xwayland=true\n").unwrap();
        let mut server = Server(
            attached_child::command(env!("CARGO_BIN_EXE_picklede"))
                .arg("--serve")
                .arg("--config")
                .arg(&config)
                .env("PATH", search)
                .env("PICKLEDE_TEST_LOCKER", std::env::current_exe().unwrap())
                .env("XDG_RUNTIME_DIR", path)
                .env("XDG_CONFIG_HOME", path)
                .env("PICKLEDE_PREVIEW_DIR", path)
                .env_remove("DISPLAY")
                .env_remove("XAUTHORITY")
                .env_remove("WAYLAND_DISPLAY")
                .env_remove("WAYLAND_SOCKET")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let mut client = xdg_client::XdgClient::new(server.connect(&path.join("picklede-0")));
        client.discover_globals();
        client.roundtrip(|| {});
        client.transfers(false);
        let surface = client.create_surface();
        let (shell, role) = client.create_toplevel(&surface);
        role.set_app_id("picklede.wayland".into());
        surface.commit();
        client.roundtrip(|| {});
        shell.ack_configure(client.configure_serials()[0]);
        surface.attach(Some(&client.create_buffer()), 0, 0);
        surface.commit();
        client.roundtrip(|| {});
        let deadline = Instant::now() + Duration::from_secs(12);
        let name = loop {
            let query = ctl(path, &["query"]).output().unwrap();
            let state: serde_json::Value = serde_json::from_slice(&query.stdout).unwrap();
            if let Some(name) = state["x11_display"].as_str() {
                break name.to_owned();
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(20));
        };
        assert!(name.strip_prefix(':').unwrap().parse::<u32>().unwrap() >= 1000);
        let (x, screen) = RustConnection::connect(Some(&name)).unwrap();
        let window = x.generate_id().unwrap();
        x.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            window,
            x.setup().roots[screen].root,
            0,
            0,
            160,
            120,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )
        .unwrap()
        .check()
        .unwrap();
        x.map_window(window).unwrap();
        x.flush().unwrap();
        let desktop = Self {
            _server: server,
            dir,
            client,
            x,
            window,
        };
        desktop.wait_for(&["query"], |q| q["windows"][1]["rect"][2] == 640);
        desktop
    }

    fn control(&self, args: &[&str]) -> Vec<u8> {
        let output = ctl(self.dir.path(), args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        output.stdout
    }

    fn wait_for(
        &self,
        args: &[&str],
        ready: impl Fn(&serde_json::Value) -> bool,
    ) -> serde_json::Value {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let value = serde_json::from_slice(&self.control(args)).unwrap();
            if ready(&value) {
                return value;
            }
            assert!(Instant::now() < deadline, "timeout waiting for {args:?}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn focus(&mut self, id: &str) {
        self.control(&["focus", "window", id]);
        self.client.roundtrip(|| {});
    }

    fn lock(&self) {
        // Reuse the private lock client from the nested desktop test in its unlockable mode.
        let path = self.dir.path();
        fs::write(path.join("confirmed"), []).unwrap();
        let locker = path.join("picklede-lock");
        fs::write(&locker, "#!/bin/sh\nexec \"$PICKLEDE_TEST_LOCKER\" --exact nested_frame_reaches_a_private_parent_and_closes_cleanly\n").unwrap();
        fs::set_permissions(locker, fs::Permissions::from_mode(0o700)).unwrap();
        self.control(&["lock-session"]);
        self.wait_for(&["query"], |v| {
            v["lock_confirmed"] == true && path.join("replacement").exists()
        });
    }

    fn unlock(&self) {
        fs::write(self.dir.path().join("allow-unlock"), []).unwrap();
        self.wait_for(&["query"], |v| {
            v["windows"].is_array() && self.dir.path().join("unlocked").exists()
        });
    }

    fn policy(&self, mib: u8, text_only: bool) {
        let config = self.dir.path().join("picklede");
        fs::create_dir_all(&config).unwrap();
        fs::write(
            config.join("desktop.json"),
            serde_json::json!({"clipboard_mib": mib, "clipboard_text_only": text_only}).to_string(),
        )
        .unwrap();
        self.control(&["reload"]);
    }

    fn atom(&self, name: &str) -> Atom {
        self.x
            .intern_atom(false, name.as_bytes())
            .unwrap()
            .reply()
            .unwrap()
            .atom
    }

    fn request_copy(&self, target: Atom) -> SelectionRequestEvent {
        let selection = self.atom("CLIPBOARD");
        let targets = self.atom("TARGETS");
        self.x
            .set_selection_owner(self.window, selection, x11rb::CURRENT_TIME)
            .unwrap();
        self.x.flush().unwrap();
        let deadline = Instant::now() + TIMEOUT;
        loop {
            assert!(Instant::now() < deadline, "no X11 data request");
            match self.x.poll_for_event().unwrap() {
                Some(Event::SelectionRequest(e)) if e.selection == selection => {
                    if e.target == target {
                        return e;
                    }
                    assert_eq!(e.target, targets);
                    self.x
                        .change_property32(
                            PropMode::REPLACE,
                            e.requestor,
                            e.property,
                            AtomEnum::ATOM,
                            &[targets, target],
                        )
                        .unwrap();
                    self.notify(e);
                }
                None => thread::sleep(Duration::from_millis(1)),
                _ => {}
            }
        }
    }

    fn notify(&self, e: SelectionRequestEvent) {
        self.x
            .send_event(
                false,
                e.requestor,
                EventMask::NO_EVENT,
                SelectionNotifyEvent {
                    response_type: SELECTION_NOTIFY_EVENT,
                    sequence: 0,
                    time: e.time,
                    selection: e.selection,
                    target: e.target,
                    requestor: e.requestor,
                    property: e.property,
                },
            )
            .unwrap();
        self.x.flush().unwrap();
    }

    fn copy_x11(&self, mime: &str, bytes: &[u8], incremental: Option<&[u32]>) {
        let e = self.request_copy(self.atom(mime));
        self.x
            .change_window_attributes(
                e.requestor,
                &ChangeWindowAttributesAux::new()
                    .event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY),
            )
            .unwrap();
        if let Some(hint) = incremental {
            self.x
                .change_property32(
                    PropMode::REPLACE,
                    e.requestor,
                    e.property,
                    self.atom("INCR"),
                    hint,
                )
                .unwrap();
        } else {
            self.x
                .change_property8(PropMode::REPLACE, e.requestor, e.property, e.target, bytes)
                .unwrap();
        }
        self.notify(e);
        // Exercise uneven growth up to the item limit.
        let mut parts = bytes.chunks(60_000).chain([&[][..]]);
        let deadline = Instant::now() + TIMEOUT;
        loop {
            assert!(Instant::now() < deadline, "X11 owner timeout");
            match self.x.poll_for_event().unwrap() {
                Some(Event::PropertyNotify(p))
                    if p.window == e.requestor
                        && p.atom == e.property
                        && p.state == Property::DELETE =>
                {
                    if incremental.is_none() {
                        break;
                    }
                    let Some(chunk) = parts.next() else { break };
                    self.x
                        .change_property8(
                            PropMode::REPLACE,
                            e.requestor,
                            e.property,
                            e.target,
                            chunk,
                        )
                        .unwrap();
                    self.x.flush().unwrap();
                }
                Some(Event::DestroyNotify(p)) if p.window == e.requestor => break,
                None => thread::sleep(Duration::from_millis(1)),
                _ => {}
            }
        }
    }

    fn paste_wayland(&mut self, mime: &str) -> Vec<u8> {
        self.focus("1");
        self.client.roundtrip(|| {});
        let mut rx = self.client.receive(mime, false);
        // The same test client can also own the selection. Drain while dispatching its send event.
        let reader = thread::spawn(move || {
            let mut bytes = Vec::new();
            rx.read_to_end(&mut bytes).unwrap();
            bytes
        });
        self.client.roundtrip(|| {});
        reader.join().unwrap()
    }

    fn paste(&mut self, mime: &str) -> Option<Vec<u8>> {
        let selection = self.atom("CLIPBOARD");
        let target = self.atom(mime);
        let property = self.atom("_PICKLEDE_TEST");
        let incr = self.atom("INCR");
        self.x
            .convert_selection(
                self.window,
                selection,
                target,
                property,
                x11rb::CURRENT_TIME,
            )
            .unwrap();
        self.x.flush().unwrap();
        let deadline = Instant::now() + TIMEOUT;
        let mut bytes = Vec::new();
        let mut incremental = None;
        loop {
            assert!(Instant::now() < deadline, "timeout pasting {mime}");
            match self.x.poll_for_event().unwrap() {
                Some(Event::SelectionNotify(e))
                    if e.target == target && e.selection == selection =>
                {
                    if e.property == x11rb::NONE {
                        return None;
                    }
                    assert_eq!(e.property, property);
                }
                Some(Event::PropertyNotify(e))
                    if incremental.is_some()
                        && e.atom == property
                        && e.state == Property::NEW_VALUE => {}
                Some(_) => continue,
                None => {
                    self.client.roundtrip(|| {});
                    thread::sleep(Duration::from_millis(1));
                    continue;
                }
            }
            let reply = self
                .x
                .get_property(true, self.window, property, AtomEnum::ANY, 0, 1024 * 1024)
                .unwrap()
                .reply()
                .unwrap();
            assert_eq!(reply.bytes_after, 0);
            if reply.type_ == incr {
                assert!(incremental.is_none());
                incremental = Some(reply.value32().unwrap().next().unwrap() as usize);
                continue;
            }
            assert_ne!(reply.type_, x11rb::NONE);
            bytes.extend_from_slice(&reply.value);
            if incremental.is_none() || reply.value.is_empty() {
                if let Some(size) = incremental {
                    assert_eq!(bytes.len(), size, "wrong incremental length for {mime}");
                }
                return Some(bytes);
            }
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn headless_workload_private_xwayland_full_clipboard_entries() {
    const SIZE: usize = 4 * 1024 * 1024;
    let mut desktop = Desktop::start();
    desktop.focus("2");
    let root = format!("/proc/{}", desktop._server.0.id());
    let sample = |stage: &str| {
        let status = fs::read_to_string(format!("{root}/status")).unwrap();
        let kib = |key: &str| {
            status
                .lines()
                .find_map(|line| line.strip_prefix(key))
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
                .parse::<u64>()
                .unwrap()
        };
        let fds = fs::read_dir(format!("{root}/fd")).unwrap().count();
        println!(
            "X11 clipboard {stage} RSS {} KiB, peak {} KiB, {fds} descriptors",
            kib("VmRSS:"),
            kib("VmHWM:")
        );
    };
    let mut bytes = vec![b'a'; SIZE];
    let mut previous = 0;
    let mut held_offers = Vec::new();
    sample("warm");
    let start = Instant::now();
    for i in 1..=6 {
        // Equal prefixes force duplicate checks to compare the full entries.
        bytes[SIZE - 1] = b'0' + i as u8;
        desktop.copy_x11("UTF8_STRING", &bytes, Some(&[]));
        let history = desktop.wait_for(&["clipboard"], |v| {
            v[0]["id"].as_u64().is_some_and(|id| id > previous)
        });
        previous = history[0]["id"].as_u64().unwrap();
        assert_eq!(history.as_array().unwrap().len(), i.min(4));
        let usage: serde_json::Value =
            serde_json::from_slice(&desktop.control(&["clipboard", "usage"])).unwrap();
        assert_eq!(usage["bytes"], i.min(4) * SIZE);
        assert!(desktop.paste_wayland("text/plain") == bytes);
        // Keep the old protocol objects alive through eviction and clear.
        held_offers.push(desktop.client.take_selection_offer());
        desktop.control(&["clipboard", "restore", &previous.to_string()]);
        desktop.focus("2");
        assert!(desktop.paste("UTF8_STRING").as_deref() == Some(&bytes[..]));
        if i == 4 {
            sample("full");
        }
    }
    println!(
        "Six 4 MiB X11 copies, Wayland pastes and X11 restores took {:?}",
        start.elapsed()
    );
    sample("after eviction");
    desktop.copy_x11("UTF8_STRING", b"done", None);
    desktop.wait_for(&["clipboard"], |v| v[0]["preview"] == "done");
    desktop.control(&["clipboard", "clear"]);
    assert_eq!(desktop.control(&["clipboard"]), b"[]\n");
    assert_eq!(desktop.paste_wayland("text/plain"), b"done");
    sample("after clear");
    for offer in held_offers {
        offer.destroy();
    }
}

#[test]
fn private_xwayland_auto_focus_allows_clipboard_on_the_first_frame() {
    let mut desktop = Desktop::start();
    desktop.focus("1");
    desktop.client.copy("text/plain", b"new window", None);
    desktop.client.roundtrip(|| {});
    desktop.client.roundtrip(|| {});
    desktop.wait_for(&["clipboard"], |v| v[0]["preview"] == "new window");
    fs::write(
        desktop.dir.path().join("test.toml"),
        "xwayland=true\nfocus_on_map=true\n",
    )
    .unwrap();
    desktop.control(&["reload"]);
    let gc = desktop.x.generate_id().unwrap();
    desktop
        .x
        .create_gc(gc, desktop.window, &CreateGCAux::new().foreground(0x557799))
        .unwrap();
    // A newly associated X11 surface can precede its first Wayland buffer.
    for width in 1..=3 {
        desktop.x.unmap_window(desktop.window).unwrap();
        desktop.x.flush().unwrap();
        desktop.wait_for(&["query"], |v| v["windows"].as_array().unwrap().len() == 1);
        desktop.x.map_window(desktop.window).unwrap();
        desktop.x.flush().unwrap();
        desktop.wait_for(&["query"], |v| v["windows"][1]["rect"].is_array());
        if width == 2 {
            desktop.focus("1");
        }
        // XWayland can leave a remapped window without a buffer until it draws again.
        desktop
            .x
            .poly_fill_rectangle(
                desktop.window,
                gc,
                &[Rectangle {
                    x: 0,
                    y: 0,
                    width,
                    height: 2,
                }],
            )
            .unwrap();
        desktop.x.flush().unwrap();
        if width == 2 {
            // The first frame cannot reclaim focus after the user selected another window.
            assert_eq!(desktop.paste("UTF8_STRING"), None);
            assert_eq!(desktop.paste_wayland("text/plain"), b"new window");
            continue;
        }
        let deadline = Instant::now() + TIMEOUT;
        while desktop.x.get_input_focus().unwrap().reply().unwrap().focus != desktop.window {
            assert!(
                Instant::now() < deadline,
                "new X11 window never gained focus"
            );
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            desktop.paste("UTF8_STRING").as_deref(),
            Some(&b"new window"[..])
        );
    }
    desktop.x.free_gc(gc).unwrap();
    desktop.copy_x11("UTF8_STRING", b"return copy", None);
    assert_eq!(desktop.paste_wayland("text/plain"), b"return copy");
}

#[test]
fn private_xwayland_revokes_wayland_offers_on_focus_change_restore_and_lock() {
    use std::os::{fd::AsFd, unix::net::UnixStream};
    use wayland_client::protocol::wl_data_offer::WlDataOffer;

    let read = |desktop: &mut Desktop, offer: &WlDataOffer| {
        let (mut rx, tx) = UnixStream::pair().unwrap();
        rx.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        offer.receive("text/plain".into(), tx.as_fd());
        drop(tx);
        desktop.client.roundtrip(|| {});
        let mut bytes = Vec::new();
        rx.read_to_end(&mut bytes).unwrap();
        bytes
    };
    let mut desktop = Desktop::start();
    desktop.focus("2");
    desktop.copy_x11("UTF8_STRING", b"first", None);
    let history = desktop.wait_for(&["clipboard"], |v| v[0]["preview"] == "first");
    desktop.focus("1");
    let original = desktop.client.take_selection_offer();
    assert_eq!(read(&mut desktop, &original), b"first");
    // A second surface on this connection does not change the focused client.
    let surface = desktop.client.create_surface();
    let (shell, _role) = desktop.client.create_toplevel(&surface);
    surface.commit();
    desktop.client.roundtrip(|| {});
    shell.ack_configure(*desktop.client.configure_serials().last().unwrap());
    surface.attach(Some(&desktop.client.create_buffer()), 0, 0);
    surface.commit();
    desktop.client.roundtrip(|| {});
    desktop.focus("3");
    assert_eq!(read(&mut desktop, &original), b"first");
    desktop.focus("1");
    assert_eq!(read(&mut desktop, &original), b"first");
    desktop.focus("2");
    assert!(read(&mut desktop, &original).is_empty());
    desktop.focus("1");
    assert!(read(&mut desktop, &original).is_empty());
    original.destroy();
    let before_empty = desktop.client.take_selection_offer();
    desktop.control(&["workspace", "2"]);
    assert!(read(&mut desktop, &before_empty).is_empty());
    desktop.control(&["workspace", "1"]);
    desktop.focus("1");
    assert!(read(&mut desktop, &before_empty).is_empty());
    before_empty.destroy();
    let before_restore = desktop.client.take_selection_offer();
    assert_eq!(read(&mut desktop, &before_restore), b"first");
    desktop.control(&["clipboard", "restore", &history[0]["id"].to_string()]);
    desktop.client.roundtrip(|| {});
    assert!(read(&mut desktop, &before_restore).is_empty());
    before_restore.destroy();
    desktop.focus("2");
    assert_eq!(desktop.paste("UTF8_STRING").as_deref(), Some(&b"first"[..]));
    desktop.control(&["workspace", "2"]);
    assert_eq!(desktop.paste("UTF8_STRING"), None);
    desktop.control(&["workspace", "1"]);
    desktop.focus("1");
    let before_lock = desktop.client.take_selection_offer();
    assert_eq!(read(&mut desktop, &before_lock), b"first");
    desktop.lock();
    assert!(read(&mut desktop, &before_lock).is_empty());
    desktop.unlock();
    desktop.focus("1");
    assert!(read(&mut desktop, &before_lock).is_empty());
    before_lock.destroy();
    let current = desktop.client.take_selection_offer();
    desktop.control(&["clipboard", "clear"]);
    assert_eq!(read(&mut desktop, &current), b"first");
    desktop.client.copy("text/plain", b"second", None);
    desktop.client.roundtrip(|| {});
    assert!(read(&mut desktop, &current).is_empty());
    current.destroy();
    assert_eq!(desktop.paste_wayland("text/plain"), b"second");
}

#[test]
fn private_xwayland_copies_to_wayland_history_and_restore() {
    let mut desktop = Desktop::start();
    desktop.focus("2");
    let text = "測試文字🍐\n".as_bytes();
    desktop.copy_x11("UTF8_STRING", text, None);
    let history = desktop.wait_for(&["clipboard", "search", "測試"], |v| {
        v[0]["id"].is_number()
    });
    let id = history[0]["id"].to_string();
    assert_eq!(desktop.paste_wayland("text/plain"), text);
    desktop.focus("2");
    let bytes = (0..1024 * 1024)
        .map(|i| (i % 251) as u8)
        .collect::<Vec<_>>();
    desktop.copy_x11("image/png", &bytes, Some(&[bytes.len() as u32]));
    desktop.wait_for(&["clipboard", "usage"], |v| v["count"] == 2);
    assert!(desktop.paste_wayland("image/png") == bytes);
    desktop.control(&["clipboard", "restore", &id]);
    desktop.focus("2");
    assert_eq!(desktop.paste("UTF8_STRING").as_deref(), Some(text));
    assert_eq!(desktop.paste_wayland("text/plain;charset=utf-8"), text);
    desktop.policy(0, false);
    desktop.focus("2");
    desktop.copy_x11("image/jpeg", b"image bytes", Some(&[]));
    assert_eq!(desktop.paste_wayland("image/jpeg"), b"image bytes");
    desktop.wait_for(&["clipboard", "usage"], |v| v["count"] == 0);
}

#[test]
fn private_xwayland_utf8_mime_variants_share_one_history_entry() {
    let mut desktop = Desktop::start();
    let bytes = "廣東話 🍐\n".as_bytes();
    let mut previous = 0;
    for mime in [
        "text/plain;charset=utf-8",
        "text/plain;charset=UTF-8",
        "text/plain; charset=utf-8",
        "text/plain; charset=UTF-8",
    ] {
        desktop.focus("2");
        desktop.copy_x11(mime, bytes, None);
        let history = desktop.wait_for(&["clipboard"], |v| {
            v[0]["id"].as_u64().is_some_and(|id| id > previous)
        });
        assert_eq!(history.as_array().unwrap().len(), 1);
        previous = history[0]["id"].as_u64().unwrap();
        assert_eq!(desktop.paste_wayland(mime), bytes);
        desktop.control(&["clipboard", "restore", &previous.to_string()]);
        desktop.focus("2");
        let atom = desktop.atom(mime).to_ne_bytes();
        assert!(
            desktop
                .paste("TARGETS")
                .unwrap()
                .chunks_exact(4)
                .any(|a| a == atom)
        );
        assert_eq!(desktop.paste(mime).as_deref(), Some(bytes));
    }
}

#[test]
fn private_xwayland_round_trips_latin1_across_chunk_boundaries() {
    let mut desktop = Desktop::start();
    desktop.focus("2");
    // The first accented character crosses the 64 KiB UTF-8 boundary.
    let mut legacy = vec![b'a'; 65535];
    legacy.extend([0xe9; 70000]);
    legacy.push(0xff);
    let text: String = legacy.iter().copied().map(char::from).collect();
    desktop.copy_x11("STRING", &legacy, Some(&[legacy.len() as u32]));
    let history = desktop.wait_for(&["clipboard"], |v| v[0]["size"] == text.len());
    assert!(desktop.paste_wayland("text/plain") == text.as_bytes());
    desktop.control(&["clipboard", "restore", &history[0]["id"].to_string()]);
    desktop.focus("2");
    let string = Atom::from(AtomEnum::STRING).to_ne_bytes();
    assert!(
        desktop
            .paste("TARGETS")
            .unwrap()
            .chunks_exact(4)
            .any(|a| a == string)
    );
    assert!(desktop.paste("STRING").unwrap() == legacy);
    assert!(desktop.paste("UTF8_STRING").unwrap() == text.as_bytes());
    desktop.wait_for(&["clipboard", "usage"], |v| {
        v["count"] == 1 && v["bytes"] == text.len()
    });
}

#[test]
fn private_xwayland_save_waits_for_the_complete_incremental_selection() {
    let mut desktop = Desktop::start();
    desktop.focus("2");
    let target = desktop.atom("text/plain; charset=UTF-8");
    let manager = desktop.atom("CLIPBOARD_MANAGER");
    let save = desktop.atom("SAVE_TARGETS");
    let property = desktop.atom("_PICKLEDE_SAVE_TEST");
    let e = desktop.request_copy(target);
    let x = &desktop.x;
    x.change_window_attributes(
        e.requestor,
        &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    )
    .unwrap();
    x.change_property32(
        PropMode::REPLACE,
        desktop.window,
        property,
        AtomEnum::ATOM,
        &[target],
    )
    .unwrap();
    x.convert_selection(desktop.window, manager, save, property, x11rb::CURRENT_TIME)
        .unwrap();
    x.change_property32(
        PropMode::REPLACE,
        e.requestor,
        e.property,
        desktop.atom("INCR"),
        &[9],
    )
    .unwrap();
    desktop.notify(e);
    let mut chunks = [b"first".as_slice(), b"last", b""].into_iter();
    let deadline = Instant::now() + TIMEOUT;
    loop {
        assert!(Instant::now() < deadline, "missing clipboard save reply");
        match x.poll_for_event().unwrap() {
            Some(Event::PropertyNotify(p))
                if p.window == e.requestor && p.state == Property::DELETE =>
            {
                if let Some(chunk) = chunks.next() {
                    x.change_property8(PropMode::REPLACE, e.requestor, e.property, target, chunk)
                        .unwrap();
                    x.flush().unwrap();
                }
            }
            Some(Event::SelectionNotify(n)) if n.selection == manager => {
                assert_eq!(chunks.len(), 0, "premature clipboard save reply");
                assert_eq!(n.target, save);
                assert_eq!(n.property, property);
                break;
            }
            Some(_) => {}
            None => thread::sleep(Duration::from_millis(1)),
        }
    }
    assert_eq!(desktop.paste("UTF8_STRING").unwrap(), b"firstlast");
    assert_eq!(desktop.paste_wayland("text/plain"), b"firstlast");
    desktop.wait_for(&["clipboard", "usage"], |v| v["count"] == 1);
}

#[test]
fn private_xwayland_save_refuses_canceled_and_unsupported_targets() {
    let mut desktop = Desktop::start();
    desktop.focus("2");
    let manager = desktop.atom("CLIPBOARD_MANAGER");
    let save = desktop.atom("SAVE_TARGETS");
    let property = desktop.atom("_PICKLEDE_SAVE_TEST");
    let x = &desktop.x;
    let request = |property: Atom| {
        x.convert_selection(desktop.window, manager, save, property, x11rb::CURRENT_TIME)
            .unwrap();
        x.flush().unwrap();
    };
    let response = || {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            assert!(Instant::now() < deadline, "missing save response");
            if let Some(Event::SelectionNotify(n)) = x.poll_for_event().unwrap()
                && n.selection == manager
                && n.target == save
            {
                return n.property;
            }
            thread::sleep(Duration::from_millis(1));
        }
    };
    let first = desktop.request_copy(desktop.atom("UTF8_STRING"));
    request(x11rb::NONE);
    desktop.control(&["clipboard", "clear"]);
    assert_eq!(response(), x11rb::NONE);
    assert!(
        x.get_window_attributes(first.requestor)
            .unwrap()
            .reply()
            .is_err()
    );
    desktop.copy_x11("UTF8_STRING", b"new", None);
    x.change_property32(
        PropMode::REPLACE,
        desktop.window,
        property,
        AtomEnum::ATOM,
        &[desktop.atom("image/png")],
    )
    .unwrap();
    request(property);
    assert_eq!(response(), x11rb::NONE);
    assert_eq!(
        x.get_selection_owner(desktop.atom("CLIPBOARD"))
            .unwrap()
            .reply()
            .unwrap()
            .owner,
        desktop.window
    );
    request(x11rb::NONE);
    assert_eq!(response(), save);
    let string = Atom::from(AtomEnum::STRING);
    desktop.copy_x11("STRING", b"Caf\xe9", None);
    x.change_property32(
        PropMode::REPLACE,
        desktop.window,
        property,
        AtomEnum::ATOM,
        &[string],
    )
    .unwrap();
    request(property);
    assert_eq!(response(), property);
    let saved = x
        .get_property(true, desktop.window, property, AtomEnum::ATOM, 0, 8)
        .unwrap()
        .reply()
        .unwrap();
    assert_eq!(saved.value32().unwrap().collect::<Vec<_>>(), [string]);
    assert_eq!(desktop.paste("STRING").unwrap(), b"Caf\xe9");
    assert_eq!(desktop.paste("UTF8_STRING").unwrap(), "Café".as_bytes());
}

#[test]
fn private_xwayland_times_out_a_stalled_save_and_accepts_the_next_copy() {
    let mut desktop = Desktop::start();
    desktop.focus("2");
    let request = desktop.request_copy(desktop.atom("UTF8_STRING"));
    let manager = desktop.atom("CLIPBOARD_MANAGER");
    let save = desktop.atom("SAVE_TARGETS");
    desktop
        .x
        .convert_selection(
            desktop.window,
            manager,
            save,
            x11rb::NONE,
            x11rb::CURRENT_TIME,
        )
        .unwrap();
    desktop.x.flush().unwrap();
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        assert!(Instant::now() < deadline, "stalled save never expired");
        if let Some(Event::SelectionNotify(e)) = desktop.x.poll_for_event().unwrap()
            && e.selection == manager
            && e.target == save
        {
            assert_eq!(e.property, x11rb::NONE);
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        desktop
            .x
            .get_window_attributes(request.requestor)
            .unwrap()
            .reply()
            .is_err()
    );
    assert_eq!(desktop.control(&["clipboard"]), b"[]\n");
    desktop.copy_x11("UTF8_STRING", b"recovered", None);
    assert_eq!(desktop.paste_wayland("text/plain"), b"recovered");
}

#[test]
fn private_xwayland_retains_completed_copies_on_exit_but_respects_explicit_clear() {
    let mut desktop = Desktop::start();
    desktop.focus("2");
    let selection = desktop.atom("CLIPBOARD");
    let view = desktop.window;
    let owner = desktop.x.generate_id().unwrap();
    desktop
        .x
        .create_window(
            0,
            owner,
            view,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new(),
        )
        .unwrap()
        .check()
        .unwrap();
    desktop.window = owner;
    desktop.copy_x11("UTF8_STRING", b"after exit", None);
    desktop.window = view;
    desktop.wait_for(&["clipboard"], |v| v[0]["preview"] == "after exit");
    let current = || {
        desktop
            .x
            .get_selection_owner(selection)
            .unwrap()
            .reply()
            .unwrap()
            .owner
    };
    assert_eq!(current(), owner);
    desktop.x.destroy_window(owner).unwrap().check().unwrap();
    let deadline = Instant::now() + TIMEOUT;
    while current() == x11rb::NONE {
        assert!(
            Instant::now() < deadline,
            "selection disappeared after X11 owner exit"
        );
        thread::sleep(Duration::from_millis(5));
    }
    assert_ne!(current(), owner);
    assert_eq!(desktop.paste("UTF8_STRING").unwrap(), b"after exit");
    assert_eq!(desktop.paste_wayland("text/plain"), b"after exit");

    desktop.focus("2");
    desktop.copy_x11("UTF8_STRING", b"explicit clear", None);
    desktop
        .x
        .set_selection_owner(x11rb::NONE, selection, x11rb::CURRENT_TIME)
        .unwrap()
        .check()
        .unwrap();
    assert_eq!(desktop.paste("UTF8_STRING"), None);
    desktop.focus("1");
    desktop.client.roundtrip(|| {});
    assert!(!desktop.client.has_selection());
}

#[test]
fn private_xwayland_keeps_a_wayland_copy_after_the_source_disconnects() {
    let mut desktop = Desktop::start();
    let text = "資料已經複製".as_bytes();
    {
        let socket = display_socket::probe(&desktop.dir.path().join("picklede-0")).unwrap();
        let mut source = xdg_client::XdgClient::new(Connection::from_socket(socket).unwrap());
        source.discover_globals();
        source.roundtrip(|| {});
        source.transfers(false);
        let surface = source.create_surface();
        let (shell, role) = source.create_toplevel(&surface);
        role.set_app_id("picklede.source".into());
        surface.commit();
        source.roundtrip(|| {});
        shell.ack_configure(source.configure_serials()[0]);
        surface.attach(Some(&source.create_buffer()), 0, 0);
        surface.commit();
        source.roundtrip(|| {});
        desktop.focus("3");
        source.roundtrip(|| {});
        source.copy("text/plain", text, None);
        for _ in 0..3 {
            source.roundtrip(|| {});
        }
        desktop.wait_for(&["clipboard"], |v| v[0]["id"].is_number());
    }
    desktop.wait_for(&["query"], |v| v["windows"].as_array().unwrap().len() == 2);
    desktop.focus("2");
    assert_eq!(desktop.paste("UTF8_STRING").unwrap(), text);
    assert_eq!(desktop.paste_wayland("text/plain"), text);
    desktop.wait_for(&["clipboard", "usage"], |v| v["count"] == 1);
    desktop.focus("2");
    desktop
        .x
        .set_selection_owner(x11rb::NONE, desktop.atom("CLIPBOARD"), x11rb::CURRENT_TIME)
        .unwrap()
        .check()
        .unwrap();
    desktop.focus("1");
    desktop.client.roundtrip(|| {});
    assert!(!desktop.client.has_selection());
}

#[test]
fn private_xwayland_withdraws_uncached_offers_on_wayland_disconnect() {
    let mut desktop = Desktop::start();
    desktop.policy(0, false);
    desktop.focus("1");
    desktop.client.copy("text/plain", b"live source", None);
    desktop.client.roundtrip(|| {});
    desktop.focus("2");
    assert_eq!(desktop.paste("UTF8_STRING").unwrap(), b"live source");

    let socket = display_socket::probe(&desktop.dir.path().join("picklede-0")).unwrap();
    desktop.client = xdg_client::XdgClient::new(Connection::from_socket(socket).unwrap());
    desktop.wait_for(&["query"], |v| v["windows"].as_array().unwrap().len() == 1);
    let selection = desktop.atom("CLIPBOARD");
    let deadline = Instant::now() + TIMEOUT;
    while desktop
        .x
        .get_selection_owner(selection)
        .unwrap()
        .reply()
        .unwrap()
        .owner
        != x11rb::NONE
    {
        assert!(
            Instant::now() < deadline,
            "disconnected source still owns CLIPBOARD"
        );
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(desktop.paste("TARGETS"), None);
    assert_eq!(desktop.paste("UTF8_STRING"), None);
    desktop.wait_for(&["clipboard", "usage"], |v| v["count"] == 0);
}

#[test]
fn private_xwayland_rejects_partial_oversized_and_superseded_copies() {
    let mut desktop = Desktop::start();
    desktop.focus("2");
    let target = desktop.atom("UTF8_STRING");
    let first = desktop.request_copy(target);
    desktop.control(&["clipboard", "clear"]);
    let gone = |window| {
        let deadline = Instant::now() + Duration::from_secs(1);
        while desktop
            .x
            .get_window_attributes(window)
            .unwrap()
            .reply()
            .is_ok()
        {
            assert!(Instant::now() < deadline, "old clipboard read still active");
            thread::sleep(Duration::from_millis(1));
        }
    };
    gone(first.requestor);
    let second = desktop.request_copy(target);
    desktop.policy(8, false);
    gone(second.requestor);
    desktop.copy_x11("UTF8_STRING", b"incomplete", Some(&[123]));
    desktop.copy_x11("UTF8_STRING", b"oversized", Some(&[4 * 1024 * 1024 + 1]));
    desktop.copy_x11("image/png", &vec![17; 4 * 1024 * 1024 + 1], Some(&[]));
    assert_eq!(desktop.control(&["clipboard"]), b"[]\n");
    let late = desktop.request_copy(target);
    desktop.copy_x11("STRING", b"Caf\xe9", None);
    gone(late.requestor);
    desktop.notify(late);
    let history = desktop.wait_for(&["clipboard"], |v| v[0]["preview"] == "Café");
    assert_eq!(history.as_array().unwrap().len(), 1);
    assert_eq!(desktop.paste_wayland("text/plain"), "Café".as_bytes());
}

#[test]
fn private_xwayland_pastes_wayland_and_restored_selections_only_with_focus() {
    let mut desktop = Desktop::start();
    desktop
        .x
        .set_selection_owner(
            desktop.window,
            AtomEnum::PRIMARY.into(),
            x11rb::CURRENT_TIME,
        )
        .unwrap()
        .check()
        .unwrap();
    desktop.focus("1");
    let text = "PickleDE 剪貼簿 🍐".as_bytes();
    desktop.client.copy("text/plain; charset=utf-8", text, None);
    for _ in 0..3 {
        desktop.client.roundtrip(|| {});
    }
    let history = desktop.wait_for(&["clipboard"], |v| v[0]["id"].is_number());
    let id = history[0]["id"].to_string();
    assert_eq!(desktop.paste("UTF8_STRING"), None);
    desktop.focus("2");
    let targets = desktop.paste("TARGETS").unwrap();
    assert!(
        targets
            .chunks_exact(4)
            .any(|atom| atom == desktop.atom("UTF8_STRING").to_ne_bytes())
    );
    assert_eq!(desktop.paste("UTF8_STRING").as_deref(), Some(text));
    assert_eq!(desktop.paste("text/plain").as_deref(), Some(text));
    assert!(
        !targets
            .chunks_exact(4)
            .any(|a| a == Atom::from(AtomEnum::STRING).to_ne_bytes())
    );
    assert_eq!(desktop.paste("STRING"), None);
    assert_eq!(desktop.paste("image/png"), None);

    desktop.focus("1");
    let image = vec![31; 1024 * 1024];
    desktop.client.copy("image/png", &image, None);
    for _ in 0..3 {
        desktop.client.roundtrip(|| {});
    }
    desktop.wait_for(&["clipboard", "usage"], |v| v["count"] == 2);
    desktop.focus("2");
    assert!(desktop.paste("image/png").as_ref() == Some(&image));
    assert_eq!(desktop.paste("UTF8_STRING"), None);
    desktop.control(&["clipboard", "restore", &id]);
    desktop.control(&["clipboard", "clear"]);
    assert_eq!(desktop.paste("UTF8_STRING").as_deref(), Some(text));
    desktop.focus("1");
    assert_eq!(desktop.paste("UTF8_STRING"), None);
    assert_eq!(
        desktop
            .x
            .get_selection_owner(AtomEnum::PRIMARY.into())
            .unwrap()
            .reply()
            .unwrap()
            .owner,
        desktop.window
    );
}

#[test]
fn private_xwayland_finishes_buffered_requests_after_yielding() {
    let mut desktop = Desktop::start();
    desktop.focus("1");
    desktop.client.copy("text/plain", b"burst", None);
    for _ in 0..3 {
        desktop.client.roundtrip(|| {});
    }
    desktop.wait_for(&["clipboard", "usage"], |v| v["count"] == 1);
    desktop.focus("2");
    let selection = desktop.atom("CLIPBOARD");
    let target = desktop.atom("TARGETS");
    let property = desktop.atom("_PICKLEDE_TEST_BURST");
    // Leave one request in the last batch. No further X11 traffic should be needed.
    let mut pending = 257;
    for _ in 0..pending {
        desktop
            .x
            .convert_selection(
                desktop.window,
                selection,
                target,
                property,
                x11rb::CURRENT_TIME,
            )
            .unwrap();
    }
    desktop.x.flush().unwrap();
    let deadline = Instant::now() + TIMEOUT;
    while pending != 0 {
        assert!(Instant::now() < deadline, "{pending} missing X11 replies");
        match desktop.x.poll_for_event().unwrap() {
            Some(Event::SelectionNotify(e)) if e.selection == selection && e.target == target => {
                assert_eq!(e.property, property);
                pending -= 1;
            }
            Some(_) => {}
            None => thread::sleep(Duration::from_millis(1)),
        }
    }
    assert_eq!(desktop.paste("UTF8_STRING").unwrap(), b"burst");
    desktop.wait_for(&["clipboard", "usage"], |v| v["count"] == 1);
}

#[test]
fn headless_workload_private_xwayland_pastes_a_full_item_without_history() {
    const SIZE: usize = 4 * 1024 * 1024;
    let mut desktop = Desktop::start();
    desktop.policy(0, false);
    desktop.focus("1");
    let bytes: Vec<u8> = (0..=SIZE).map(|i| (i % 251) as u8).collect();
    desktop.client.copy("image/png", &bytes[..SIZE], None);
    desktop.client.roundtrip(|| {});
    desktop.focus("2");
    let start = Instant::now();
    assert!(desktop.paste("image/png").as_deref() == Some(&bytes[..SIZE]));
    println!("Live 4 MiB Wayland paste to X11 took {:?}", start.elapsed());
    // One extra byte must reject the whole request and leave the next paste usable.
    desktop.focus("1");
    desktop.client.copy("image/png", &bytes, None);
    desktop.client.roundtrip(|| {});
    desktop.focus("2");
    assert!(desktop.paste("image/png").is_none());
    desktop.focus("1");
    desktop.client.copy("text/plain", b"next", None);
    desktop.client.roundtrip(|| {});
    desktop.focus("2");
    assert_eq!(desktop.paste("UTF8_STRING").unwrap(), b"next");
    desktop.wait_for(&["clipboard", "usage"], |v| {
        v["count"] == 0 && v["bytes"] == 0
    });
}

#[test]
fn private_xwayland_paste_does_not_require_history() {
    let mut desktop = Desktop::start();
    for (mib, text_only, mime) in [(0, false, "text/plain"), (1, true, "image/jpeg")] {
        desktop.policy(mib, text_only);
        desktop.focus("1");
        let payload = vec![42; 96 * 1024];
        desktop.client.copy(mime, &payload, None);
        desktop.client.roundtrip(|| {});
        desktop.focus("2");
        assert!(desktop.paste(mime).as_ref() == Some(&payload));
        if mime == "text/plain" {
            assert!(desktop.paste("STRING").as_ref() == Some(&payload));
            desktop.focus("1");
            desktop.client.copy(mime, "香港".as_bytes(), None);
            desktop.client.roundtrip(|| {});
            desktop.focus("2");
            assert_eq!(desktop.paste("STRING"), None);
            assert_eq!(desktop.paste("UTF8_STRING").unwrap(), "香港".as_bytes());
        }
        desktop.wait_for(&["clipboard", "usage"], |v| {
            v["count"] == 0 && v["bytes"] == 0
        });
    }
}

#[test]
fn private_xwayland_lock_stops_large_exports_and_ignores_background_owners() {
    let mut desktop = Desktop::start();
    let bytes = vec![77; 256 * 1024];
    desktop.focus("1");
    desktop.client.copy("image/png", &bytes, None);
    for _ in 0..3 {
        desktop.client.roundtrip(|| {});
    }
    desktop.wait_for(&["clipboard"], |v| v[0]["id"].is_number());
    desktop.focus("2");
    let selection = desktop.atom("CLIPBOARD");
    let target = desktop.atom("image/png");
    let property = desktop.atom("_PICKLEDE_TEST");
    desktop
        .x
        .convert_selection(
            desktop.window,
            selection,
            target,
            property,
            x11rb::CURRENT_TIME,
        )
        .unwrap();
    desktop.x.flush().unwrap();
    let deadline = Instant::now() + TIMEOUT;
    loop {
        assert!(Instant::now() < deadline);
        if let Some(Event::SelectionNotify(e)) = desktop.x.poll_for_event().unwrap()
            && e.target == target
        {
            assert_eq!(e.property, property);
            break;
        }
        thread::sleep(Duration::from_millis(1));
    }
    let read = |delete| {
        desktop
            .x
            .get_property(delete, desktop.window, property, AtomEnum::ANY, 0, 65536)
            .unwrap()
            .reply()
            .unwrap()
    };
    assert_eq!(read(false).type_, desktop.atom("INCR"));
    desktop.lock();
    assert!(read(true).value.is_empty());
    assert_eq!(desktop.paste("TARGETS"), None);
    assert_eq!(desktop.paste("image/png"), None);
    assert!(
        !ctl(desktop.dir.path(), &["clipboard"])
            .status()
            .unwrap()
            .success()
    );
    desktop
        .x
        .set_selection_owner(desktop.window, selection, x11rb::CURRENT_TIME)
        .unwrap()
        .check()
        .unwrap();
    desktop.client.roundtrip(|| {});
    desktop.unlock();
    desktop.focus("2");
    assert_ne!(
        desktop
            .x
            .get_selection_owner(selection)
            .unwrap()
            .reply()
            .unwrap()
            .owner,
        desktop.window
    );
    assert!(desktop.paste("image/png").as_ref() == Some(&bytes));
    assert!(desktop.paste_wayland("image/png") == bytes);
    desktop.wait_for(&["clipboard", "usage"], |v| v["count"] == 1);
}

#[test]
fn private_xwayland_lock_cancels_an_unfinished_import() {
    let mut desktop = Desktop::start();
    desktop.focus("2");
    let request = desktop.request_copy(desktop.atom("UTF8_STRING"));
    desktop.lock();
    assert!(
        desktop
            .x
            .get_window_attributes(request.requestor)
            .unwrap()
            .reply()
            .is_err()
    );
    desktop.unlock();
    desktop.notify(request);
    assert_eq!(desktop.control(&["clipboard"]), b"[]\n");
    desktop.focus("2");
    desktop.copy_x11("UTF8_STRING", b"after unlock", None);
    assert_eq!(desktop.paste_wayland("text/plain"), b"after unlock");
}

#[test]
fn private_xwayland_releases_stalled_pastes_when_requestors_disappear() {
    let mut desktop = Desktop::start();
    desktop.policy(0, false);
    desktop.focus("1");
    desktop.client.hold_copy_writers();
    desktop.client.copy("text/plain", b"live paste", None);
    desktop.client.roundtrip(|| {});
    desktop.focus("2");
    let selection = desktop.atom("CLIPBOARD");
    let target = desktop.atom("UTF8_STRING");
    let property = desktop.atom("_PICKLEDE_TEST");
    let mut windows = Vec::new();
    for _ in 0..4 {
        let window = desktop.x.generate_id().unwrap();
        desktop
            .x
            .create_window(
                0,
                window,
                desktop.window,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                0,
                &CreateWindowAux::new(),
            )
            .unwrap();
        desktop
            .x
            .convert_selection(window, selection, target, property, x11rb::CURRENT_TIME)
            .unwrap();
        windows.push(window);
    }
    desktop.x.flush().unwrap();
    let mut writers = Vec::new();
    let deadline = Instant::now() + TIMEOUT;
    loop {
        desktop.client.roundtrip(|| {});
        writers.extend(desktop.client.take_copy_writers());
        if writers.len() == windows.len() {
            break;
        }
        assert!(Instant::now() < deadline, "missing Wayland copy request");
        desktop.client.hold_copy_writers();
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        desktop.paste("UTF8_STRING"),
        None,
        "fifth transfer accepted"
    );
    for window in windows {
        desktop.x.destroy_window(window).unwrap();
    }
    desktop.x.flush().unwrap();
    let deadline = Instant::now() + Duration::from_secs(1);
    for writer in &writers {
        let mut fds = [PollFd::new(writer, PollFlags::empty())];
        let wait = Timespec::try_from(deadline.saturating_duration_since(Instant::now())).unwrap();
        assert_eq!(
            poll(&mut fds, Some(&wait)).unwrap(),
            1,
            "paste still waiting after window destruction"
        );
        assert!(fds[0].revents().intersects(PollFlags::HUP | PollFlags::ERR));
    }
    assert_eq!(desktop.paste("UTF8_STRING").unwrap(), b"live paste");
    desktop.wait_for(&["clipboard", "usage"], |v| v["count"] == 0);
}

#[test]
fn private_xwayland_cancels_a_stalled_paste_on_focus_loss() {
    let mut desktop = Desktop::start();
    desktop.policy(0, false);
    desktop.focus("1");
    desktop.client.hold_copy_writers();
    desktop.client.copy("text/plain", b"partial", None);
    desktop.client.roundtrip(|| {});
    desktop.focus("2");
    desktop
        .x
        .convert_selection(
            desktop.window,
            desktop.atom("CLIPBOARD"),
            desktop.atom("UTF8_STRING"),
            desktop.atom("_PICKLEDE_TEST"),
            x11rb::CURRENT_TIME,
        )
        .unwrap();
    desktop.x.flush().unwrap();
    let deadline = Instant::now() + TIMEOUT;
    let writer = loop {
        desktop.client.roundtrip(|| {});
        if let Some(writer) = desktop.client.take_copy_writers().pop() {
            break writer;
        }
        assert!(Instant::now() < deadline);
        desktop.client.hold_copy_writers();
        thread::sleep(Duration::from_millis(1));
    };
    desktop.focus("1");
    let mut fds = [PollFd::new(&writer, PollFlags::empty())];
    let wait = Timespec::try_from(Duration::from_secs(1)).unwrap();
    assert_eq!(poll(&mut fds, Some(&wait)).unwrap(), 1);
    assert!(fds[0].revents().intersects(PollFlags::HUP | PollFlags::ERR));
    assert_eq!(desktop.paste("UTF8_STRING"), None);
}

//! Browser-style X11 selections read through a real Wayland data device.
use super::*;

fn claim(desktop: &Desktop) {
    desktop
        .x
        .set_selection_owner(
            desktop.window,
            desktop.atom("CLIPBOARD"),
            x11rb::CURRENT_TIME,
        )
        .unwrap()
        .check()
        .unwrap();
}

fn next_target(desktop: &Desktop, offered: &[Atom]) -> SelectionRequestEvent {
    let clipboard = desktop.atom("CLIPBOARD");
    let targets = desktop.atom("TARGETS");
    let deadline = Instant::now() + TIMEOUT;
    loop {
        assert!(Instant::now() < deadline, "missing X11 conversion request");
        match desktop.x.poll_for_event().unwrap() {
            // Both Smithay and the clipboard bridge can ask for TARGETS.
            Some(Event::SelectionRequest(e)) if e.selection == clipboard => {
                if e.target != targets {
                    assert!(offered.contains(&e.target), "requested unadvertised target");
                    return e;
                }
                let atoms = [&[targets][..], offered].concat();
                desktop
                    .x
                    .change_property32(
                        PropMode::REPLACE,
                        e.requestor,
                        e.property,
                        AtomEnum::ATOM,
                        &atoms,
                    )
                    .unwrap();
                desktop.notify(e);
            }
            None => thread::sleep(Duration::from_millis(1)),
            _ => {}
        }
    }
}

fn deliver(desktop: &Desktop, e: SelectionRequestEvent, bytes: &[u8]) {
    desktop
        .x
        .change_property8(PropMode::REPLACE, e.requestor, e.property, e.target, bytes)
        .unwrap();
    desktop.notify(e);
}

fn wait_for_completion(desktop: &Desktop, requestor: Window) {
    let deadline = Instant::now() + TIMEOUT;
    while desktop
        .x
        .get_window_attributes(requestor)
        .unwrap()
        .reply()
        .is_ok()
    {
        assert!(
            Instant::now() < deadline,
            "selection request still in progress"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn private_xwayland_browser_text_and_image_share_one_selection() {
    let mut desktop = Desktop::start();
    let png = desktop.atom("image/png");
    let text = desktop.atom("UTF8_STRING");
    let formats = [png, desktop.atom("text/html"), text];
    let link = "https://example.invalid/測試?q=abc".as_bytes();
    let image = b"\x89PNG\r\n\x1a\nimage data";
    for history in [true, false] {
        if !history {
            desktop.policy(0, false);
        }
        desktop.focus("2");
        claim(&desktop);
        let first = next_target(&desktop, &formats);
        assert_eq!(first.target, text);
        // The owner obtained permission while focused. Only the destination changes.
        desktop.focus("1");
        deliver(&desktop, first, link);
        let second = next_target(&desktop, &formats);
        assert_eq!(second.target, png);
        // A slow binary transfer must not delay the first paste.
        assert_eq!(desktop.paste_wayland("text/plain"), link);
        // Queue another receive on the original offer. Flush after the new image arrives.
        let mut buffered = desktop.client.receive("text/plain", false);
        deliver(&desktop, second, image);
        wait_for_completion(&desktop, second.requestor);
        desktop.client.roundtrip(|| {});
        let mut bytes = Vec::new();
        buffered.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, link);
        assert_eq!(desktop.paste_wayland("text/plain;charset=utf-8"), link);
        assert_eq!(desktop.paste_wayland("image/png"), image);
        assert_eq!(desktop.paste_wayland("text/plain"), link);
        let usage = desktop.wait_for(&["clipboard", "usage"], |v| {
            v["count"] == usize::from(history)
        });
        assert_eq!(usage["bytes"], if history { link.len() } else { 0 });
    }
    desktop.focus("2");
    desktop.copy_x11("UTF8_STRING", b"replacement", None);
    assert_eq!(desktop.paste_wayland("text/plain"), b"replacement");
    assert!(desktop.paste_wayland("image/png").is_empty());
    assert_eq!(desktop.control(&["clipboard"]), b"[]\n");
}

#[test]
fn private_xwayland_browser_retries_refused_empty_or_invalid_utf8() {
    let mut desktop = Desktop::start();
    let formats = [desktop.atom("UTF8_STRING"), desktop.atom("text/plain")];
    for (attempt, bad) in [None, Some(&b""[..]), Some(&b"\xff"[..])]
        .into_iter()
        .enumerate()
    {
        desktop.focus("2");
        claim(&desktop);
        let mut first = next_target(&desktop, &formats);
        assert_eq!(first.target, formats[0]);
        if let Some(bytes) = bad {
            deliver(&desktop, first, bytes);
        } else {
            first.property = x11rb::NONE;
            desktop.notify(first);
        }
        let retry = next_target(&desktop, &formats);
        assert_eq!(retry.target, formats[1]);
        let payload = format!("copied link {attempt}");
        deliver(&desktop, retry, payload.as_bytes());
        wait_for_completion(&desktop, retry.requestor);
        assert_eq!(desktop.paste_wayland("text/plain"), payload.as_bytes());
    }
    desktop.wait_for(&["clipboard", "usage"], |v| v["count"] == 3);
}

#[test]
fn private_xwayland_browser_invalid_incremental_header_never_reuses_the_property() {
    let mut desktop = Desktop::start();
    desktop.focus("2");
    let formats = [desktop.atom("UTF8_STRING"), desktop.atom("text/plain")];
    for header in [&[u32::MAX][..], &[1, 2][..]] {
        claim(&desktop);
        let request = next_target(&desktop, &formats);
        desktop
            .x
            .change_property32(
                PropMode::REPLACE,
                request.requestor,
                request.property,
                desktop.atom("INCR"),
                header,
            )
            .unwrap();
        desktop.notify(request);
        wait_for_completion(&desktop, request.requestor);
        while let Some(event) = desktop.x.poll_for_event().unwrap() {
            if let Event::SelectionRequest(e) = event {
                assert_ne!(
                    e.requestor, request.requestor,
                    "reused a streaming property"
                );
            }
        }
    }
    desktop.copy_x11("UTF8_STRING", b"fresh selection", None);
    assert_eq!(desktop.paste_wayland("text/plain"), b"fresh selection");
}

#[test]
fn private_xwayland_browser_uri_list_pastes_as_plain_utf8_without_history() {
    let mut desktop = Desktop::start();
    desktop.policy(0, false);
    desktop.focus("2");
    desktop.copy_x11(
        "text/uri-list",
        b"# link\r\n\r\nhttps://example.invalid/p?q=1#section\r\n",
        None,
    );
    assert_eq!(
        desktop.paste_wayland("text/plain"),
        b"https://example.invalid/p?q=1#section"
    );
    assert_eq!(desktop.control(&["clipboard"]), b"[]\n");
}

#[test]
fn private_xwayland_browser_background_copy_cannot_replace_a_wayland_selection() {
    let mut desktop = Desktop::start();
    desktop.focus("1");
    desktop.client.copy("text/plain", b"foreground", None);
    desktop.client.roundtrip(|| {});
    desktop.client.roundtrip(|| {});
    desktop.wait_for(&["clipboard"], |v| v[0]["preview"] == "foreground");
    claim(&desktop);
    assert_eq!(desktop.paste_wayland("text/plain"), b"foreground");
    desktop.focus("2");
    let deadline = Instant::now() + TIMEOUT;
    let clipboard = desktop.atom("CLIPBOARD");
    while desktop
        .x
        .get_selection_owner(clipboard)
        .unwrap()
        .reply()
        .unwrap()
        .owner
        == desktop.window
    {
        assert!(
            Instant::now() < deadline,
            "background owner retained the selection"
        );
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(desktop.paste("UTF8_STRING").unwrap(), b"foreground");
}

#[test]
fn private_xwayland_browser_lock_cancels_the_pending_image() {
    let mut desktop = Desktop::start();
    desktop.focus("2");
    let formats = [desktop.atom("UTF8_STRING"), desktop.atom("image/png")];
    claim(&desktop);
    let first = next_target(&desktop, &formats);
    assert_eq!(first.target, formats[0]);
    deliver(&desktop, first, b"initial text");
    let pending = next_target(&desktop, &formats);
    assert_eq!(pending.target, formats[1]);
    desktop.lock();
    assert!(
        desktop
            .x
            .get_window_attributes(pending.requestor)
            .unwrap()
            .reply()
            .is_err()
    );
    desktop.notify(pending);
    desktop.unlock();
    desktop.focus("2");
    desktop.copy_x11("UTF8_STRING", b"after lock", None);
    assert_eq!(desktop.paste_wayland("text/plain"), b"after lock");
    assert!(desktop.paste_wayland("image/png").is_empty());
}

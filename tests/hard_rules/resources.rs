use super::{Display, ServerState};

// Keep the expected budgets independent of the implementation constants.
#[test]
fn ac02_excessive_requests_cannot_raise_clipboard_history_above_16_mib() {
    let display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.clipboard.set_policy(Some(u8::MAX), false);
    for i in 0..6 {
        state.copy_screenshot(vec![i; 4 * 1024 * 1024]);
    }
    let usage: serde_json::Value = serde_json::from_str(&state.clipboard.usage()).unwrap();
    assert_eq!(usage["limit_bytes"], 16 * 1024 * 1024);
    assert_eq!(usage["bytes"], 16 * 1024 * 1024);
    assert_eq!(usage["count"], 4);
    state.copy_screenshot(vec![42; 4 * 1024 * 1024 + 1]);
    assert_eq!(state.clipboard.usage(), usage.to_string());
}

#[test]
fn ac05_repeated_settings_recall_reuses_the_window_and_leaves_no_helpers() {
    use super::{Window, roundtrip};
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut settings = Window::new(&mut display, &mut state);
    settings.role.set_app_id("org.picklede.Preferences".into());
    settings.role.set_title("PickleDE Settings".into());
    settings.paint(&mut display, &mut state, 0xff123456, 0);
    for i in 0..100 {
        state.command(&format!("workspace {}", i % 9 + 2)).unwrap();
        state.command("preferences").unwrap();
        assert_eq!(state.desktop.current().focus, Some(1));
        assert_eq!(state.windows.len(), 1);
        assert!(state.children.is_empty());
    }
    settings.surface.attach(None, 0, 0);
    settings.surface.commit();
    roundtrip(&mut settings.client, &mut display, &mut state);
    assert!(state.windows.is_empty());
    assert!(state.placement.members.is_empty());
    assert!(state.placement.groups.is_empty());
    assert!(state.children.is_empty());
}

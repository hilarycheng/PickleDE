use super::*;
use slint::platform::{
    Clipboard, Key, Platform, WindowAdapter, WindowEvent,
    software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
};
use slint::{Model, PhysicalSize};

struct Screen {
    window: Rc<MinimalSoftwareWindow>,
    clipboard: Rc<RefCell<String>>,
}
impl Platform for Screen {
    fn create_window_adapter(
        &self,
    ) -> std::result::Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
    fn set_clipboard_text(&self, s: &str, clipboard: Clipboard) {
        if matches!(clipboard, Clipboard::DefaultClipboard) {
            self.clipboard.replace(s.to_owned());
        }
    }
    fn clipboard_text(&self, _: Clipboard) -> Option<String> {
        Some(self.clipboard.borrow().clone())
    }
}

#[test]
fn document_keys_and_field_paste_never_edit_the_file() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let clipboard = Rc::new(RefCell::new(String::new()));
    slint::platform::set_platform(Box::new(Screen {
        window: window.clone(),
        clipboard: clipboard.clone(),
    }))
    .unwrap();
    let ui = Viewer::new().unwrap();
    ui.show().unwrap();
    window.set_size(PhysicalSize::new(1100, 748));
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("sample");
    let original = "abcdef\n123456\nXYZ";
    fs::write(&file, original).unwrap();
    ui.set_left_path(path_text(&file));
    let mut page = Page::new();
    page.action(&ui, "open").unwrap();
    let page = Rc::new(RefCell::new(page));
    let weak = ui.as_weak();
    let mouse = page.clone();
    ui.on_point(move |y, x, right, drag| {
        mouse.borrow_mut().point(&weak.unwrap(), y, x, right, drag);
    });
    let weak = ui.as_weak();
    let inspect = page.clone();
    features::callbacks(&ui, &page);
    ui.on_act(move |key| {
        let ui = weak.unwrap();
        page.borrow_mut().action(&ui, key.as_str()).unwrap();
        ui.invoke_focus_page();
    });
    ui.invoke_focus_page();
    let press = |s: &str, ctrl: bool| {
        if ctrl {
            ui.window().dispatch_event(WindowEvent::KeyPressed {
                text: Key::Control.into(),
            });
        }
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: s.into() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: s.into() });
        if ctrl {
            ui.window().dispatch_event(WindowEvent::KeyReleased {
                text: Key::Control.into(),
            });
        }
    };
    let key = |s: &str| press(s, false);
    assert!(ui.get_wrap_lines());
    assert_eq!(ui.get_rows().row_data(0).unwrap().caret, 0);
    key("l");
    key("v");
    key("l");
    assert_eq!(ui.get_rows().row_data(0).unwrap().caret, 2);
    key("y");
    assert_eq!(&*clipboard.borrow(), "bc");
    key("h");
    press("v", true);
    key("j");
    key("l");
    assert_eq!(ui.get_needle().as_str(), "");
    let row = ui.get_rows().row_data(1).unwrap();
    assert_eq!((row.begin, row.finish, row.caret), (1, 3, 2));
    press("c", true);
    assert_eq!(&*clipboard.borrow(), "bc\n23");
    key("V");
    key("k");
    key("y");
    assert_eq!(&*clipboard.borrow(), "abcdef\n123456\n");
    clipboard.replace("XYZ".to_owned());
    key("p");
    assert_eq!(ui.get_needle().as_str(), "XYZ");
    press("a", true);
    clipboard.replace("abc".to_owned());
    press("v", true);
    assert_eq!(ui.get_needle().as_str(), "abc");
    ui.invoke_focus_page();
    key(":");
    clipboard.replace("5".to_owned());
    press("v", true);
    assert_eq!(ui.get_jump().as_str(), "5");
    ui.invoke_focus_page();
    clipboard.replace("7".to_owned());
    key("p");
    assert_eq!(ui.get_jump().as_str(), "7");
    assert_eq!(ui.get_needle().as_str(), "abc");
    ui.invoke_focus_page();
    let right = tmp.path().join("other");
    fs::write(&right, "uvwxyz\n654321").unwrap();
    ui.set_right_path(path_text(&right));
    ui.set_mode(3);
    ui.invoke_act("open".into());
    ui.invoke_point(0, 1, true, false);
    ui.invoke_point(0, 3, true, true);
    assert!(ui.get_rows().row_data(0).unwrap().right);
    key("y");
    assert_eq!(&*clipboard.borrow(), "vwx");
    ui.invoke_point(0, 0, false, false);
    ui.invoke_point(1, 1, false, true);
    press("c", true);
    assert_eq!(&*clipboard.borrow(), "abcdef\n12");
    let third = tmp.path().join("third");
    fs::write(&third, "abcdef\nZZZ\nXYZ").unwrap();
    let originals = [&file, &right, &third].map(|p| {
        (
            fs::read(p).unwrap(),
            p.metadata().unwrap().modified().unwrap(),
        )
    });
    ui.set_triple(true);
    ui.set_third_path(path_text(&third));
    ui.invoke_act("open".into());
    assert_eq!(ui.get_rows().row_data(1).unwrap().c.as_str(), "ZZZ");
    assert!(ui.get_rows().row_data(0).unwrap().marks.row_count() > 0);
    ui.invoke_third_point(1, 0, false);
    ui.invoke_third_point(1, 2, true);
    assert!(ui.get_status().contains("Ln 2  Col 3"));
    assert!(
        ui.get_status()
            .contains("Selected 3 chars · 1 lines · 3 bytes")
    );
    key("y");
    assert_eq!(&*clipboard.borrow(), "ZZZ");
    ui.set_synced(false);
    ui.invoke_act("pane2".into());
    ui.invoke_act("wheel-down".into());
    assert_eq!(inspect.borrow().top, [0, 0, 1]);
    ui.set_synced(true);
    ui.invoke_act("sync".into());
    assert_eq!(inspect.borrow().top, [1; 3]);
    ui.set_changes_only(true);
    ui.invoke_act("changes".into());
    ui.invoke_tab(-1);
    assert!(!ui.get_changes_only());
    ui.set_left_path(path_text(&file));
    ui.invoke_act("open".into());
    let before = ui.get_columns();
    ui.set_zoom(19);
    assert!(ui.get_columns() < before);
    ui.set_needle("XYZ".into());
    ui.invoke_act("all".into());
    for _ in 0..200 {
        inspect.borrow_mut().tick(&ui).unwrap();
        if !ui.get_busy() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(inspect.borrow().results, [14]);
    ui.invoke_result(0);
    assert_eq!(inspect.borrow().at, 14);
    let long = tmp.path().join("long");
    let line = format!("{}END", "中a".repeat(200));
    fs::write(&long, &line).unwrap();
    ui.set_mode(3);
    ui.set_left_path(path_text(&long));
    ui.set_right_path(path_text(&long));
    ui.set_wrap_lines(false);
    ui.invoke_act("open".into());
    for _ in 0..160 {
        if inspect.borrow().pan >= 520 {
            break;
        }
        ui.invoke_act("right".into());
    }
    assert!(ui.get_rows().row_data(0).unwrap().a.ends_with("END"));
    assert!(inspect.borrow().pan >= 520);
    assert!(inspect.borrow().visible[0][0].as_ref().unwrap().cells[0].start > 680);
    ui.invoke_act("left".into());
    assert_eq!(fs::read_to_string(&long).unwrap(), line);
    ui.set_changes_only(true);
    ui.invoke_act("changes".into());
    assert!(inspect.borrow().visible.is_empty());
    ui.invoke_tab(0);
    assert!(ui.get_changes_only() && ui.get_triple());
    assert_eq!(ui.get_third_path(), path_text(&third));
    for (p, (data, modified)) in [&file, &right, &third].into_iter().zip(originals) {
        assert_eq!(fs::read(p).unwrap(), data);
        assert_eq!(p.metadata().unwrap().modified().unwrap(), modified);
    }
    assert_eq!(fs::read_to_string(&right).unwrap(), "uvwxyz\n654321");
    assert_eq!(fs::read_to_string(file).unwrap(), original);
    ui.hide().unwrap();
}

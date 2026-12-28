//! Open only for Print. Close the picker before starting the capture delay.
use anyhow::{Result, ensure};
use gtk::{gio, glib, prelude::*};
use std::{cell::Cell, rc::Rc};

pub fn run() -> Result<()> {
    let app = gtk::Application::builder()
        .application_id(crate::ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let choice = Rc::new(Cell::new(None));
    let result = choice.clone();
    app.connect_activate(move |app| {
        crate::picker::apply_style();
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 16);
        panel.set_margin_top(25);
        panel.set_margin_bottom(25);
        panel.set_margin_start(28);
        panel.set_margin_end(28);
        panel.set_valign(gtk::Align::Center);
        let win = gtk::ApplicationWindow::builder()
            .application(app)
            .title("Screenshot")
            .decorated(false)
            .child(&panel)
            .build();
        win.add_css_class("launcher");
        win.add_css_class("capture");
        let title = gtk::Label::new(Some("Screenshot"));
        title.add_css_class("heading");
        panel.append(&title);
        let modes = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        modes.set_homogeneous(true);
        let first = gtk::ToggleButton::new();
        let selected = Rc::new(Cell::new("screen"));
        for (idx, (key, label, icon)) in [
            ("screen", "Full screen", "video-display-symbolic"),
            ("region", "Select area", "edit-select-all-symbolic"),
            ("active", "Active window", "focus-windows-symbolic"),
        ]
        .into_iter()
        .enumerate()
        {
            let button = if idx == 0 {
                first.clone()
            } else {
                let b = gtk::ToggleButton::new();
                b.set_group(Some(&first));
                b
            };
            let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
            let img = gtk::Image::from_icon_name(icon);
            img.set_pixel_size(28);
            column.append(&img);
            column.append(&gtk::Label::new(Some(label)));
            button.set_child(Some(&column));
            button.set_widget_name(key);
            let selected = selected.clone();
            button.connect_toggled(move |b| {
                if b.is_active() {
                    selected.set(key)
                }
            });
            modes.append(&button);
        }
        first.set_active(true);
        panel.append(&modes);
        let delay = gtk::DropDown::from_strings(&["None", "3 seconds", "5 seconds", "10 seconds"]);
        let output = gtk::DropDown::from_strings(&["Save to file", "Copy to clipboard"]);
        for (title, widget) in [("Delay", &delay), ("Destination", &output)] {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            let label = gtk::Label::new(Some(title));
            label.set_hexpand(true);
            label.set_halign(gtk::Align::Start);
            row.append(&label);
            row.append(widget);
            panel.append(&row);
        }
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        actions.set_homogeneous(true);
        let cancel = gtk::Button::with_label("Cancel");
        let take = gtk::Button::with_label("Capture");
        take.add_css_class("take");
        actions.append(&cancel);
        actions.append(&take);
        panel.append(&actions);
        win.set_default_widget(Some(&take));
        let weak = win.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                w.close()
            }
        });
        let result = result.clone();
        let weak = win.downgrade();
        take.connect_clicked(move |_| {
            result.set(Some((
                selected.get(),
                ["0", "3", "5", "10"][delay.selected() as usize],
                if output.selected() == 0 {
                    "file"
                } else {
                    "copy"
                },
            )));
            if let Some(w) = weak.upgrade() {
                w.close()
            }
        });
        let keys = gtk::EventControllerKey::new();
        let weak = win.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk::gdk::Key::Escape {
                if let Some(w) = weak.upgrade() {
                    w.close()
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        win.add_controller(keys);
        win.present();
        take.grab_focus();
    });
    ensure!(
        app.run_with_args(&["picklede-launcher"]) == glib::ExitCode::SUCCESS,
        "Screenshot picker failed"
    );
    if let Some((mode, delay, output)) = choice.get() {
        use std::os::unix::process::CommandExt;
        let tools = std::env::current_exe()?.with_file_name("picklede-tools");
        return Err(std::process::Command::new(tools)
            .args(["capture", mode, delay, output])
            .exec()
            .into());
    }
    Ok(())
}

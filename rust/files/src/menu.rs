//! Shared toolbar and context actions. File handlers are selected through GIO.
use super::*;
use changes::problem;

impl Browser {
    pub fn menu(self: &Rc<Self>, bar: &gtk::Box) {
        use Action::*;
        let menu = gio::Menu::new();
        let actions = gio::SimpleActionGroup::new();
        let sections: &[&[(&str, &str, Action)]] = &[
            &[
                ("open", "Open", Open),
                ("with", "Open With…", OpenWith),
                ("compare", "Compare in Pickle Text Viewer", Compare),
                ("preview", "Preview Image", Preview),
            ],
            &[
                ("create", "New Folder…", Create),
                ("cut", "Cut", CutFiles),
                ("copy", "Copy", CopyFiles),
                ("paste", "Paste", Paste),
                ("path", "Copy Path", CopyPath),
                ("rename", "Rename…", Rename),
                ("trash", "Move to Trash…", Trash),
                ("delete", "Delete Permanently…", Delete),
            ],
            &[
                ("compress", "Compress…", Compress),
                ("extract", "Extract to New Folder…", Extract),
            ],
            &[
                ("terminal", "Open Terminal Here", Terminal),
                ("info", "Properties", Properties),
                ("restore", "Restore from Trash…", Restore),
            ],
        ];
        for entries in sections {
            let group = gio::Menu::new();
            for &(id, label, command) in *entries {
                let action = gio::SimpleAction::new(id, None);
                let weak = Rc::downgrade(self);
                action.connect_activate(move |_, _| {
                    if let Some(owner) = weak.upgrade()
                        && let Some(p) = owner.pane()
                    {
                        p.perform(command);
                    }
                });
                actions.add_action(&action);
                group.append(Some(label), Some(&format!("files.{id}")));
            }
            menu.append_section(None, &group);
        }
        // Narrow panes may hide secondary headings and navigation buttons.
        let view = gio::Menu::new();
        for (id, label, command) in [
            ("name", "Sort by Name", Order(Sort::Name)),
            ("size", "Sort by Size", Order(Sort::Size)),
            ("type", "Sort by Type", Order(Sort::Type)),
            ("modified", "Sort by Modified", Order(Sort::Modified)),
            ("split", "Dual Pane    F3", Split),
            ("switch-pane", "Switch Panes    F6", Switch),
            ("details", "Details", Details),
            ("icons", "Icons", Icons),
            ("hidden", "Show or Hide Hidden Files", Hidden),
            ("back", "Back", Back),
            ("forward", "Forward", Forward),
            ("up", "Parent Folder", Up),
            ("refresh", "Refresh", Refresh),
            ("find", "Search", Search),
        ] {
            let action = gio::SimpleAction::new(id, None);
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, _| {
                if let Some(owner) = weak.upgrade()
                    && let Some(p) = owner.pane()
                {
                    p.perform(command);
                }
            });
            actions.add_action(&action);
            view.append(Some(label), Some(&format!("files.{id}")));
        }
        let clear = gio::SimpleAction::new("clear-thumbnails", None);
        let weak = Rc::downgrade(self);
        clear.connect_activate(move |_, _| {
            if let Some(owner) = weak.upgrade() {
                owner.clear_thumbnails();
            }
        });
        actions.add_action(&clear);
        view.append(
            Some("Clear Thumbnail Cache"),
            Some("files.clear-thumbnails"),
        );
        menu.insert_submenu(1, Some("View and Navigation"), &view);
        self.window.insert_action_group("files", Some(&actions));
        let more = &self.actions;
        more.set_menu_model(Some(&menu));
        more.update_property(&[gtk::accessible::Property::Label("File actions")]);
        bar.append(more);
        self.menu_model.append_section(None, &menu);
    }
}

impl Pane {
    pub fn context(self: &Rc<Self>) {
        let right = gtk::GestureClick::new();
        right.set_button(3);
        right.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        right.connect_pressed(move |gesture, _, x, y| {
            let Some(pane) = weak.upgrade() else { return };
            pane.activate();
            if !pane.ready() {
                return;
            }
            let mut current = pane.scroll.pick(x, y, gtk::PickFlags::DEFAULT);
            let mut pos = None;
            while let Some(widget) = current {
                if widget.has_css_class("tile") || widget.has_css_class("file") {
                    pos = widget
                        .widget_name()
                        .strip_prefix("entry-")
                        .and_then(|s| s.parse().ok());
                    break;
                }
                current = widget.parent();
            }
            match pos {
                Some(i) if !pane.selection.is_selected(i) => {
                    pane.selection.select_item(i, true);
                }
                None => {
                    pane.selection.unselect_all();
                }
                _ => {}
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
            pane.popup(x as i32, y as i32);
        });
        self.scroll.add_controller(right);
    }

    pub fn popup(&self, x: i32, y: i32) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let pop = gtk::PopoverMenu::from_model(Some(&owner.menu_model));
        pop.set_has_arrow(false);
        pop.set_parent(&self.scroll);
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x, y, 1, 1)));
        // GTK closes a popover before resolving its action against the parent.
        pop.connect_closed(|m| {
            let popover = m.clone();
            glib::idle_add_local_once(move || popover.unparent());
        });
        pop.popup();
    }

    pub fn copy_path(&self) {
        let selected = self.selected();
        let value = if selected.is_empty() {
            self.folder.borrow().parse_name().to_string()
        } else {
            selected
                .iter()
                .map(|r| r.file.parse_name().to_string())
                .collect::<Vec<_>>()
                .join("\n")
        };
        if value.len() > 1 << 20 {
            self.message("The list of paths exceeds 1 MiB.");
            return;
        }
        self.root.clipboard().set_text(&value);
        self.message("Path copied");
    }

    pub fn terminal(&self) {
        use std::os::unix::fs::PermissionsExt;
        let Some(folder) = self.folder.borrow().path() else {
            self.message("Choose a local folder to start a terminal.");
            return;
        };
        let local = glib::home_dir().join(".local/bin/ptyra");
        if !local
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            && !["ptyra", "alacritty"]
                .iter()
                .any(|cmd| glib::find_program_in_path(cmd).is_some())
        {
            self.message("No terminal available. Install Ptyra or Alacritty.");
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            self.message("Cannot locate the terminal launcher.");
            return;
        };
        let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::STDOUT_SILENCE);
        launcher.set_cwd(folder);
        if let Err(e) = launcher.spawn(&[exe.with_file_name("picklede-terminal").as_os_str()]) {
            self.message(&format!("Could not start a terminal. {e}"));
        }
    }

    pub fn compare(&self) {
        let rows = self.selected();
        let [a, b] = rows.as_slice() else {
            self.message("Select two local files or two folders.");
            return;
        };
        if !((a.regular && b.regular) || (a.folder && b.folder)) {
            self.message("Choose two files or two folders of the same type.");
            return;
        }
        let (Some(left), Some(right)) = (a.file.path(), b.file.path()) else {
            self.message("Compare requires local paths.");
            return;
        };
        if let Err(err) = launch(
            "picklede-viewer",
            &["--".as_ref(), left.as_os_str(), right.as_os_str()],
        ) {
            self.message(&format!("Cannot start Pickle Text Viewer. {err}"));
        }
    }

    pub fn open_with(&self) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let rows = self.selected();
        let [row] = rows.as_slice() else {
            self.message("Select one document.");
            return;
        };
        if !row.regular {
            self.message("Select a regular file for Open With.");
            return;
        }
        let file = row.file.clone();
        glib::spawn_future_local(async move {
            let info = file
                .query_info_future(
                    "standard::content-type",
                    gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                    catalog::LOW,
                )
                .await;
            let kind = match info {
                Ok(info) => info
                    .content_type()
                    .unwrap_or_else(|| "application/octet-stream".into()),
                Err(e) => {
                    problem(&owner, "Cannot read the file type", e.message());
                    return;
                }
            };
            let mut apps = gio::AppInfo::all_for_type(&kind);
            apps.retain(|app| {
                app.should_show() && app.id().as_deref() != Some("org.picklede.Files.desktop")
            });
            let local = file.path();
            if apps.is_empty() && local.is_none() {
                problem(
                    &owner,
                    "No compatible application",
                    &format!("Install an application that supports {kind}, then try again."),
                );
                return;
            }
            let (window, layout) = dialog(&owner, "Open With");
            layout.append(&field("File", &file.parse_name()));
            layout.append(&field("Type", &kind));
            if let Some(path) = local {
                let button = gtk::Button::with_label("Pickle Text Viewer");
                let weak = window.downgrade();
                let parent = Rc::downgrade(&owner);
                button.connect_clicked(move |_| {
                    if let Some(win) = weak.upgrade() {
                        win.close();
                    }
                    if let Err(err) = launch("picklede-viewer", &["--".as_ref(), path.as_os_str()])
                        && let Some(owner) = parent.upgrade()
                    {
                        problem(&owner, "Cannot start Pickle Text Viewer", &err);
                    }
                });
                layout.append(&button);
            }
            for app in apps {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 9);
                if let Some(icon) = app.icon() {
                    row.append(&gtk::Image::from_gicon(&icon));
                }
                row.append(&gtk::Label::new(Some(&app.display_name())));
                let choice = gtk::Button::builder().child(&row).build();
                let source = file.clone();
                let parent = Rc::downgrade(&owner);
                let weak = window.downgrade();
                choice.connect_clicked(move |_| {
                    if let Some(win) = weak.upgrade() {
                        win.close();
                    }
                    let source = source.clone();
                    let app = app.clone();
                    let parent = parent.clone();
                    glib::spawn_future_local(async move {
                        if let Err(e) = open_document(&source, Some(&app)).await
                            && let Some(owner) = parent.upgrade()
                        {
                            problem(&owner, "Could not start the application", e.message());
                        }
                    });
                });
                layout.append(&choice);
            }
            layout.append(&field(
                "Default",
                "This choice applies only once. Use Settings → Default Apps for a lasting change.",
            ));
            window.present();
        });
    }

    pub fn properties(&self) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let rows = self.selected();
        if rows.len() > 1 {
            let bytes = rows
                .iter()
                .filter(|r| r.regular)
                .fold(0u64, |n, r| n.saturating_add(r.bytes));
            let dirs = rows.iter().filter(|r| r.folder).count();
            problem(
                &owner,
                "Selection properties",
                &format!(
                    "{} selected, including {} folders\n{} in regular files. Folder contents are excluded.",
                    rows.len(),
                    dirs,
                    glib::format_size(bytes)
                ),
            );
            return;
        }
        let file = rows
            .first()
            .map(|r| r.file.clone())
            .unwrap_or_else(|| self.folder.borrow().clone());
        glib::spawn_future_local(async move {
            let attrs = "standard::display-name,standard::size,standard::content-type,standard::type,owner::user,unix::mode,time::modified,access::can-write";
            let info = match file
                .query_info_future(
                    attrs,
                    gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                    catalog::LOW,
                )
                .await
            {
                Ok(info) => info,
                Err(e) => {
                    problem(&owner, "Could not read properties", e.message());
                    return;
                }
            };
            let (win, layout) = dialog(&owner, "Properties");
            layout.append(&field("Name", &info.display_name()));
            layout.append(&field("Location", &file.parse_name()));
            if let Some(kind) = info.content_type() {
                layout.append(&field("Type", &kind));
            }
            if info.file_type() == gio::FileType::Regular {
                layout.append(&field(
                    "Size",
                    &format!(
                        "{} ({} bytes)",
                        glib::format_size(info.size().max(0) as u64),
                        info.size()
                    ),
                ));
            }
            if let Some(time) = info.modification_date_time()
                && let Ok(date) = time.format("%Y-%m-%d  %H:%M:%S %Z")
            {
                layout.append(&field("Modified", &date));
            }
            if let Some(name) = info.attribute_string("owner::user") {
                layout.append(&field("Owner", &name));
            }
            if info.has_attribute("unix::mode") {
                layout.append(&field(
                    "Permissions",
                    &format!("{:04o}", info.attribute_uint32("unix::mode") & 0o7777),
                ));
            }
            if info.file_type() == gio::FileType::Directory && file.is_native() {
                let measure = gtk::Button::with_label("Measure Folder Usage");
                let cancel = gio::Cancellable::new();
                let signal = cancel.clone();
                win.connect_hide(move |_| signal.cancel());
                let target = layout.downgrade();
                measure.connect_clicked(move |b| {
                    b.set_sensitive(false);
                    b.set_label("Measuring…");
                    let weak = b.downgrade();
                    let target = target.clone();
                    let dir = file.clone();
                    let stop = cancel.clone();
                    glib::spawn_future_local(async move {
                        let result = gio::spawn_blocking(move || {
                            dir.measure_disk_usage(
                                gio::FileMeasureFlags::NO_XDEV
                                    | gio::FileMeasureFlags::REPORT_ANY_ERROR,
                                Some(&stop),
                                None,
                            )
                        })
                        .await;
                        let (Some(button), Some(layout)) = (weak.upgrade(), target.upgrade())
                        else {
                            return;
                        };
                        let detail = match result {
                            Ok(Ok((bytes, dirs, files))) => format!(
                                "{}   ·   {files} file{}   ·   {dirs} folder{} including this folder",
                                glib::format_size(bytes),
                                if files == 1 { "" } else { "s" },
                                if dirs == 1 { "" } else { "s" }
                            ),
                            Ok(Err(e)) => e.message().to_owned(),
                            Err(_) => "Measurement stopped.".into(),
                        };
                        button.set_visible(false);
                        layout.append(&field("Disk usage", &detail));
                    });
                });
                layout.append(&measure);
            }
            win.present();
        });
    }
}

fn field(title: &str, value: &str) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let key = gtk::Label::builder()
        .label(title)
        .xalign(0.)
        .yalign(0.)
        .width_chars(12)
        .build();
    key.add_css_class("minor");
    row.append(&key);
    row.append(
        &gtk::Label::builder()
            .label(value)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .xalign(0.)
            .selectable(true)
            .hexpand(true)
            .build(),
    );
    row
}

fn dialog(owner: &Browser, title: &str) -> (gtk::Window, gtk::Box) {
    let win = gtk::Window::builder()
        .modal(true)
        .transient_for(&owner.window)
        .destroy_with_parent(true)
        .default_width(530)
        .default_height(365)
        .title(title)
        .build();
    let layout = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(20)
        .margin_start(18)
        .margin_end(18)
        .build();
    win.set_child(Some(
        &gtk::ScrolledWindow::builder()
            .child(&layout)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build(),
    ));
    let keys = gtk::EventControllerKey::new();
    let weak = win.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape
            && let Some(win) = weak.upgrade()
        {
            win.close();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    win.add_controller(keys);
    (win, layout)
}

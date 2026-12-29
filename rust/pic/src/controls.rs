//! Window actions are shared by the toolbar, the compact menu and keyboard commands.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Action {
    Open,
    Previous,
    Next,
    CopyPath,
    Wallpaper,
    Trash,
    Copy,
    Save,
    Markup,
    Fit,
    Actual,
    ZoomIn,
    ZoomOut,
    Rotate,
    Fullscreen,
    Close,
}

fn edit_button(bar: &gtk::ScrolledWindow, canvas: &gtk::DrawingArea) -> gtk::Button {
    use gtk::accessible::Property;

    let button = gtk::Button::new();
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let icon = gtk::Image::new();
    let label = gtk::Label::builder().width_chars(5).build();
    content.append(&icon);
    content.append(&label);
    button.set_child(Some(&content));
    let update = glib::clone!(
        #[weak]
        button,
        #[strong]
        label,
        move |bar: &gtk::ScrolledWindow| {
            let (glyph, name, hint) = if bar.get_visible() {
                (
                    "object-select-symbolic",
                    "Done",
                    "Hide tools and keep edits",
                )
            } else {
                ("document-edit-symbolic", "Edit", "Draw, crop or add text")
            };
            icon.set_icon_name(Some(glyph));
            label.set_text(name);
            button.set_tooltip_text(Some(&format!("{hint}  (M)")));
            button.update_property(&[
                Property::Label(name),
                Property::Description(hint),
                Property::KeyShortcuts("m"),
            ]);
        }
    );
    update(bar);
    bar.connect_visible_notify(update);
    canvas.connect_resize(move |_, w, _| label.set_visible(w >= 200));
    button
}

impl Viewer {
    fn run(self: &Rc<Self>, action: Action) {
        use Action::*;
        if self.copying.get() {
            return;
        }
        if !self.queue.replacing.get() && !matches!(action, Next | Previous | Fullscreen) {
            self.queue.keep_current();
        }
        // Done only hides the tools. It must still work while a sibling loads
        // or after decoding it failed and the previous document was cleared.
        if matches!(action, Markup) && self.markup.get() {
            self.toggle_markup();
            return;
        }
        if self.queue.replacing.get() && !matches!(action, Next | Previous | Fullscreen | Close) {
            return;
        }
        if self.image.borrow().is_none()
            && !matches!(action, Open | Next | Previous | Fullscreen | Close)
        {
            return;
        }
        if matches!(action, Open | Save | Trash | Wallpaper) && self.window.is_fullscreen() {
            // Keep child prompts visible even when the compositor covers floating windows.
            self.window.unfullscreen();
        }
        match action {
            Open => self.choose_file(false),
            Previous => self.navigate(-1),
            Next => self.navigate(1),
            Wallpaper => self.wallpaper(),
            Trash => self.trash(),
            CopyPath => {
                if let Some(doc) = self.image.borrow().as_ref() {
                    if let Some(text) = doc.path.to_str() {
                        self.canvas.clipboard().set_text(text);
                        self.message.set_text("File path copied");
                    } else {
                        self.message
                            .set_text("The file path cannot be represented as text");
                    }
                }
            }
            Save => self.choose_file(true),
            Copy => self.export(None),
            Markup => self.toggle_markup(),
            Fit => self.zoom(None),
            Actual => self.zoom(Some(1.)),
            ZoomIn => self.magnify(1.25),
            ZoomOut => self.magnify(0.8),
            Rotate => self.edit(Mark::new(Tool::Rotate, (0., 0.), 1., [0; 3])),
            Fullscreen => {
                if self.window.is_fullscreen() {
                    self.window.unfullscreen()
                } else {
                    self.window.fullscreen()
                }
            }
            Close => self.window.close(),
        }
    }

    pub(super) fn controls(self: &Rc<Self>) {
        use Action::*;
        self.header.add_css_class("bar");
        let menu = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text("Image actions")
            .build();
        let pop = gtk::Popover::new();
        let items = gtk::Box::new(gtk::Orientation::Vertical, 2);
        for (action, label) in [
            (Open, "Open Image    Ctrl+O"),
            (Previous, "Previous Image    ←"),
            (Next, "Next Image    →"),
            (Save, "Save As…    Ctrl+Shift+S"),
            (Copy, "Copy Image    Ctrl+C"),
            (CopyPath, "Copy Path    Ctrl+Shift+C"),
            (Wallpaper, "Set as Wallpaper…    Ctrl+B"),
            (Trash, "Move to Trash…    Delete"),
            (Markup, "Toggle Editing    M"),
            (Rotate, "Rotate Right    R"),
            (Fit, "Fit    0"),
            (Actual, "Actual Size    1"),
            (Fullscreen, "Fullscreen    F11"),
            (Close, "Close    Ctrl+W"),
        ] {
            let item = gtk::Button::with_label(label);
            item.connect_clicked(glib::clone!(
                #[weak(rename_to=viewer)]
                self,
                #[weak]
                pop,
                move |_| {
                    pop.popdown();
                    viewer.run(action);
                }
            ));
            items.append(&item);
        }
        pop.set_child(Some(&items));
        menu.set_popover(Some(&pop));
        self.header.append(&menu);
        let icon = |action, name, hint| {
            let button = application::button(name, hint);
            button.connect_clicked(glib::clone!(
                #[weak(rename_to=viewer)]
                self,
                move |_| viewer.run(action)
            ));
            self.header.append(&button);
            // Keep every command in the menu when a small tile cannot fit the full strip.
            let minimum = match action {
                Open | Save => 440,
                Previous | Next => 344,
                _ => return,
            };
            button.set_visible(false);
            self.canvas
                .connect_resize(move |_, w, _| button.set_visible(w >= minimum));
        };
        icon(Open, "document-open-symbolic", "Open Image  Ctrl+O");
        icon(Previous, "go-previous-symbolic", "Previous Image  ←");
        icon(Next, "go-next-symbolic", "Next Image  →");
        self.title.add_css_class("title");
        self.header.append(&self.title);
        let tools = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        for (action, name, hint) in [
            (ZoomOut, "zoom-out-symbolic", "Zoom Out  −"),
            (Fit, "zoom-fit-best-symbolic", "Fit  0"),
            (Actual, "zoom-original-symbolic", "Actual Size  1"),
            (ZoomIn, "zoom-in-symbolic", "Zoom In  +"),
            (Rotate, "object-rotate-right-symbolic", "Rotate Right  R"),
            (Fullscreen, "view-fullscreen-symbolic", "Fullscreen  F11"),
        ] {
            let button = application::button(name, hint);
            button.connect_clicked(glib::clone!(
                #[weak(rename_to=viewer)]
                self,
                move |_| viewer.run(action)
            ));
            tools.append(&button);
        }
        tools.set_visible(false);
        self.header.append(&tools);
        self.canvas
            .connect_resize(move |_, w, _| tools.set_visible(w >= 760));
        let edit = edit_button(&self.edit_bar, &self.canvas);
        let copy = gtk::Button::with_label("Copy");
        copy.add_css_class("highlight");
        copy.set_tooltip_text(Some("Copy Image  Ctrl+C"));
        for (action, button) in [(Markup, edit), (Copy, copy)] {
            button.connect_clicked(glib::clone!(
                #[weak(rename_to=viewer)]
                self,
                move |_| viewer.run(action)
            ));
            self.header.append(&button);
            if matches!(action, Copy) {
                self.canvas
                    .connect_resize(move |_, w, _| button.set_visible(w >= 260));
            }
        }
        icon(
            Save,
            "document-save-as-symbolic",
            "Save a new PNG  Ctrl+Shift+S",
        );
        icon(Close, "window-close-symbolic", "Close  Ctrl+W");
        self.window.connect_fullscreened_notify(glib::clone!(
            #[weak(rename_to=viewer)]
            self,
            move |win| {
                let visible = !win.is_fullscreen();
                viewer.header.set_visible(visible);
                viewer.edit_bar.set_visible(visible && viewer.markup.get());
                viewer.message.set_visible(visible);
            }
        ));
        let wheel = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::DISCRETE,
        );
        wheel.connect_scroll(glib::clone!(
            #[weak(rename_to=viewer)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, _, dy| {
                viewer.magnify(if dy < 0. { 1.25 } else { 0.8 });
                glib::Propagation::Stop
            }
        ));
        self.canvas.add_controller(wheel);
        self.window.connect_close_request(glib::clone!(
            #[weak(rename_to=viewer)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_| {
                if viewer.copying.get() {
                    return glib::Propagation::Stop;
                }
                viewer.queue.keep_current();
                if !viewer.has_edits() {
                    return glib::Propagation::Proceed;
                }
                let viewer = viewer.clone();
                glib::spawn_future_local(async move {
                    if viewer.confirm_discard().await {
                        viewer.exported.set(true);
                        viewer.window.close();
                    }
                });
                glib::Propagation::Stop
            }
        ));
    }

    fn has_edits(&self) -> bool {
        !self.exported.get()
            && self
                .image
                .borrow()
                .as_ref()
                .is_some_and(|d| !d.marks.is_empty())
    }

    pub(super) async fn confirm_discard(&self) -> bool {
        if !self.has_edits() {
            return true;
        }
        if self.window.is_fullscreen() {
            self.window.unfullscreen();
        }
        let dialog = gtk::AlertDialog::builder()
            .message("Discard these edits?")
            .detail("The original file is unchanged. Save As creates a separate PNG.")
            .buttons(["Cancel", "Discard"])
            .cancel_button(0)
            .default_button(0)
            .build();
        dialog.choose_future(Some(&self.window)).await == Ok(1)
    }

    fn choose_file(self: &Rc<Self>, save: bool) {
        let dialog = gtk::FileDialog::builder()
            .title(if save { "Save a new PNG" } else { "Open Image" })
            .build();
        let filter = gtk::FileFilter::new();
        let source = if save {
            let image = self.image.borrow();
            let Some(doc) = image.as_ref() else { return };
            if let Some(folder) = doc.path.parent() {
                dialog.set_initial_folder(Some(&gio::File::for_path(folder)));
            }
            let stem = doc.path.file_stem().unwrap_or_default().to_string_lossy();
            dialog.set_initial_name(Some(&format!("{stem}-marked.png")));
            filter.set_name(Some("PNG"));
            filter.add_suffix("png");
            Some((doc.path.clone(), doc.stamp))
        } else {
            filter.set_name(Some("Images"));
            for ext in ["png", "jpg", "jpeg", "bmp", "webp", "gif"] {
                filter.add_suffix(ext);
            }
            None
        };
        dialog.set_default_filter(Some(&filter));
        let viewer = self.clone();
        glib::spawn_future_local(async move {
            let result = if save {
                dialog.save_future(Some(&viewer.window)).await
            } else {
                dialog.open_future(Some(&viewer.window)).await
            };
            match result {
                Ok(file) => {
                    let Some(path) = file.path() else {
                        viewer.message.set_text("Choose a local file");
                        return;
                    };
                    if let Some((source, stamp)) = source {
                        let same = viewer
                            .image
                            .borrow()
                            .as_ref()
                            .is_some_and(|doc| doc.path == source && doc.stamp == stamp);
                        if !same {
                            viewer
                                .message
                                .set_text("Picture changed. Use Save As again.");
                            return;
                        }
                        viewer.export(Some(path))
                    } else if viewer.confirm_discard().await {
                        viewer.open(path)
                    }
                }
                Err(e)
                    if e.matches(gtk::DialogError::Cancelled)
                        || e.matches(gtk::DialogError::Dismissed) =>
                {
                    ()
                }
                Err(e) => viewer.message.set_text(&e.to_string()),
            }
        });
    }

    fn magnify(self: &Rc<Self>, by: f64) {
        let zoom = self
            .image
            .borrow()
            .as_ref()
            .map(|doc| doc.view(&self.canvas).scale * by);
        self.zoom(zoom)
    }

    fn zoom(self: &Rc<Self>, scale: Option<f64>) {
        if let Some(doc) = self.image.borrow_mut().as_mut() {
            doc.zoom = scale.map(|n| n.clamp(0.01, 32.));
            doc.pan = doc.view(&self.canvas).pan;
        }
        self.caption();
        self.sharpen();
    }

    pub(super) fn command(
        self: &Rc<Self>,
        key: gdk::Key,
        state: gdk::ModifierType,
    ) -> glib::Propagation {
        use Action::*;
        if self.copying.get() {
            return glib::Propagation::Stop;
        }
        let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
        let action = match (ctrl, key) {
            (true, gdk::Key::c | gdk::Key::C) => {
                if shift {
                    CopyPath
                } else {
                    Copy
                }
            }
            (true, gdk::Key::s | gdk::Key::S) => Save,
            (true, gdk::Key::o) => Open,
            (true, gdk::Key::b) => Wallpaper,
            (false, gdk::Key::Delete) => Trash,
            (true, gdk::Key::w) => Close,
            (true, gdk::Key::z | gdk::Key::Z | gdk::Key::y) => {
                self.history(shift || key == gdk::Key::y);
                return glib::Propagation::Stop;
            }
            (false, gdk::Key::Left | gdk::Key::Page_Up) => Previous,
            (false, gdk::Key::Right | gdk::Key::Page_Down) => Next,
            (false, gdk::Key::m) => Markup,
            (false, gdk::Key::r) => Rotate,
            (_, gdk::Key::_0 | gdk::Key::KP_0) => Fit,
            (_, gdk::Key::_1 | gdk::Key::KP_1) => Actual,
            (_, gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add) => ZoomIn,
            (_, gdk::Key::minus | gdk::Key::KP_Subtract) => ZoomOut,
            (false, gdk::Key::F11) => Fullscreen,
            (false, gdk::Key::Escape) if self.window.is_fullscreen() => Fullscreen,
            (false, gdk::Key::Escape) if self.markup.get() => Markup,
            (false, gdk::Key::Escape) => Close,
            _ => return glib::Propagation::Proceed,
        };
        self.run(action);
        glib::Propagation::Stop
    }
}

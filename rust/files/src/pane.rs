//! Each tab or split owns a location and its own cancelable directory read.
use super::*;
use std::{collections::VecDeque, time::Duration};

#[derive(Clone, Copy, PartialEq)]
pub enum Travel {
    Visit,
    Back,
    Forward,
    Reload,
    Monitor,
}

pub struct Pane {
    pub owner: Weak<Browser>,
    pub root: gtk::Box,
    pub folder: RefCell<gio::File>,
    pub preferred: RefCell<Option<gio::File>>,
    back: RefCell<VecDeque<gio::File>>,
    forward: RefCell<VecDeque<gio::File>>,
    prev: gtk::Button,
    next: gtk::Button,
    up: gtk::Button,
    path: gtk::Stack,
    crumbs: gtk::Box,
    pub address: gtk::Entry,
    pub search: gtk::SearchEntry,
    pub filter_changed: Cell<bool>,
    pub columns: gtk::Box,
    pub available: gtk::Adjustment,
    pub scroll: gtk::ScrolledWindow,
    pub model: gtk::StringList,
    pub selection: gtk::MultiSelection,
    pub rows: RefCell<Vec<Rc<Entry>>>,
    pub items: RefCell<Vec<Rc<Entry>>>,
    pub view: Cell<View>,
    pub thumbs: thumbs::Page,
    status: gtk::Label,
    pub drop_hint: gtk::Label,
    pub drop_inside_list: Cell<bool>,
    reading: RefCell<Option<glib::JoinHandle<()>>>,
    watch: RefCell<Option<gio::FileMonitor>>,
    changes: RefCell<Option<glib::SourceId>>,
}

impl Browser {
    pub fn released_listing(self: &Rc<Self>, count: usize) {
        if count < 2_048 {
            return;
        }
        #[cfg(target_env = "gnu")]
        {
            // Wait for the tab's GTK rows to drop. A split can release two listings together.
            if let Some(id) = self.reclaim.take() {
                id.remove();
            }
            let owner = Rc::downgrade(self);
            let id = glib::timeout_add_local_once(Duration::from_millis(450), move || {
                let Some(owner) = owner.upgrade() else { return };
                owner.reclaim.take();
                // SAFETY: glibc accepts zero padding and synchronizes its own arenas.
                unsafe {
                    libc::malloc_trim(0);
                }
            });
            self.reclaim.replace(Some(id));
        }
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        if let Some(job) = self.reading.take() {
            job.abort();
        }
        if let Some(timer) = self.changes.take() {
            timer.remove();
        }
        if let Some(monitor) = self.watch.take() {
            monitor.cancel();
        }
        if let Some(owner) = self.owner.upgrade() {
            owner.released_listing(self.rows.get_mut().len());
        }
    }
}

// Let the pane shrink below the natural width of the optional tools and headers.
pub fn adaptive_bar(content: &gtk::Box) -> gtk::ScrolledWindow {
    let strip = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::External)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .child(content)
        .build();
    let weak = content.downgrade();
    strip.hadjustment().connect_page_size_notify(move |_| {
        // Visibility bindings run during allocation. Re-measure the new minimum afterwards.
        let weak = weak.clone();
        glib::idle_add_local_once(move || {
            if let Some(child) = weak.upgrade() {
                child.queue_resize();
            }
        });
    });
    strip
}

pub fn show_above(width: &gtk::Adjustment, widget: &impl IsA<gtk::Widget>, minimum: i32) {
    width
        .bind_property("page-size", widget, "visible")
        .transform_to(move |_, w: f64| Some(w >= f64::from(minimum)))
        .sync_create()
        .build();
}

impl Pane {
    pub fn new(owner: &Rc<Browser>, folder: gio::File) -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("pane");
        root.set_hexpand(true);
        let nav = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        nav.add_css_class("bar");
        let prev = button("go-previous-symbolic", "Back   Alt + Left");
        let next = button("go-next-symbolic", "Forward   Alt + Right");
        let up = button("go-up-symbolic", "Up   Alt + Up");
        let path = gtk::Stack::new();
        path.set_hexpand(true);
        path.set_hhomogeneous(false);
        path.add_css_class("address");
        let crumbs = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let strip = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .child(&crumbs)
            .build();
        strip
            .hadjustment()
            .connect_changed(|a| a.set_value(a.upper() - a.page_size()));
        path.add_named(&strip, Some("crumbs"));
        let address = gtk::Entry::builder()
            .width_chars(6)
            .placeholder_text("Enter a location")
            .build();
        path.add_named(&address, Some("edit"));
        let edit = button("document-edit-symbolic", "Edit address   Ctrl + L");
        let refresh = button("view-refresh-symbolic", "Refresh   F5");
        let find = button("system-search-symbolic", "Search this folder   Ctrl + F");
        nav.append(&prev);
        nav.append(&next);
        nav.append(&up);
        nav.append(&path);
        nav.append(&edit);
        nav.append(&refresh);
        nav.append(&find);
        let heading = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let tools = adaptive_bar(&heading);
        let available = tools.hadjustment();
        show_above(&available, &refresh, 430);
        show_above(&available, &next, 380);
        show_above(&available, &up, 280);
        show_above(&available, &prev, 255);
        show_above(&available, &find, 170);
        heading.append(&nav);
        root.append(&tools);
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search this folder")
            .visible(false)
            .build();
        heading.append(&search);
        let columns = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        columns.add_css_class("columns");
        heading.append(&columns);
        // A fading overlay can repaint a large list throughout both transitions.
        // Keep a stable scrollbar only when the contents overflow.
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .overlay_scrolling(false)
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .build();
        root.append(&scroll);
        let status = gtk::Label::builder()
            .xalign(0.)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        status.add_css_class("status");
        root.append(&status);
        // Preserve selection counts and errors while a drag temporarily replaces the footer.
        let drop_hint = gtk::Label::builder()
            .visible(false)
            .xalign(0.)
            .single_line_mode(true)
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .build();
        drop_hint.add_css_class("status");
        drop_hint.add_css_class("drop-hint");
        drop_hint
            .bind_property("visible", &status, "visible")
            .invert_boolean()
            .sync_create()
            .build();
        root.append(&drop_hint);
        let model = gtk::StringList::new(&[]);
        let selection = gtk::MultiSelection::new(Some(model.clone()));
        let pane = Rc::new(Self {
            owner: Rc::downgrade(owner),
            root,
            folder: RefCell::new(folder.clone()),
            preferred: Default::default(),
            back: Default::default(),
            forward: Default::default(),
            prev,
            next,
            up,
            path,
            crumbs,
            address,
            search,
            filter_changed: Cell::new(false),
            columns,
            available,
            scroll,
            model,
            selection,
            rows: Default::default(),
            items: Default::default(),
            view: Cell::new(owner.prefs.borrow().get(&folder)),
            status,
            drop_hint,
            drop_inside_list: Cell::new(false),
            thumbs: Default::default(),
            reading: Default::default(),
            watch: Default::default(),
            changes: Default::default(),
        });
        for (button, action) in [
            (&pane.prev, Action::Back),
            (&pane.next, Action::Forward),
            (&pane.up, Action::Up),
            (&edit, Action::Address),
            (&refresh, Action::Refresh),
            (&find, Action::Search),
        ] {
            let weak = Rc::downgrade(&pane);
            button.connect_clicked(move |_| {
                if let Some(pane) = weak.upgrade() {
                    pane.perform(action)
                }
            });
        }
        let weak = Rc::downgrade(&pane);
        pane.address.connect_activate(move |entry| {
            let Some(pane) = weak.upgrade() else { return };
            let result = catalog::location(&pane.folder.borrow(), &entry.text());
            match result {
                Ok(dir) => pane.visit(dir),
                Err(e) => pane.message(&e),
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.search.connect_changed(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.filter_changed.set(true);
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.search.connect_search_changed(move |_| {
            if let Some(pane) = weak.upgrade()
                && pane.ready()
                && pane.filter_changed.get()
            {
                pane.populate(None, false);
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.search.connect_stop_search(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.end_search()
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.search.connect_activate(move |_| {
            if let Some(pane) = weak.upgrade() {
                if !pane.ready() {
                    pane.message("Loading… Press Enter when the folder is ready.");
                    return;
                }
                // Enter can arrive before SearchEntry's delayed search-changed signal.
                if pane.filter_changed.get() {
                    pane.populate(None, false);
                }
                if pane.model.n_items() == 0 {
                    pane.message("No matching files in this folder");
                    return;
                }
                pane.select(0);
                pane.focus();
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.selection.connect_selection_changed(move |_, _, _| {
            if let Some(pane) = weak.upgrade() {
                if pane.ready() {
                    pane.summary();
                }
            }
        });
        let focus = gtk::EventControllerFocus::new();
        let weak = Rc::downgrade(&pane);
        focus.connect_enter(move |_| {
            if let Some(p) = weak.upgrade() {
                p.activate()
            }
        });
        pane.root.add_controller(focus);
        let click = gtk::GestureClick::new();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        click.set_button(0);
        let weak = Rc::downgrade(&pane);
        click.connect_pressed(move |c, _, _, _| {
            if let Some(p) = weak.upgrade() {
                p.activate();
                match c.current_button() {
                    8 => p.perform(Action::Back),
                    9 => p.perform(Action::Forward),
                    _ => return,
                }
                c.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        pane.root.add_controller(click);
        let wheel = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::DISCRETE,
        );
        wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&pane);
        wheel.connect_scroll(move |event, _, dy| {
            if event
                .current_event_state()
                .contains(gdk::ModifierType::CONTROL_MASK)
                && dy != 0.
                && let Some(p) = weak.upgrade()
            {
                p.activate();
                p.zoom(dy < 0.);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        pane.scroll.add_controller(wheel);
        pane.context();
        pane.thumbnail_events();
        pane.rebuild();
        pane.breadcrumbs();
        pane.watch(&folder);
        pane.load(folder, Travel::Reload);
        pane
    }

    pub fn message(&self, text: &str) {
        self.status.set_text(text);
        self.status.set_tooltip_text(Some(text));
    }
    pub fn activate(self: &Rc<Self>) {
        if let Some(owner) = self.owner.upgrade() {
            owner.activate(self);
        }
    }
    pub fn ready(&self) -> bool {
        self.reading.borrow().is_none() && self.scroll.is_sensitive()
    }
    pub fn edit_path(&self) {
        self.path.set_visible_child_name("edit");
        self.address.set_text(&self.folder.borrow().parse_name());
        self.address.grab_focus();
        self.address.select_region(0, -1);
    }
    pub fn find(&self) {
        self.search.set_visible(true);
        self.search.grab_focus();
        self.search.select_region(0, -1);
    }
    pub fn end_search(&self) {
        self.search.set_text("");
        self.search.set_visible(false);
        if self.filter_changed.get() && self.ready() {
            self.populate(None, false);
        }
        self.focus();
    }
    pub fn cancel_entry(&self) -> bool {
        if self.path.visible_child_name().as_deref() == Some("edit") {
            self.path.set_visible_child_name("crumbs");
            self.focus();
        } else if self.search.is_visible() {
            self.end_search();
        } else {
            return false;
        }
        true
    }
    fn breadcrumbs(self: &Rc<Self>) {
        self.prev.set_sensitive(!self.back.borrow().is_empty());
        self.next.set_sensitive(!self.forward.borrow().is_empty());
        self.up
            .set_sensitive(self.folder.borrow().parent().is_some());
        while let Some(w) = self.crumbs.first_child() {
            self.crumbs.remove(&w);
        }
        let home = gio::File::for_path(glib::home_dir());
        let mut dir = self.folder.borrow().clone();
        let mut chain = vec![dir.clone()];
        while !dir.equal(&home) && !dir.equal(&catalog::trash()) && chain.len() < 32 {
            let Some(parent) = dir.parent() else { break };
            dir = parent;
            chain.push(dir.clone());
        }
        for (i, dir) in chain.into_iter().rev().enumerate() {
            if i > 0 {
                let arrow = gtk::Image::from_icon_name("go-next-symbolic");
                show_above(&self.available, &arrow, 510);
                self.crumbs.append(&arrow);
            }
            let label = gtk::Label::builder()
                .label(catalog::label(&dir))
                .ellipsize(gtk::pango::EllipsizeMode::Middle)
                .max_width_chars(25)
                .build();
            let part = gtk::Button::builder()
                .child(&label)
                .tooltip_text(dir.parse_name())
                .build();
            if !self.folder.borrow().equal(&dir) {
                show_above(&self.available, &part, 510);
            }
            let weak = Rc::downgrade(self);
            part.connect_clicked(move |_| {
                if let Some(pane) = weak.upgrade() {
                    pane.visit(dir.clone())
                }
            });
            self.crumbs.append(&part);
        }
    }
    pub fn visit(self: &Rc<Self>, folder: gio::File) {
        let action = if self.folder.borrow().equal(&folder) {
            self.path.set_visible_child_name("crumbs");
            Travel::Reload
        } else {
            Travel::Visit
        };
        self.load(folder, action);
    }
    pub fn reload(self: &Rc<Self>) {
        let dir = self.folder.borrow().clone();
        self.load(dir, Travel::Reload);
    }
    pub fn travel(self: &Rc<Self>, mode: Travel) {
        let target = match mode {
            Travel::Back => self.back.borrow().back().cloned(),
            Travel::Forward => self.forward.borrow().back().cloned(),
            _ => self.folder.borrow().parent(),
        };
        if let Some(dir) = target {
            self.load(dir, mode);
        }
    }
    fn load(self: &Rc<Self>, dir: gio::File, mode: Travel) {
        if let Some(job) = self.reading.take() {
            job.abort();
        }
        if let Some(id) = self.changes.take() {
            id.remove();
        }
        let monitor = mode == Travel::Monitor;
        let reload = monitor || mode == Travel::Reload;
        if !monitor {
            self.thumbs.stop();
            self.scroll.set_sensitive(false);
            self.message("Loading…");
        }
        let weak = Rc::downgrade(self);
        self.reading
            .replace(Some(glib::spawn_future_local(async move {
                let result = catalog::scan(dir.clone()).await;
                let Some(pane) = weak.upgrade() else { return };
                pane.reading.take();
                pane.scroll.set_sensitive(true);
                let data = match result {
                    Ok(data) => data,
                    Err(_)
                        if dir.equal(&catalog::trash())
                            && dir
                                .path()
                                .is_some_and(|path| matches!(path.try_exists(), Ok(false))) =>
                    {
                        vec![]
                    }
                    Err(e) => {
                        pane.request_images();
                        pane.message(&format!("Cannot open folder. {e}"));
                        return;
                    }
                };
                let old = pane.folder.replace(dir.clone());
                if !reload {
                    let (source, dest) = if mode == Travel::Back {
                        (&pane.back, &pane.forward)
                    } else {
                        (&pane.forward, &pane.back)
                    };
                    if mode == Travel::Visit {
                        source.borrow_mut().clear();
                    } else {
                        source.borrow_mut().pop_back();
                    }
                    let mut history = dest.borrow_mut();
                    if history.len() == 64 {
                        history.pop_front();
                    }
                    history.push_back(old.clone());
                    drop(history);
                    pane.search.set_visible(false);
                    pane.search.set_text("");
                    pane.selection.unselect_all();
                    if let Some(owner) = pane.owner.upgrade() {
                        let view = owner.prefs.borrow().get(&dir);
                        if pane.view.replace(view) != view {
                            pane.rebuild();
                        }
                    }
                }
                // A monitor update must not dismiss an address or redirect its Enter key.
                let editing = reload && pane.path.visible_child_name().as_deref() == Some("edit");
                if !monitor && !editing {
                    pane.path.set_visible_child_name("crumbs");
                    pane.breadcrumbs();
                }
                let released = pane.rows.replace(data).len();
                let up = old.parent().is_some_and(|p| p.equal(&dir));
                let preferred = pane.preferred.take();
                pane.populate(preferred.as_ref().or_else(|| up.then_some(&old)), monitor);
                if monitor {
                    pane.request_images();
                }
                if !reload || pane.watch.borrow().is_none() {
                    pane.watch(&dir);
                }
                if let Some(owner) = pane.owner.upgrade() {
                    owner.released_listing(released);
                    owner.update();
                    if !monitor
                        && let Some(active) = owner.pane()
                        && Rc::ptr_eq(&active, &pane)
                        && !editing
                        && !pane.search.is_visible()
                    {
                        pane.focus();
                    }
                }
            })));
    }

    fn watch(self: &Rc<Self>, dir: &gio::File) {
        if let Some(old) = self.watch.take() {
            old.cancel();
        }
        if !dir.is_native() {
            return;
        }
        if let Ok(monitor) =
            dir.monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        {
            let weak = Rc::downgrade(self);
            monitor.connect_changed(move |_, _, _, _| {
                let Some(pane) = weak.upgrade() else { return };
                if pane.changes.borrow().is_some() {
                    return;
                }
                let weak = Rc::downgrade(&pane);
                let watched = pane.folder.borrow().clone();
                pane.changes.replace(Some(glib::timeout_add_local(
                    Duration::from_millis(220),
                    move || {
                        let Some(p) = weak.upgrade() else {
                            return glib::ControlFlow::Break;
                        };
                        // Keep a single trailing refresh when the directory changes mid-read.
                        if !p.ready() {
                            return glib::ControlFlow::Continue;
                        }
                        p.changes.take();
                        if p.folder.borrow().equal(&watched) {
                            p.load(watched.clone(), Travel::Monitor);
                        }
                        glib::ControlFlow::Break
                    },
                )));
            });
            self.watch.replace(Some(monitor));
        }
    }
    pub fn open(self: &Rc<Self>, index: u32) {
        if !self.ready() {
            return;
        }
        let Some(entry) = self.entry(index) else {
            return;
        };
        if entry.folder {
            self.visit(entry.file.clone());
        } else if entry.regular || entry.link {
            let weak = Rc::downgrade(self);
            glib::spawn_future_local(async move {
                if entry.link {
                    let target = entry
                        .file
                        .query_info_future(
                            "standard::type",
                            gio::FileQueryInfoFlags::NONE,
                            catalog::LOW,
                        )
                        .await;
                    let Some(pane) = weak.upgrade() else { return };
                    match target.map(|info| info.file_type()) {
                        Ok(gio::FileType::Directory) => {
                            pane.visit(entry.file.clone());
                            return;
                        }
                        Ok(gio::FileType::Regular) => {}
                        _ => {
                            pane.message(
                                "The link target is not an accessible folder or document.",
                            );
                            return;
                        }
                    }
                }
                if let Err(e) = open_document(&entry.file, None).await
                    && let Some(pane) = weak.upgrade()
                {
                    pane.message(&format!("Choose an installed handler in Default Apps. {e}"));
                }
            });
        } else {
            self.message("This special file cannot be opened here.");
        }
    }
    pub fn preview(&self) {
        let Some(path) = self
            .entry(self.selection.selection().minimum())
            .filter(|e| e.regular)
            .and_then(|e| e.file.path())
            .filter(|p| picklede_pic::supported(p))
        else {
            self.message("Select a local picture for a preview.");
            return;
        };
        if let Err(e) = launch("picklede-pic", &["--".as_ref(), path.as_os_str()]) {
            self.message(&format!("Cannot start Pickle Pic. {e}"));
        }
    }
}

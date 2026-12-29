//! Pickle File Manager. Each launch owns one window and exits when its last tab closes.
#[path = "../../application.rs"]
mod application;
mod archive;
mod catalog;
mod changes;
mod clipboard;
mod keys;
mod local;
mod menu;
mod pane;
mod restore;
mod thumbs;
mod transfer;
mod view;
use application::button;
use catalog::{Entry, Preferences, Sort, View};
use gtk::{gdk, gio, glib, prelude::*};
use keys::Action;
use pane::{Pane, Travel};
use std::{
    cell::{Cell, RefCell},
    ffi::OsStr,
    path::PathBuf,
    rc::{Rc, Weak},
};

const APP_NAME: &str = "Pickle File Manager";

fn launch(tool: &str, args: &[&OsStr]) -> Result<(), String> {
    let path = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name(tool);
    let mut argv = vec![path.as_os_str()];
    argv.extend_from_slice(args);
    gio::Subprocess::newv(&argv, gio::SubprocessFlags::STDOUT_SILENCE)
        .map(|_| ())
        .map_err(|e| e.message().into())
}

async fn open_document(file: &gio::File, chosen: Option<&gio::AppInfo>) -> Result<(), glib::Error> {
    let uri = file.uri();
    if file.is_native()
        && std::env::var("PICKLEDE_SESSION").as_deref() == Ok("1")
        && !["GTK_USE_PORTAL", "GIO_USE_PORTALS"]
            .iter()
            .any(|key| std::env::var(key).as_deref() == Ok("1"))
    {
        let handler = match chosen {
            Some(app) => Some(app.clone()),
            None => file.query_default_handler_future(catalog::LOW).await.ok(),
        };
        if let Some(desktop) = handler
            .as_ref()
            .and_then(|app| app.downcast_ref::<gio::DesktopAppInfo>())
            && desktop.has_key("Exec")
            && !desktop.boolean("DBusActivatable")
        {
            // Keep a real parent for workspace placement. GIO still expands
            // desktop entry arguments, and GLib reaps each child on exit.
            return desktop.launch_uris_as_manager(
                &[uri.as_str()],
                gio::AppLaunchContext::NONE,
                glib::SpawnFlags::SEARCH_PATH | glib::SpawnFlags::DO_NOT_REAP_CHILD,
                None,
                Some(&mut |_, pid| {
                    glib::source::child_watch_add_local(pid, |_, _| {});
                }),
            );
        }
    }
    // Preserve asynchronous activation and errors for service-backed handlers.
    match chosen {
        Some(app) => {
            app.launch_uris_future(&[uri.as_str()], gio::AppLaunchContext::NONE)
                .await
        }
        None => {
            gio::AppInfo::launch_default_for_uri_future(&uri, gio::AppLaunchContext::NONE).await
        }
    }
}

struct Tab {
    frame: gtk::Paned,
    title: gtk::Label,
    first: Rc<Pane>,
    second: RefCell<Option<Rc<Pane>>>,
    right: Cell<bool>,
}
impl Tab {
    fn current(&self) -> Rc<Pane> {
        if self.right.get()
            && let Some(right) = self.second.borrow().as_ref()
        {
            return right.clone();
        }
        self.first.clone()
    }
}

struct Browser {
    window: gtk::ApplicationWindow,
    menu_model: gio::Menu,
    actions: gtk::MenuButton,
    images: thumbs::Cache,
    #[cfg(target_env = "gnu")]
    reclaim: RefCell<Option<glib::SourceId>>,
    work: RefCell<Option<gio::Cancellable>>,
    offer: RefCell<Option<clipboard::Offer>>,
    drag: RefCell<Option<clipboard::Offer>>,
    tabs: RefCell<Vec<Rc<Tab>>>,
    book: gtk::Notebook,
    sidebar: gtk::ScrolledWindow,
    automatic_sidebar: Cell<bool>,
    places: gtk::Box,
    volumes: gio::VolumeMonitor,
    file: PathBuf,
    prefs: RefCell<Preferences>,
    _palette: application::PaletteWatch,
}
impl Browser {
    fn new(app: &gtk::Application, folder: gio::File) -> Rc<Self> {
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title(APP_NAME)
            .decorated(false)
            .default_width(1050)
            .default_height(700)
            .build();
        window.add_css_class("pickle");
        let palette = application::style(&window, include_str!("files.css"));
        let shell = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        bar.add_css_class("bar");
        let handle = gtk::WindowHandle::new();
        let toolbar = pane::adaptive_bar(&bar);
        handle.set_child(Some(&toolbar));
        shell.append(&handle);
        let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        shell.append(&body);
        window.set_child(Some(&shell));
        let places = gtk::Box::new(gtk::Orientation::Vertical, 2);
        places.add_css_class("places");
        let sidebar = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .width_request(178)
            .child(&places)
            .build();
        body.append(&sidebar);
        let book = gtk::Notebook::builder()
            .scrollable(true)
            .hexpand(true)
            .vexpand(true)
            .build();
        body.append(&book);
        let file = glib::user_config_dir().join("picklede/files.json");
        let prefs = Preferences::load(&file).unwrap_or_default();
        let this = Rc::new(Self {
            window,
            menu_model: gio::Menu::new(),
            actions: gtk::MenuButton::builder()
                .icon_name("open-menu-symbolic")
                .tooltip_text("File actions   Shift + F10")
                .build(),
            images: Default::default(),
            #[cfg(target_env = "gnu")]
            reclaim: RefCell::default(),
            work: Default::default(),
            offer: Default::default(),
            drag: Default::default(),
            tabs: Default::default(),
            book,
            sidebar,
            automatic_sidebar: Cell::new(true),
            places,
            volumes: gio::VolumeMonitor::get(),
            prefs: RefCell::new(prefs),
            file,
            _palette: palette,
        });
        let width = toolbar.hadjustment();
        this.commands(&bar, &width);
        let weak = Rc::downgrade(&this);
        width.connect_page_size_notify(move |width| {
            if let Some(owner) = weak.upgrade()
                && owner.automatic_sidebar.get()
            {
                owner.sidebar.set_visible(width.page_size() >= 720.);
            }
        });
        let weak = Rc::downgrade(&this);
        this.window.connect_close_request(move |_| {
            if let Some(owner) = weak.upgrade()
                && let Some(cancel) = owner.work.borrow().as_ref()
            {
                cancel.cancel();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        let weak = Rc::downgrade(&this);
        this.book.connect_switch_page(move |_, _, _| {
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(this) = weak.upgrade() {
                    this.update();
                    if let Some(pane) = this.pane() {
                        pane.focus();
                    }
                }
            });
        });
        let weak = Rc::downgrade(&this);
        this.volumes.connect_mount_added(move |_, _| {
            if let Some(this) = weak.upgrade() {
                this.places()
            }
        });
        let weak = Rc::downgrade(&this);
        this.volumes.connect_mount_removed(move |_, _| {
            if let Some(this) = weak.upgrade() {
                this.places()
            }
        });
        this.places();
        this.open_tab(folder);
        this.window.present();
        this
    }

    fn places(self: &Rc<Self>) {
        while let Some(c) = self.places.first_child() {
            self.places.remove(&c);
        }
        let heading = |name: &str| {
            let label = gtk::Label::new(Some(name));
            label.set_xalign(0.);
            label.add_css_class("section");
            self.places.append(&label);
        };
        let add = |icon: &str, title: &str, dir: gio::File| {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 9);
            row.append(&gtk::Image::from_icon_name(icon));
            row.append(
                &gtk::Label::builder()
                    .label(title)
                    .max_width_chars(16)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .xalign(0.)
                    .build(),
            );
            let item = gtk::Button::builder()
                .child(&row)
                .tooltip_text(dir.parse_name())
                .build();
            let weak = Rc::downgrade(self);
            item.connect_clicked(move |_| {
                if let Some(owner) = weak.upgrade()
                    && let Some(pane) = owner.pane()
                {
                    pane.visit(dir.clone())
                }
            });
            self.places.append(&item);
        };
        heading("Quick Access");
        let home = glib::home_dir();
        add("user-home-symbolic", "Home", gio::File::for_path(&home));
        use glib::UserDirectory as D;
        for (id, name, icon) in [
            (D::Desktop, "Desktop", "user-desktop-symbolic"),
            (D::Documents, "Documents", "folder-documents-symbolic"),
            (D::Downloads, "Downloads", "folder-download-symbolic"),
            (D::Pictures, "Pictures", "folder-pictures-symbolic"),
            (D::Music, "Music", "folder-music-symbolic"),
            (D::Videos, "Videos", "folder-videos-symbolic"),
        ] {
            let path = glib::user_special_dir(id).unwrap_or_else(|| home.join(name));
            if path != home && path.is_dir() {
                add(icon, name, gio::File::for_path(path));
            }
        }
        add("user-trash-symbolic", "Trash", catalog::trash());
        heading("Drives");
        add(
            "drive-harddisk-symbolic",
            "File System",
            gio::File::for_path("/"),
        );
        for mount in self.volumes.mounts() {
            if !mount.is_shadowed() && mount.root().is_native() {
                add(
                    "drive-removable-media-symbolic",
                    &mount.name(),
                    mount.root(),
                );
            }
        }
    }

    fn tab(&self) -> Option<Rc<Tab>> {
        self.tabs
            .borrow()
            .get(self.book.current_page()? as usize)
            .cloned()
    }
    fn pane(&self) -> Option<Rc<Pane>> {
        self.tab().map(|t| t.current())
    }
    fn activate(&self, pane: &Rc<Pane>) {
        let Some(tab) = self.tab() else { return };
        if Rc::ptr_eq(pane, &tab.first) {
            tab.right.set(false);
        } else if tab
            .second
            .borrow()
            .as_ref()
            .is_some_and(|p| Rc::ptr_eq(pane, p))
        {
            tab.right.set(true);
        } else {
            return;
        }
        self.update();
    }
    fn update(&self) {
        if let Some(tab) = self.tab() {
            let current = tab.current();
            for pane in std::iter::once(&tab.first).chain(tab.second.borrow().iter()) {
                if Rc::ptr_eq(pane, &current) {
                    pane.root.add_css_class("active");
                } else {
                    pane.root.remove_css_class("active");
                }
            }
            self.window.set_title(Some(&format!(
                "{} — {APP_NAME}",
                catalog::label(&current.folder.borrow())
            )));
        }
        for tab in self.tabs.borrow().iter() {
            let current = tab.current();
            let dir = current.folder.borrow();
            tab.title.set_text(&catalog::label(&dir));
            tab.title.set_tooltip_text(Some(&dir.parse_name()));
        }
    }
    fn open_tab(self: &Rc<Self>, dir: gio::File) {
        if self.tabs.borrow().len() >= 12 {
            if let Some(p) = self.pane() {
                p.message("Close another tab first. Up to 12 tabs can be open.");
            }
            return;
        }
        let first = Pane::new(self, dir);
        let frame = gtk::Paned::new(gtk::Orientation::Horizontal);
        frame.set_start_child(Some(&first.root));
        frame.set_wide_handle(true);
        let title = gtk::Label::builder()
            .width_chars(15)
            .xalign(0.)
            .max_width_chars(20)
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .build();
        let label = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        let close = button("window-close-symbolic", "Close tab   Ctrl + W");
        label.append(&title);
        label.append(&close);
        let tab = Rc::new(Tab {
            first,
            frame,
            title,
            second: Default::default(),
            right: Cell::new(false),
        });
        self.tabs.borrow_mut().push(tab.clone());
        let weak = Rc::downgrade(self);
        let page = Rc::downgrade(&tab);
        close.connect_clicked(move |_| {
            if let (Some(owner), Some(tab)) = (weak.upgrade(), page.upgrade())
                && let Some(n) = owner.book.page_num(&tab.frame)
            {
                owner.close(n)
            }
        });
        let index = self.book.append_page(&tab.frame, Some(&label));
        self.book.set_current_page(Some(index));
        self.update();
    }
    fn close(&self, index: u32) {
        if self.tabs.borrow().len() == 1 {
            self.window.close();
            return;
        }
        self.tabs.borrow_mut().remove(index as usize);
        self.book.remove_page(Some(index));
        self.update();
    }
    fn split(self: &Rc<Self>) {
        let Some(tab) = self.tab() else { return };
        if tab.second.borrow().is_some() {
            let target = tab.current().folder.borrow().clone();
            tab.right.set(false);
            tab.frame.set_end_child(gtk::Widget::NONE);
            tab.second.take();
            if !tab.first.folder.borrow().equal(&target) {
                tab.first.visit(target);
            }
            tab.first.focus();
        } else {
            let right = Pane::new(self, tab.first.folder.borrow().clone());
            tab.second.replace(Some(right.clone()));
            tab.frame.set_end_child(Some(&right.root));
            tab.frame.set_position(tab.frame.width() / 2);
            tab.right.set(true);
            right.focus();
        }
        self.update();
    }
}

fn main() -> glib::ExitCode {
    glib::set_application_name(APP_NAME);
    glib::set_prgname(Some("org.picklede.Files"));
    let mut args = std::env::args_os().skip(1).peekable();
    args.next_if(|s| s == "--");
    let home = gio::File::for_path(glib::home_dir());
    let folder = match args.next() {
        Some(arg)
            if arg
                .to_str()
                .is_some_and(|s| !s.starts_with('/') && s.contains("://")) =>
        {
            match catalog::location(&home, arg.to_str().unwrap()) {
                Ok(dir) => dir,
                Err(reason) => {
                    eprintln!("{APP_NAME}: {reason}");
                    return glib::ExitCode::FAILURE;
                }
            }
        }
        Some(arg) => gio::File::for_commandline_arg(arg),
        None => home,
    };
    let app = gtk::Application::builder()
        .application_id("org.picklede.Files")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let current = Rc::new(RefCell::new(None));
    let active = current.clone();
    app.connect_activate(move |app| {
        active.replace(Some(Browser::new(app, folder.clone())));
    });
    app.connect_shutdown(move |_| {
        current.take();
    });
    app.run_with_args(&["org.picklede.Files"])
}

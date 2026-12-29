mod charts;
#[path = "../../fans.rs"]
mod fans;
mod palette;
mod samples;
// GTK's fixed-height tree renderers keep one integer per row instead of retaining cell widgets.
#[allow(deprecated)]
mod table;

use gtk::{gdk, gio, glib, prelude::*};
use palette::Palette;
use samples::{EndRequest, HISTORY, System};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    env,
    path::PathBuf,
    rc::Rc,
    time::Duration,
};
use table::Table;

const APP_ID: &str = "org.picklede.TaskManager";

struct Manager {
    window: gtk::ApplicationWindow,
    content: gtk::Box,
    overlay: gtk::Overlay,
    prompt: RefCell<Option<gtk::Box>>,
    stack: gtk::Stack,
    table: Rc<Table>,
    speed: gtk::DropDown,
    pause: gtk::ToggleButton,
    caption: gtk::Label,
    fans: gtk::Label,
    fan_time: Cell<Option<std::time::Instant>>,
    fan_busy: Rc<Cell<bool>>,
    charts: [Vec<gtk::DrawingArea>; 2],
    history: RefCell<VecDeque<System>>,
    timer: RefCell<Option<glib::SourceId>>,
    theme: Cell<Palette>,
    style: gtk::CssProvider,
    options: PathBuf,
    monitor: Option<gio::FileMonitor>,
}

fn meters(page: &gtk::Box, large: bool) -> Vec<gtk::DrawingArea> {
    let grid = gtk::Grid::builder()
        .column_homogeneous(true)
        .row_homogeneous(true)
        .column_spacing(10)
        .row_spacing(10)
        .vexpand(large)
        .build();
    let mut areas = Vec::new();
    for (index, title) in charts::METRICS.iter().enumerate() {
        let area = gtk::DrawingArea::builder()
            .content_width(if large { 230 } else { 110 })
            .content_height(if large { 116 } else { 64 })
            .hexpand(true)
            .vexpand(large)
            .build();
        area.add_css_class("metric");
        area.update_property(&[gtk::accessible::Property::Label(title)]);
        let cols = if large { 2 } else { 4 };
        grid.attach(&area, (index % cols) as i32, (index / cols) as i32, 1, 1);
        areas.push(area);
    }
    page.append(&grid);
    areas
}

impl Manager {
    fn build(app: &gtk::Application) -> Rc<Self> {
        let options = glib::user_config_dir().join("picklede/desktop.json");
        let monitor = gio::File::for_path(&options)
            .monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
            .ok();
        let theme = Palette::load(&options);
        let style = gtk::CssProvider::new();
        style.load_from_data(&theme.css());
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("Task Manager")
            .icon_name("utilities-system-monitor")
            .default_width(1040)
            .default_height(680)
            .decorated(false)
            .build();
        window.add_css_class("task-manager");
        gtk::style_context_add_provider_for_display(
            &gtk::prelude::WidgetExt::display(&window),
            &style,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let overlay = gtk::Overlay::new();
        window.set_child(Some(&overlay));
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_start(10)
            .margin_end(10)
            .margin_top(8)
            .margin_bottom(8)
            .build();
        overlay.set_child(Some(&content));
        let stack = gtk::Stack::builder().vexpand(true).hexpand(true).build();
        let processes = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let performance = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let charts = [meters(&processes, false), meters(&performance, true)];
        let table = Table::new(&processes, theme);
        let caption = gtk::Label::builder()
            .xalign(0.)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        caption.add_css_class("caption");
        let fans = gtk::Label::builder()
            .label("Fan speeds    Press F5 for a reading")
            .xalign(0.)
            .selectable(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        fans.add_css_class("caption");
        performance.append(&fans);
        performance.append(&caption);
        stack.add_titled(&processes, Some("processes"), "Processes");
        stack.add_titled(&performance, Some("performance"), "Performance");

        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let icon = gtk::DrawingArea::builder()
            .content_width(22)
            .content_height(22)
            .valign(gtk::Align::Center)
            .margin_start(4)
            .margin_end(5)
            .build();
        bar.append(&icon);
        let tabs = gtk::StackSwitcher::builder().stack(&stack).build();
        bar.append(&tabs);
        let startup = gtk::Button::builder()
            .label("Startup apps  ↗")
            .tooltip_text("Manage startup applications in PickleDE Settings")
            .build();
        startup.add_css_class("quiet");
        startup.update_property(&[gtk::accessible::Property::Label("Startup apps")]);
        bar.append(&startup);
        let handle = gtk::WindowHandle::builder().hexpand(true).build();
        bar.append(&handle);
        let speed = gtk::DropDown::from_strings(&["1 second", "2 seconds", "5 seconds"]);
        speed.set_selected(1);
        speed.set_tooltip_text(Some("Update interval"));
        speed.update_property(&[gtk::accessible::Property::Label("Update interval")]);
        bar.append(&speed);
        let pause = gtk::ToggleButton::builder()
            .label("Pause")
            .width_request(74)
            .build();
        bar.append(&pause);
        let refresh = gtk::Button::from_icon_name("view-refresh-symbolic");
        refresh.set_tooltip_text(Some("Refresh now  ·  F5"));
        refresh.update_property(&[gtk::accessible::Property::Label("Refresh now")]);
        bar.append(&refresh);
        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.set_tooltip_text(Some("Close  ·  Ctrl+W"));
        close.update_property(&[gtk::accessible::Property::Label("Close")]);
        close.add_css_class("quiet");
        bar.append(&close);
        let toolbar = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .child(&bar)
            .build();
        content.append(&toolbar);
        content.append(&stack);
        window.connect_realize(glib::clone!(
            #[weak]
            icon,
            #[weak]
            startup,
            move |window| {
                let Some(surface) = window.surface() else {
                    return;
                };
                surface.connect_layout(glib::clone!(
                    #[weak]
                    icon,
                    #[weak]
                    startup,
                    move |_, width, _| {
                        let compact = width < 820;
                        if compact == icon.is_visible() {
                            icon.set_visible(!compact);
                            if compact {
                                startup.set_icon_name("system-run-symbolic");
                            } else {
                                startup.set_label("Startup apps  ↗");
                            }
                        }
                    }
                ));
            }
        ));

        let this = Rc::new(Self {
            window,
            content,
            overlay,
            prompt: RefCell::default(),
            stack,
            table,
            speed,
            pause,
            caption,
            fans,
            fan_time: Cell::default(),
            fan_busy: Rc::default(),
            charts,
            history: RefCell::new(VecDeque::with_capacity(HISTORY)),
            timer: RefCell::default(),
            theme: Cell::new(theme),
            style,
            options,
            monitor,
        });
        icon.set_draw_func(glib::clone!(
            #[weak]
            this,
            move |_, ctx, _, _| charts::icon(ctx, this.theme.get())
        ));
        startup.connect_clicked(glib::clone!(
            #[weak]
            this,
            move |_| {
                if let Err(error) = gio::Subprocess::newv(
                    &["picklede-preferences".as_ref(), "--startup-apps".as_ref()],
                    gio::SubprocessFlags::NONE,
                ) {
                    this.prompt("Cannot open Startup apps", &error.to_string(), None);
                }
            }
        ));
        refresh.connect_clicked(glib::clone!(
            #[weak]
            this,
            move |_| {
                this.fan_time.set(None);
                this.sample();
            }
        ));
        close.connect_clicked(glib::clone!(
            #[weak]
            this,
            move |_| this.window.close()
        ));
        this.connect();
        this.sample();
        this.schedule();
        this.window.present();
        this.table.search.grab_focus();
        this
    }

    fn connect(self: &Rc<Self>) {
        let this = self;
        self.window.connect_map(|window| {
            if let Some(surface) = window.surface()
                && surface.type_().name() == "GdkWaylandToplevel"
            {
                unsafe extern "C" {
                    fn gdk_wayland_toplevel_set_application_id(
                        surface: *mut gdk::ffi::GdkSurface,
                        id: *const std::ffi::c_char,
                    );
                }
                // The GTK4 application has a per-display bus name, but rules use one stable app ID.
                unsafe {
                    gdk_wayland_toplevel_set_application_id(
                        surface.as_ptr(),
                        c"org.picklede.TaskManager".as_ptr(),
                    );
                }
            }
        });
        if let Some(monitor) = &self.monitor {
            monitor.connect_changed(glib::clone!(
                #[weak]
                this,
                move |_, _, _, _| {
                    let theme = Palette::load(&this.options);
                    if this.theme.replace(theme) != theme {
                        this.style.load_from_data(&theme.css());
                        this.table.update_theme(theme);
                        this.window.queue_draw();
                    }
                }
            ));
        }
        for (page, areas) in self.charts.iter().enumerate() {
            for (index, area) in areas.iter().enumerate() {
                area.set_draw_func(glib::clone!(
                    #[weak]
                    this,
                    move |_, ctx, w, h| {
                        charts::draw(
                            ctx,
                            &this.history.borrow(),
                            index,
                            this.theme.get(),
                            w.into(),
                            h.into(),
                            page == 1,
                        )
                    }
                ));
            }
        }
        self.stack.connect_visible_child_name_notify(glib::clone!(
            #[weak]
            this,
            move |_| {
                if this.performance() {
                    this.update_caption();
                    if !this.pause.is_active() {
                        this.update_fans();
                    }
                } else if !this.pause.is_active() {
                    this.sample();
                }
            }
        ));
        self.pause.connect_toggled(glib::clone!(
            #[weak]
            this,
            move |button| {
                button.set_label(if button.is_active() {
                    "Resume"
                } else {
                    "Pause"
                });
                if !button.is_active() {
                    this.sample();
                }
                this.schedule();
            }
        ));
        self.speed.connect_selected_notify(glib::clone!(
            #[weak]
            this,
            move |_| this.schedule()
        ));
        self.table.end.connect_clicked(glib::clone!(
            #[weak]
            this,
            move |_| this.end_task()
        ));
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak]
            this,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, state| {
                let control = (state & gtk::accelerator_get_default_mod_mask())
                    == gdk::ModifierType::CONTROL_MASK;
                if this.prompt.borrow().is_some() {
                    if key != gdk::Key::Escape {
                        return glib::Propagation::Proceed;
                    }
                    this.dismiss();
                } else if key == gdk::Key::F5 {
                    this.fan_time.set(None);
                    this.sample();
                } else if control && key == gdk::Key::f {
                    this.stack.set_visible_child_name("processes");
                    this.table.search.grab_focus();
                    this.table.search.select_region(0, -1);
                } else if control && key == gdk::Key::w {
                    this.window.close();
                } else {
                    return glib::Propagation::Proceed;
                }
                glib::Propagation::Stop
            }
        ));
        self.window.add_controller(keys);
    }

    fn performance(&self) -> bool {
        self.stack.visible_child_name().as_deref() == Some("performance")
    }

    fn update_caption(&self) {
        self.caption.set_text(&format!(
            "{} of {HISTORY} samples   ·   Disk and network show combined transfer rates.",
            self.history.borrow().len()
        ));
    }

    fn update_fans(&self) {
        if self
            .fan_time
            .get()
            .is_some_and(|when| when.elapsed() < Duration::from_secs(5))
            || self.fan_busy.replace(true)
        {
            return;
        }
        self.fan_time.set(Some(std::time::Instant::now()));
        let busy = self.fan_busy.clone();
        let label = self.fans.downgrade();
        glib::spawn_future_local(async move {
            let readings = gio::spawn_blocking(fans::current)
                .await
                .unwrap_or_else(|_| "Fan readings unavailable".into());
            busy.set(false);
            if let Some(label) = label.upgrade() {
                label.set_label(&format!(
                    "Fan speeds    {}",
                    readings.replace('\n', "    ·    ")
                ));
                label.set_tooltip_text(Some(&readings));
            }
        });
    }

    fn sample(&self) {
        let performance = self.performance();
        let mut history = self.history.borrow_mut();
        let current = System::sample(history.back());
        if !performance {
            self.table.sample(&current);
        }
        if history.len() == HISTORY {
            history.pop_front();
        }
        history.push_back(current);
        drop(history);
        if performance {
            self.update_caption();
            self.update_fans();
        }
        for area in &self.charts[performance as usize] {
            area.queue_draw();
        }
    }

    fn schedule(self: &Rc<Self>) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        if self.pause.is_active() {
            return;
        }
        let delay = match self.speed.selected() {
            0 => 1,
            2 => 5,
            _ => 2,
        };
        let weak = Rc::downgrade(self);
        let timer = glib::timeout_add_local(Duration::from_secs(delay), move || {
            let Some(this) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            this.sample();
            glib::ControlFlow::Continue
        });
        self.timer.replace(Some(timer));
    }

    fn dismiss(&self) {
        if let Some(cover) = self.prompt.take() {
            self.overlay.remove_overlay(&cover);
        }
        self.content.set_sensitive(true);
        if !self.performance() {
            self.table.focus();
        }
    }

    fn prompt(self: &Rc<Self>, title: &str, detail: &str, request: Option<EndRequest>) {
        if self.prompt.borrow().is_some() {
            return;
        }
        let cover = gtk::Box::new(gtk::Orientation::Vertical, 0);
        cover.add_css_class("shade");
        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .vexpand(true)
            .accessible_role(gtk::AccessibleRole::Alert)
            .build();
        card.add_css_class("prompt");
        let heading = gtk::Label::builder()
            .label(title)
            .xalign(0.)
            .wrap(true)
            .max_width_chars(48)
            .build();
        heading.add_css_class("heading");
        card.append(&heading);
        card.append(
            &gtk::Label::builder()
                .label(detail)
                .wrap(true)
                .xalign(0.)
                .max_width_chars(48)
                .build(),
        );
        let actions = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .halign(gtk::Align::End)
            .margin_top(8)
            .build();
        let cancel = gtk::Button::with_label(if request.is_some() { "Cancel" } else { "Close" });
        let this = self;
        cancel.connect_clicked(glib::clone!(
            #[weak]
            this,
            move |_| this.dismiss()
        ));
        actions.append(&cancel);
        if let Some(request) = request {
            let accept = gtk::Button::with_label("End task");
            accept.add_css_class("danger");
            accept.connect_clicked(glib::clone!(
                #[weak]
                this,
                move |_| {
                    let status = if request.confirm().is_ok() {
                        "End request sent"
                    } else {
                        "Process changed or permission denied"
                    };
                    this.dismiss();
                    this.table.status.set_text(status);
                }
            ));
            actions.append(&accept);
        }
        card.append(&actions);
        cover.append(&card);
        self.content.set_sensitive(false);
        self.overlay.add_overlay(&cover);
        self.prompt.replace(Some(cover));
        cancel.grab_focus();
    }

    fn end_task(self: &Rc<Self>) {
        let Some(task) = self.table.selected() else {
            return;
        };
        match EndRequest::open(&task) {
            Ok(request) => self.prompt(
                &format!("End “{}” (PID {})?", task.display_name(), task.pid),
                "This sends a termination request. You may lose unsaved work.",
                Some(request),
            ),
            Err(error) => {
                self.table
                    .status
                    .set_text(if error.kind() == std::io::ErrorKind::NotFound {
                        "Process changed or exited"
                    } else {
                        "Cannot safely end this process"
                    })
            }
        }
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        gtk::style_context_remove_provider_for_display(
            &gtk::prelude::WidgetExt::display(&self.window),
            &self.style,
        );
    }
}

fn main() -> glib::ExitCode {
    glib::set_application_name("Task Manager");
    glib::set_prgname(Some(APP_ID));
    let display = env::var("WAYLAND_DISPLAY").unwrap_or_default();
    let id = display.bytes().fold(5381_u32, |code, b| {
        code.wrapping_mul(33).wrapping_add(b as u32)
    });
    let app = gtk::Application::builder()
        .application_id(format!("{APP_ID}.d{id:08x}"))
        .build();
    let current = Rc::new(RefCell::new(None::<Rc<Manager>>));
    let active = current.clone();
    app.connect_activate(move |app| {
        if let Some(manager) = active.borrow().as_ref() {
            manager.window.present();
            return;
        }
        active.replace(Some(Manager::build(app)));
    });
    app.connect_shutdown(move |_| {
        current.take();
    });
    app.run()
}

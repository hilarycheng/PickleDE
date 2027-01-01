//! Native PickleDE implementation of org.freedesktop.Notifications.
mod card;
mod center;
mod config;
mod display;
#[path = "../../panel/src/icon.rs"]
#[allow(dead_code)]
mod icon;
mod preview;
mod queue;
mod screenshot;

use card::Target;
use config::Config;
use display::{Event, Screen};
use gio::prelude::*;
use glib::{ControlFlow, IOCondition, MainLoop, SourceId, Variant};
use queue::{DISMISSED, DROPPED, Data, EXPIRED, Queue, WITHDRAWN};
use std::{
    cell::RefCell,
    env, io,
    os::fd::{AsFd, AsRawFd},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

type Error = Box<dyn std::error::Error>;
type WeakApp = Weak<RefCell<App>>;
const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const SERVICE: &str = r#"<node>
 <interface name="org.freedesktop.Notifications">
  <method name="GetCapabilities"><arg type="as" direction="out"/></method>
  <method name="GetServerInformation">
   <arg type="s" direction="out"/><arg type="s" direction="out"/>
   <arg type="s" direction="out"/><arg type="s" direction="out"/>
  </method>
  <method name="Notify">
   <arg type="s" direction="in" name="app_name"/>
   <arg type="u" direction="in" name="replaces_id"/>
   <arg type="s" direction="in" name="app_icon"/>
   <arg type="s" direction="in" name="summary"/>
   <arg type="s" direction="in" name="body"/>
   <arg type="as" direction="in" name="actions"/>
   <arg type="a{sv}" direction="in" name="hints"/>
   <arg type="i" direction="in" name="expire_timeout"/>
   <arg type="u" direction="out" name="id"/>
  </method>
  <method name="CloseNotification"><arg type="u" direction="in"/></method>
  <signal name="NotificationClosed"><arg type="u"/><arg type="u"/></signal>
  <signal name="ActionInvoked"><arg type="u"/><arg type="s"/></signal>
 </interface>
</node>"#;
struct App {
    main_loop: MainLoop,
    weak: WeakApp,
    bus: gio::DBusConnection,
    screen: Screen,
    cfg: Config,
    queue: Queue,
    confirmation: Option<(u32, screenshot::Saved)>,
    timer: Option<(Instant, SourceId)>,
    reload: Option<SourceId>,
    pending: bool,
    blocked: bool,
    decoding: usize,
    reclaim: bool,
    reclaim_timer: Option<SourceId>,
}
impl App {
    fn new(
        screen: Screen,
        cfg: Config,
        main_loop: MainLoop,
        bus: gio::DBusConnection,
    ) -> Rc<RefCell<Self>> {
        Rc::new_cyclic(|weak| {
            RefCell::new(Self {
                main_loop,
                bus,
                screen,
                cfg,
                queue: Queue::default(),
                confirmation: None,
                weak: weak.clone(),
                timer: None,
                reload: None,
                pending: false,
                blocked: false,
                decoding: 0,
                reclaim: false,
                reclaim_timer: None,
            })
        })
    }
    fn notify(&mut self, replace: u32, data: Data) -> u32 {
        if self
            .confirmation
            .as_ref()
            .is_some_and(|(id, _)| *id == replace)
        {
            self.confirmation = None;
        }
        if let Some(timer) = self.reclaim_timer.take() {
            timer.remove();
        }
        self.reclaim |= data.large_attachment();
        let (id, dropped) = self.queue.push(replace, data);
        if let Some(id) = dropped {
            self.signal("NotificationClosed", (id, DROPPED).to_variant());
        }
        self.redraw();
        id
    }
    fn signal(&self, name: &str, params: Variant) {
        let _ = self.bus.emit_signal(None, PATH, NAME, name, Some(&params));
    }
    fn close(&mut self, id: u32, reason: u32) {
        if self
            .confirmation
            .as_ref()
            .is_some_and(|(pending, _)| *pending == id)
        {
            self.confirmation = None;
        }
        if self.queue.remove(id) {
            self.signal("NotificationClosed", (id, reason).to_variant());
            self.redraw();
        }
    }
    fn click(&mut self, id: u32, target: Target) {
        let Some(notice) = self.queue.get(id).filter(|n| n.visible) else {
            return;
        };
        let action = match target {
            Target::Body if notice.data.default => Some("default"),
            Target::Action(i) => notice.data.actions.get(i).map(|a| a.key.as_str()),
            _ => None,
        };
        if let Some(action) = action {
            if action == "confirm-trash"
                && self
                    .confirmation
                    .as_ref()
                    .is_some_and(|(pending, _)| *pending == id)
            {
                if let Some((_, item)) = self.confirmation.take() {
                    gio::spawn_blocking(move || screenshot::saved_action(&item, "trash"));
                }
            } else if action == "trash"
                && let Some(path) = &notice.data.saved
            {
                if let Some(item) = screenshot::saved_identity(path) {
                    let args = (
                        "PickleDE",
                        0u32,
                        "user-trash",
                        "Move screenshot to Trash?",
                        item.0.as_str(),
                        vec!["cancel", "Cancel", "confirm-trash", "Move to Trash"],
                        std::collections::BTreeMap::<String, Variant>::new(),
                        10000i32,
                    )
                        .to_variant();
                    if let Some((_, data)) = Data::read(&args) {
                        let pending = self.notify(0, data);
                        self.confirmation = Some((pending, item));
                    }
                }
            } else if let Some(path) = &notice.data.saved {
                screenshot::activate(self.weak.clone(), path.clone(), action);
            } else {
                self.signal("ActionInvoked", (id, action).to_variant());
            }
        }
        self.close(id, DISMISSED);
    }
    fn redraw(&mut self) {
        if self.pending {
            return;
        }
        self.pending = true;
        let weak = self.weak.clone();
        glib::idle_add_local_once(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().paint();
            }
        });
    }
    fn paint(&mut self) {
        self.pending = false;
        if let Err(e) = self.screen.layout(&mut self.queue, &self.cfg) {
            eprintln!("picklede-notifications: layout failed: {e}");
            self.main_loop.quit();
            return;
        }
        self.schedule();
        self.decode();
        // Let the whole burst finish before returning unused D-Bus image pages.
        if self.reclaim
            && self.queue.is_empty()
            && self.decoding == 0
            && self.reclaim_timer.is_none()
        {
            let weak = self.weak.clone();
            self.reclaim_timer = Some(glib::timeout_add_local_once(
                Duration::from_secs(2),
                move || {
                    if let Some(app) = weak.upgrade() {
                        let mut app = app.borrow_mut();
                        app.reclaim_timer = None;
                        app.reclaim = false;
                        #[cfg(all(target_os = "linux", target_env = "gnu"))]
                        // SAFETY: glibc accepts a padding size and synchronizes allocator access.
                        unsafe {
                            libc::malloc_trim(0);
                        }
                    }
                },
            ));
        }
        if let Err(e) = self.screen.draw(&self.queue, &self.cfg) {
            eprintln!("picklede-notifications: draw failed: {e}");
            self.main_loop.quit();
        }
        self.flush();
    }
    fn flush(&mut self) {
        if self.blocked {
            return;
        }
        if let Err(e) = self.screen.connection.flush() {
            if matches!(&e,wayland_client::backend::WaylandError::Io(err) if err.kind()==io::ErrorKind::WouldBlock)
            {
                self.blocked = true;
                let weak = self.weak.clone();
                glib::source::unix_fd_add_local(
                    self.screen.connection.as_fd().as_raw_fd(),
                    IOCondition::OUT,
                    move |_, _| {
                        if let Some(rc) = weak.upgrade() {
                            let mut app = rc.borrow_mut();
                            app.blocked = false;
                            app.flush();
                        }
                        ControlFlow::Break
                    },
                );
            } else {
                eprintln!("picklede-notifications: disconnected: {e}");
                self.main_loop.quit();
            }
        }
    }
    fn decode(&mut self) {
        // A burst of notifications should not start a thread per image.
        while self.decoding < 2 {
            let Some((id, revision, icon, preview, screenshot)) =
                self.queue.iter_mut().filter(|n| n.visible).find_map(|n| {
                    let (icon, preview) = n.data.take_media();
                    (icon.is_some() || preview.is_some()).then_some((
                        n.id,
                        n.revision,
                        icon,
                        preview,
                        n.data.screenshot,
                    ))
                })
            else {
                return;
            };
            self.decoding += 1;
            let weak = self.weak.clone();
            glib::MainContext::default().spawn_local(async move {
                let pixels = gio::spawn_blocking(move || {
                    (
                        icon.and_then(|i| i.decode()),
                        preview.and_then(|p| p.decode(screenshot)),
                    )
                })
                .await;
                let Some(app) = weak.upgrade() else {
                    return;
                };
                let mut app = app.borrow_mut();
                app.decoding -= 1;
                if let Ok((image, thumbnail)) = pixels
                    && let Some(notice) = app
                        .queue
                        .iter_mut()
                        .find(|n| n.id == id && n.revision == revision)
                {
                    notice.image = image.and_then(icon::Pixels::surface);
                    notice.preview = thumbnail.and_then(preview::surface);
                }
                app.redraw();
            });
        }
    }
    fn schedule(&mut self) {
        let deadline = self.queue.next_deadline();
        if self.timer.as_ref().map(|(at, _)| *at) == deadline {
            return;
        }
        if let Some((_, timer)) = self.timer.take() {
            timer.remove();
        }
        let Some(at) = deadline else {
            return;
        };
        let delay = at.saturating_duration_since(Instant::now()) + Duration::from_millis(1);
        let weak = self.weak.clone();
        self.timer = Some((
            at,
            glib::timeout_add_local_once(delay, move || {
                let Some(rc) = weak.upgrade() else {
                    return;
                };
                let mut app = rc.borrow_mut();
                app.timer = None;
                for id in app.queue.expire(Instant::now()) {
                    app.signal("NotificationClosed", (id, EXPIRED).to_variant());
                }
                app.redraw();
            }),
        ));
    }
    fn debounce(&mut self) {
        if let Some(timer) = self.reload.take() {
            timer.remove();
        }
        let weak = self.weak.clone();
        self.reload = Some(glib::timeout_add_local_once(
            Duration::from_millis(120),
            move || {
                let Some(rc) = weak.upgrade() else {
                    return;
                };
                let mut app = rc.borrow_mut();
                app.reload = None;
                match Config::load() {
                    Ok(cfg) if cfg != app.cfg => {
                        if cfg.timeout != app.cfg.timeout {
                            for item in app.queue.iter_mut() {
                                item.hide();
                            }
                        }
                        app.cfg = cfg;
                        app.screen.invalidate();
                        app.redraw();
                    }
                    Err(e) => eprintln!("picklede-notifications: settings unchanged: {e}"),
                    _ => {}
                }
            },
        ));
    }
}
fn register(bus: &gio::DBusConnection, weak: WeakApp) -> Result<gio::RegistrationId, Error> {
    let info = gio::DBusNodeInfo::for_xml(SERVICE)?
        .lookup_interface(NAME)
        .ok_or("invalid notification interface")?;
    Ok(bus
        .register_object(PATH, &info)
        .method_call(move |_, _, _, _, method, args, reply| {
            let Some(rc) = weak.upgrade() else {
                reply.return_dbus_error("org.freedesktop.DBus.Error.NoReply", "Service closed");
                return;
            };
            let mut app = rc.borrow_mut();
            match method {
                "GetCapabilities" => reply.return_value(Some(
                    &(vec!["body", "actions", "icon-static"],).to_variant(),
                )),
                "GetServerInformation" => reply.return_value(Some(
                    &(
                        "PickleDE Notifications",
                        "PickleDE",
                        env!("CARGO_PKG_VERSION"),
                        "1.2",
                    )
                        .to_variant(),
                )),
                "Notify" => {
                    if let Some((replace, data)) = Data::read(&args) {
                        let id = app.notify(replace, data);
                        reply.return_value(Some(&(id,).to_variant()));
                    } else {
                        reply.return_dbus_error(
                            "org.freedesktop.DBus.Error.InvalidArgs",
                            "Invalid or oversized notification",
                        );
                    }
                }
                "CloseNotification" => {
                    if let Some((id,)) = args.get::<(u32,)>() {
                        app.close(id, WITHDRAWN);
                    }
                    reply.return_value(None);
                }
                _ => reply.return_dbus_error(
                    "org.freedesktop.DBus.Error.UnknownMethod",
                    "Unknown method",
                ),
            }
        })
        .build()?)
}

fn main() -> Result<(), Error> {
    if let Some(option) = env::args_os().nth(1) {
        if option == "--help" || option == "-h" {
            println!(
                "Usage: picklede-notifications\nReads PickleDE desktop.json. Reload with SIGHUP."
            );
            return Ok(());
        }
        return Err("unexpected notification service argument".into());
    }
    glib::set_prgname(Some("picklede-notifications"));
    let cfg = Config::load().unwrap_or_else(|e| {
        eprintln!("picklede-notifications: using defaults: {e}");
        Config::parse(&serde_json::Value::Null)
    });
    let (screen, mut queue) = Screen::open()?;
    let fd = screen.connection.as_fd().as_raw_fd();
    let main_loop = MainLoop::new(None, false);
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
    bus.set_exit_on_close(false);
    let app = App::new(screen, cfg, main_loop.clone(), bus.clone());
    let registration = register(&bus, Rc::downgrade(&app))?;
    let center = center::register(&bus, Rc::downgrade(&app))?;
    let quit = main_loop.clone();
    // GIO's shared bus owner reports a disconnected bus as None.
    let owner = gio::bus_own_name(
        gio::BusType::Session,
        NAME,
        gio::BusNameOwnerFlags::DO_NOT_QUEUE,
        |_, _| {},
        |_, _| {},
        move |connection, _| {
            if connection.is_some() {
                eprintln!("picklede-notifications: session bus name unavailable");
            }
            quit.quit();
        },
    );
    let weak = Rc::downgrade(&app);
    glib::source::unix_fd_add_local(
        fd,
        IOCondition::IN | IOCondition::ERR | IOCondition::HUP,
        move |_, _| {
            let Some(rc) = weak.upgrade() else {
                return ControlFlow::Break;
            };
            let mut app = rc.borrow_mut();
            match app.screen.read(&mut queue) {
                Ok(events) => {
                    for event in events {
                        match event {
                            Event::Draw => app.redraw(),
                            Event::Click(id, action) => app.click(id, action),
                            Event::Closed(id) => app.close(id, DROPPED),
                        }
                    }
                    app.flush();
                    ControlFlow::Continue
                }
                Err(e) => {
                    eprintln!("picklede-notifications: disconnected: {e}");
                    app.main_loop.quit();
                    ControlFlow::Break
                }
            }
        },
    );
    let monitor = gio::File::for_path(config::path())
        .monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE);
    if let Ok(watch) = &monitor {
        let weak = Rc::downgrade(&app);
        watch.connect_changed(move |_, _, _, _| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().debounce();
            }
        });
    }
    for signal in [libc::SIGINT, libc::SIGTERM] {
        let quit = main_loop.clone();
        glib::unix_signal_add_local(signal, move || {
            quit.quit();
            ControlFlow::Break
        });
    }
    let weak = Rc::downgrade(&app);
    glib::unix_signal_add_local(libc::SIGHUP, move || {
        let Some(rc) = weak.upgrade() else {
            return ControlFlow::Break;
        };
        rc.borrow_mut().debounce();
        ControlFlow::Continue
    });
    main_loop.run();
    gio::bus_unown_name(owner);
    let _ = bus.unregister_object(center);
    let _ = bus.unregister_object(registration);
    Ok(())
}

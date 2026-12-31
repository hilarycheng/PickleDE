//! PickleDE's native layer-shell panel. All UI state runs on a single GLib context.
mod bus;
mod config;
mod display;
#[path = "../../fans.rs"]
mod fans;
mod feed;
mod glyph;
mod holidays;
mod icon;
mod input;
mod model;
mod paint;
mod pulse;
mod radio;
mod stats;
mod tray;

use config::{
    Config,
    Item::{self, *},
};
use display::{Input, Screen};
use gio::prelude::*;
use glib::{ControlFlow, IOCondition, MainLoop, SourceId};
use model::{Glyph, Model, Reading, Target, Tone};
use paint::Kind;
use std::{
    cell::RefCell,
    collections::HashMap,
    env, io,
    os::fd::{AsFd, AsRawFd},
    path::PathBuf,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

type WeakApp = Weak<RefCell<App>>;
type Error = Box<dyn std::error::Error>;
struct App {
    weak: WeakApp,
    main_loop: MainLoop,
    model: Model,
    profile: Option<PathBuf>,
    screen: Screen,
    icons: HashMap<u32, cairo::ImageSurface>,
    hover: Option<(u32, Kind, Target)>,
    hover_timer: Option<SourceId>,
    reload_timer: Option<SourceId>,
    tick_timer: Option<SourceId>,
    clock_mark: Option<i64>,
    holidays: holidays::Feed,
    radio: radio::State,
    redraw_pending: bool,
    flush_pending: bool,
    desktop: Option<feed::Watch>,
    feeds: HashMap<Item, feed::Watch>,
    sampler: Option<stats::Sampler>,
    pulse: Option<pulse::Pulse>,
    bus: bus::Devices,
    tray: tray::Tray,
    next_sample: Instant,
    next_retry: Instant,
}

impl App {
    fn new(
        cfg: Config,
        screen: Screen,
        main_loop: MainLoop,
        profile: Option<PathBuf>,
    ) -> Rc<RefCell<Self>> {
        Rc::new_cyclic(|weak| {
            RefCell::new(Self {
                weak: weak.clone(),
                model: Model::new(cfg),
                screen,
                main_loop,
                profile,
                hover: None,
                hover_timer: None,
                reload_timer: None,
                tick_timer: None,
                clock_mark: None,
                holidays: holidays::Feed::default(),
                radio: radio::State::default(),
                redraw_pending: false,
                flush_pending: false,
                icons: HashMap::new(),
                desktop: None,
                feeds: HashMap::new(),
                pulse: None,
                sampler: Some(stats::Sampler::default()),
                next_sample: Instant::now(),
                next_retry: Instant::now(),
                tray: tray::Tray::default(),
                bus: bus::Devices::default(),
            })
        })
    }

    fn redraw(&mut self) {
        if self.redraw_pending {
            return;
        }
        self.redraw_pending = true;
        let weak = self.weak.clone();
        glib::idle_add_local_once(move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            app.borrow_mut().paint();
        });
    }

    fn paint(&mut self) {
        self.redraw_pending = false;
        match self
            .screen
            .render(&self.model, &self.icons, self.radio.offset)
        {
            Ok(scrolling) => self.sync_radio_scroll(scrolling),
            Err(e) => {
                eprintln!("picklede-panel: draw failed: {e}");
                self.main_loop.quit();
                return;
            }
        }
        self.refresh_hover();
        self.flush();
    }

    fn flush(&mut self) {
        if self.flush_pending {
            return;
        }
        if let Err(e) = self.screen.connection.flush() {
            if matches!(&e,wayland_client::backend::WaylandError::Io(err) if err.kind()==io::ErrorKind::WouldBlock)
            {
                self.flush_pending = true;
                let weak = self.weak.clone();
                glib::source::unix_fd_add_local(
                    self.screen.connection.as_fd().as_raw_fd(),
                    IOCondition::OUT,
                    move |_, _| {
                        if let Some(rc) = weak.upgrade() {
                            let mut app = rc.borrow_mut();
                            app.flush_pending = false;
                            app.flush();
                        }
                        ControlFlow::Break
                    },
                );
            } else {
                eprintln!("picklede-panel: disconnected: {e}");
                self.main_loop.quit();
            }
        }
    }

    fn debounce(&mut self) {
        if let Some(id) = self.reload_timer.take() {
            id.remove();
        }
        let weak = self.weak.clone();
        self.reload_timer = Some(glib::timeout_add_local_once(
            Duration::from_millis(120),
            move || {
                if let Some(rc) = weak.upgrade() {
                    let mut app = rc.borrow_mut();
                    app.reload_timer = None;
                    app.reload();
                }
            },
        ));
    }

    fn reload(&mut self) {
        let cfg = match Config::load(self.profile.as_deref()) {
            Ok(cfg) => cfg,
            Err(e) => {
                eprintln!("picklede-panel: settings unchanged: {e}");
                return;
            }
        };
        if cfg != self.model.cfg {
            self.clear_popup();
            if !cfg.hk_holidays {
                self.holidays = holidays::Feed::default();
            }
            self.screen.reconfigure(&cfg);
            let preserve_feeds = cfg.dense == self.model.cfg.dense;
            self.feeds.retain(|key, _| cfg.has(*key) && preserve_feeds);
            self.model.reconfigure(cfg);
            self.configure();
        } else {
            self.services();
        }
    }

    fn configure(&mut self) {
        if !self.model.cfg.has(Radio) {
            self.radio.stop();
        } else if config::live() {
            self.reconnect_radio();
        }
        if !config::live() {
            self.model.samples();
        } else {
            if !(self.model.cfg.has(Audio) || self.model.cfg.has(Volume)) {
                self.pulse = None;
            } else if let Some(pulse) = &mut self.pulse {
                pulse.refresh();
            }
            self.bus.configure(&mut self.model, self.weak.clone());
        }
        self.tray
            .configure(&mut self.model, &mut self.icons, self.weak.clone());
        self.next_retry = Instant::now();
        self.next_sample = Instant::now();
        self.clock_mark = None;
        self.tick();
        self.redraw();
    }

    fn services(&mut self) {
        if self.desktop.as_ref().is_none_or(|watch| !watch.running()) {
            self.desktop = feed::watch(self.weak.clone()).ok();
        }
        if !config::live() {
            return;
        }
        if (self.model.cfg.has(Audio) || self.model.cfg.has(Volume))
            && self.pulse.as_ref().is_none_or(pulse::Pulse::disconnected)
        {
            self.pulse = pulse::Pulse::new(self.weak.clone());
            let value = Reading::new("—", "Audio unavailable", Glyph::Mute).tone(Tone::Muted);
            if self.model.set(Audio, value.clone()) | self.model.set(Volume, value) {
                self.redraw();
            }
        }
        self.feeds.retain(|_, feed| feed.running());
        for key in [Tibo, Codex, Weather] {
            if self.model.cfg.has(key) && !self.feeds.contains_key(&key) {
                match feed::optional(key, self.weak.clone()) {
                    Ok(watch) => {
                        self.feeds.insert(key, watch);
                    }
                    Err(_) => {
                        if self.model.set(key, feed::unavailable(key)) {
                            self.redraw();
                        }
                    }
                }
            }
        }
    }

    fn tick(&mut self) {
        if let Some(timer) = self.tick_timer.take() {
            timer.remove();
        }
        let now = Instant::now();
        let wall_ms = glib::real_time() / 1000;
        // Coalesce meter, clock and reconnect work onto shared wall-clock boundaries.
        // A panel showing only minutes should not wake once per second.
        let until =
            |period: i64| Duration::from_millis((period - wall_ms.rem_euclid(period)) as u64);
        if now >= self.next_retry {
            self.next_retry = now + until(5000);
            self.services();
        }
        let mut sleep = self.next_retry.saturating_duration_since(now);
        if !self.model.state.locked {
            self.radio_tick(wall_ms / 1000);
            if self.model.cfg.has(Clock) {
                let period = if self.model.cfg.clock.contains("%S") {
                    1000
                } else {
                    60_000
                };
                let mark = wall_ms.div_euclid(period);
                if self.clock_mark.replace(mark) != Some(mark) {
                    let date_changed = self.screen.update_calendar(&self.model.cfg, None);
                    if self.model.update_clock() || date_changed {
                        self.redraw();
                    }
                }
                sleep = sleep.min(until(period));
            }
            if config::live()
                && let Some(period) = stats::interval(&self.model.cfg)
            {
                if now >= self.next_sample {
                    self.next_sample = now + until(period);
                    self.sample();
                }
                sleep = sleep.min(self.next_sample.saturating_duration_since(now));
            }
        }
        let weak = self.weak.clone();
        self.tick_timer = Some(glib::timeout_add_local_once(
            sleep + Duration::from_millis(1),
            move || {
                if let Some(rc) = weak.upgrade() {
                    let mut app = rc.borrow_mut();
                    app.tick_timer = None;
                    app.tick();
                }
            },
        ));
    }

    fn sample(&mut self) {
        let cfg = self.model.cfg.clone();
        let Some(mut sampler) = self.sampler.take() else {
            return;
        };
        let weak = self.weak.clone();
        glib::MainContext::default().spawn_local(async move {
            let result = gio::spawn_blocking(move || {
                let readings = sampler.sample(&cfg);
                (sampler, readings, cfg)
            })
            .await;
            let Some(rc) = weak.upgrade() else {
                return;
            };
            let mut app = rc.borrow_mut();
            if let Ok((sampler, readings, cfg)) = result {
                app.sampler = Some(sampler);
                if app.model.cfg != cfg {
                    return;
                }
                for (key, value) in readings {
                    if app.model.set(key, value) {
                        app.redraw();
                    }
                }
                if app.screen.popup() == Some(Kind::Tip) {
                    app.refresh_hover();
                }
            } else {
                app.sampler = Some(stats::Sampler::default());
            }
        });
    }
}

fn main() -> Result<(), Error> {
    if env::args_os().skip(1).eq(["--radio-bridge"]) {
        return radio::bridge::serve();
    }
    let mut args = env::args_os().skip(1);
    let mut profile = None;
    while let Some(option) = args.next() {
        if option == "-c" || option == "--config" {
            profile = Some(PathBuf::from(args.next().ok_or("missing panel profile")?));
        } else if option == "-s" || option == "--style" {
            args.next().ok_or("missing style path")?;
        } else if option == "-h" || option == "--help" {
            println!(
                "Usage: picklede-panel [-c PROFILE.json]\nReads PickleDE desktop.json. Reload with SIGHUP."
            );
            return Ok(());
        } else {
            return Err(format!("unknown argument: {}", option.to_string_lossy()).into());
        }
    }
    glib::set_prgname(Some("picklede-panel"));
    let cfg = Config::load(profile.as_deref()).unwrap_or_else(|e| {
        eprintln!("picklede-panel: using defaults: {e}");
        Config::parse(&serde_json::Value::Null)
    });
    let (screen, mut queue) = Screen::open(&cfg)?;
    let main_loop = MainLoop::new(None, false);
    let fd = screen.connection.as_fd().as_raw_fd();
    let app = App::new(cfg, screen, main_loop.clone(), profile.clone());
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
                            Input::Move(p) => app.motion(p),
                            Input::Button(b, serial) => app.click(b, 0, serial),
                            Input::Scroll(d) => app.click(0, d, 0),
                            Input::Draw => app.redraw(),
                        }
                    }
                    app.flush();
                    ControlFlow::Continue
                }
                Err(e) => {
                    eprintln!("picklede-panel: disconnected: {e}");
                    app.main_loop.quit();
                    ControlFlow::Break
                }
            }
        },
    );
    let mut monitors = vec![];
    for path in std::iter::once(config::path()).chain(profile) {
        match gio::File::for_path(&path)
            .monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        {
            Ok(monitor) => {
                let weak = Rc::downgrade(&app);
                monitor.connect_changed(move |_, _, _, _| {
                    if let Some(app) = weak.upgrade() {
                        app.borrow_mut().debounce();
                    }
                });
                monitors.push(monitor);
            }
            Err(e) => eprintln!("picklede-panel: cannot watch {}: {e}", path.display()),
        }
    }
    for signal in [libc::SIGINT, libc::SIGTERM] {
        let main_loop = main_loop.clone();
        glib::unix_signal_add_local(signal, move || {
            main_loop.quit();
            ControlFlow::Break
        });
    }
    let weak = Rc::downgrade(&app);
    glib::unix_signal_add_local(libc::SIGHUP, move || {
        let Some(app) = weak.upgrade() else {
            return ControlFlow::Break;
        };
        app.borrow_mut().reload();
        ControlFlow::Continue
    });
    app.borrow_mut().configure();
    main_loop.run();
    Ok(())
}

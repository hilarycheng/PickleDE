//! A login seat owns input, modesetting and scanout for the lifetime of this session.
mod cursor;
mod input;
mod motion;
mod output;
pub(crate) use motion::Motion;

use crate::{ServerState, desktop::Desktop, frames, gpu::Gpu, settings::Preferences};
use calloop::{Interest, LoopHandle, Mode, PostAction, generic::Generic};
use output::{Head, Route};
use smithay::{
    backend::{
        allocator::gbm::GbmDevice,
        drm::DrmDeviceFd,
        renderer::pixman::PixmanRenderer,
        session::{
            Event, Session,
            libseat::{LibSeatSession, LibSeatSessionNotifier},
        },
        udev::{UdevBackend, UdevEvent, primary_gpu},
    },
    reexports::{
        drm::control::{Device, Event as DrmEvent},
        rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl},
        wayland_server::Display,
    },
    utils::{DeviceFd, Logical, Physical, Point, Rectangle},
};
use std::{
    env, io,
    os::fd::{AsFd, OwnedFd},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

type Error = Box<dyn std::error::Error + Send + Sync>;
type Rect = Rectangle<i32, Physical>;
type Handle = LoopHandle<'static, (Display<ServerState>, ServerState)>;

pub enum Source<'a> {
    Gpu(&'a mut Gpu),
    Cpu(&'a [u8]),
}

pub struct Seat {
    session: LibSeatSession,
    notifier: LibSeatSessionNotifier,
    devices: UdevBackend,
    card: DrmDeviceFd,
    original: OwnedFd,
    routes: Vec<Route>,
    desired: Option<(i32, i32)>,
}

impl Seat {
    pub fn open(desired: Option<(i32, i32)>) -> Result<Self, Box<dyn std::error::Error>> {
        if ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY", "SWAYSOCK"]
            .iter()
            .any(|k| env::var_os(k).is_some_and(|v| !v.is_empty()))
        {
            return Err(
                "Direct mode requires a fresh login seat. Use --nested for a desktop preview."
                    .into(),
            );
        }
        let (mut session, notifier) = LibSeatSession::new()?;
        let devices = UdevBackend::new(session.seat())?;
        let primary = primary_gpu(session.seat())?;
        let mut paths: Vec<_> = devices.device_list().map(|(_, p)| p.to_owned()).collect();
        paths.sort_by_key(|p| (Some(p) != primary.as_ref(), p.clone()));
        for path in paths {
            let original =
                match session.open(&path, OFlags::RDWR | OFlags::CLOEXEC | OFlags::NONBLOCK) {
                    Ok(fd) => fd,
                    Err(e) => {
                        eprintln!("PickleDE: cannot open {}: {e}", path.display());
                        continue;
                    }
                };
            fcntl_setfl(&original, fcntl_getfl(&original)? | OFlags::NONBLOCK)?;
            let card = DrmDeviceFd::new(DeviceFd::from(original.as_fd().try_clone_to_owned()?));
            match output::routes(&card, desired) {
                Ok(routes) if !routes.is_empty() => {
                    for route in &routes {
                        let (w, h) = route.size();
                        eprintln!(
                            "PickleDE: {} {} {w}x{h} @ {:.2} Hz",
                            path.display(),
                            route.name,
                            route.refresh() as f64 / 1000.
                        );
                    }
                    return Ok(Self {
                        session,
                        notifier,
                        devices,
                        card,
                        original,
                        routes,
                        desired,
                    });
                }
                Err(e) => eprintln!("PickleDE: cannot probe {}: {e}", path.display()),
                _ => (),
            }
            drop(card);
            let _ = session.close(original);
        }
        Err("No connected DRM output on the login seat".into())
    }

    pub fn size(&self) -> (i32, i32) {
        self.routes[0].size()
    }

    pub fn attach(
        self,
        handle: &Handle,
        state: &mut ServerState,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let input = input::Input::attach(&self, handle)?;
        let id = self.card.dev_id()?;
        handle.insert_source(self.notifier, |event, _, (_, state)| {
            let Some(backend) = state.direct.as_mut() else {
                return;
            };
            match event {
                Event::PauseSession => {
                    backend.paused = true;
                    backend.input.suspend();
                    state.suspend_input();
                }
                Event::ActivateSession => {
                    if std::mem::replace(&mut backend.paused, false)
                        && backend.input.context.resume().is_err()
                    {
                        eprintln!("PickleDE: login seat input did not resume");
                    }
                    for head in &mut backend.heads {
                        head.invalidate(&backend.card);
                    }
                    backend.rescan = true;
                    state.frame_damage = None;
                    state.repaint = true;
                    state.check_outputs();
                    state.pointer_outside = false;
                    state.focus_window();
                    state.refresh_input_focus(true);
                }
            }
        })?;
        handle.insert_source(self.devices, move |event, _, (_, state)| {
            let changed = match event {
                UdevEvent::Changed { device_id }
                | UdevEvent::Added { device_id, .. }
                | UdevEvent::Removed { device_id } => device_id,
            };
            if changed == id
                && let Some(d) = &mut state.direct
            {
                d.rescan = true;
                state.check_outputs();
            }
        })?;
        watch_drm(handle, self.card.clone())?;
        let (w, h) = self.routes[0].size();
        let count = self.routes.len();
        frames::DIRECT_MHZ.store(self.routes[0].refresh(), Ordering::Relaxed);
        let paused = !self.session.is_active();
        state.direct = Some(Backend {
            session: self.session,
            input,
            card: self.card,
            original: Some(self.original),
            routes: self.routes,
            desired: self.desired,
            heads: Vec::new(),
            cursor: Default::default(),
            paused,
            blank: false,
            events: true,
            scanout: false,
            rescan: false,
            retry_at: None,
        });
        state.outputs(count, false)?;
        state.enable_direct_motion();
        state.pointer_motion((f64::from(w) / 2., f64::from(h) / 2.).into(), 0);
        state.repaint = true;
        Ok(())
    }
}

fn watch_drm(handle: &Handle, card: DrmDeviceFd) -> Result<(), Box<dyn std::error::Error>> {
    handle.insert_source(
        Generic::new(card, Interest::READ, Mode::Level),
        |_, card, (_, state)| {
            let Some(backend) = state.direct.as_mut() else {
                return Ok(PostAction::Remove);
            };
            match card.receive_events() {
                Ok(events) => {
                    for event in events {
                        if let DrmEvent::PageFlip(flip) = event
                            && let Some(head) =
                                backend.heads.iter_mut().find(|h| h.route.crtc == flip.crtc)
                        {
                            head.complete(card);
                            backend.scanout |= head.queued;
                        }
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) => {}
                Err(e) => {
                    eprintln!("PickleDE DRM event stream: {e}");
                    backend.events = false;
                    backend.retry_at = Some(Instant::now() + Duration::from_secs(1));
                    return Ok(PostAction::Remove);
                }
            }
            if backend.lock_visible() {
                state.confirm_lock();
            }
            Ok(PostAction::Continue)
        },
    )?;
    Ok(())
}

pub struct Backend {
    session: LibSeatSession,
    input: input::Input,
    card: DrmDeviceFd,
    original: Option<OwnedFd>,
    routes: Vec<Route>,
    desired: Option<(i32, i32)>,
    heads: Vec<Head>,
    pub cursor: cursor::Cursor,
    pub paused: bool,
    blank: bool,
    events: bool,
    pub scanout: bool,
    rescan: bool,
    retry_at: Option<Instant>,
}

impl Drop for Backend {
    fn drop(&mut self) {
        if !self.paused {
            for head in &mut self.heads {
                let _ = head.disable(&self.card);
            }
        }
        self.heads.clear();
        if let Some(fd) = self.original.take() {
            let _ = self.session.close(fd);
        }
    }
}

impl Backend {
    pub fn count(&self) -> usize {
        self.routes.len().max(1)
    }
    pub fn name(&self, i: usize) -> String {
        self.routes
            .get(i)
            .map(|r| r.name.clone())
            .unwrap_or_else(|| format!("DRM-{}", i + 1))
    }
    pub fn refresh(&self, i: usize) -> i32 {
        self.routes
            .get(i)
            .map_or_else(frames::refresh, Route::refresh)
    }
    pub fn begin_lock(&mut self) {
        for head in &mut self.heads {
            head.begin_lock();
        }
    }
    pub fn lock_visible(&self) -> bool {
        !self.paused
            && !self.blank
            && self.events
            && !self.heads.is_empty()
            && self.heads.len() == self.routes.len()
            && self.heads.iter().all(Head::lock_visible)
    }
    pub fn prepare(
        &mut self,
        position: Point<f64, Logical>,
        renderer: &mut PixmanRenderer,
        hide: bool,
        preferences: Option<&Preferences>,
        clock: &mut Option<frames::FrameClock>,
    ) {
        self.input.apply(preferences);
        self.cursor.prepare(position, renderer, hide, clock);
    }
    fn allocate(&self, routes: &[Route], gpu: Option<&mut Gpu>) -> Result<Vec<Head>, Error> {
        if let Some(gpu) = gpu {
            let gbm = GbmDevice::new(self.card.clone())?;
            routes
                .iter()
                .map(|r| Head::gpu(&self.card, r, &gbm, gpu))
                .collect()
        } else {
            routes.iter().map(|r| Head::cpu(&self.card, r)).collect()
        }
    }
    pub fn present(
        &mut self,
        desktop: &Desktop,
        mut source: Source<'_>,
        changed: &[Rect],
        locked: bool,
        blank: bool,
    ) -> Result<(), Error> {
        self.scanout = false;
        let wake = self.blank && !blank;
        self.blank = blank;
        if !self.events {
            return Ok(());
        }
        if blank {
            for head in &mut self.heads {
                if !head.blocked
                    && let Err(e) = head.disable(&self.card)
                {
                    eprintln!("PickleDE: {} blank deferred: {e}", head.route.name);
                    head.blocked = true;
                    self.retry_at = Some(Instant::now() + Duration::from_secs(1));
                }
            }
            return Ok(());
        }
        if let Source::Gpu(gpu) = &mut source {
            self.cursor.upload(&mut gpu.renderer)?;
        }
        for (i, head) in self.heads.iter_mut().enumerate() {
            if wake {
                head.invalidate(&self.card);
            }
            let origin = desktop.origin(i);
            head.damage(origin, changed);
            head.damage(origin, self.cursor.damage.as_slice());
            if let Err(error) = head.show(
                &self.card,
                &mut source,
                origin,
                desktop.size(),
                &self.cursor,
                locked,
            ) {
                // A modeset or flip can race hotplug or VT release. Keep the renderer and clients.
                if !error.is::<io::Error>() {
                    return Err(error);
                }
                crate::gpu_trace::record(crate::gpu_trace::Op::Deferred, head.route.crtc.into(), 0);
                eprintln!("PickleDE: {} scanout deferred: {error}", head.route.name);
                head.blocked = true;
                self.retry_at = Some(Instant::now() + Duration::from_secs(1));
            }
        }
        Ok(())
    }
}

impl ServerState {
    /// Pointer movement and completed page flips can reuse the last composed scene.
    pub fn present_pending(&mut self) -> Result<(), Error> {
        let Some(d) = &mut self.direct else {
            return Ok(());
        };
        d.prepare(
            self.pointer.current_location(),
            &mut self.renderer,
            self.shell.locked || self.shell.blank,
            self.preferences.as_ref(),
            &mut self.frames,
        );
        let source = if let Some(gpu) = &mut self.gpu {
            Source::Gpu(gpu)
        } else {
            Source::Cpu(Self::framebuffer_bytes(
                &mut self.framebuffer,
                self.desktop.size(),
            )?)
        };
        d.present(
            &self.desktop,
            source,
            &[],
            self.shell.locked,
            self.shell.blank,
        )?;
        if d.lock_visible() {
            self.confirm_lock();
        }
        if let Some(clock) = &mut self.frames {
            clock.submit(self.started);
        }
        Ok(())
    }

    pub fn start_direct(&mut self) -> Result<(), Error> {
        let Some(d) = &mut self.direct else {
            return Ok(());
        };
        let choice = env::var("PICKLEDE_RENDERER").unwrap_or_default();
        let force = choice == "gles";
        let software = choice == "pixman"
            || (choice.is_empty() && self.config.software_renderer)
            || env::var("LIBGL_ALWAYS_SOFTWARE").as_deref() == Ok("1");
        self.frame_damage = None;
        self.repaint = true;
        if force || !software {
            let start = || -> Result<_, Error> {
                let gbm = GbmDevice::new(d.card.clone())?;
                let mut gpu = Gpu::direct(gbm, self.desktop.size(), force)?;
                let heads = d.allocate(&d.routes, Some(&mut gpu))?;
                Ok((gpu, heads))
            };
            match start() {
                Ok((gpu, heads)) => {
                    d.heads = heads;
                    let id = d.card.dev_id().ok();
                    self.enable_gpu(gpu, id);
                    return Ok(());
                }
                Err(e) => eprintln!("PickleDE GBM/EGL unavailable: {e}. Using Pixman on KMS."),
            }
        }
        d.heads = d.allocate(&d.routes, None)?;
        eprintln!("PickleDE: Pixman on KMS");
        Ok(())
    }

    pub fn recover_graphics(&mut self, reason: &str) -> Result<(), Error> {
        let Some(d) = &mut self.direct else {
            return Ok(());
        };
        let heads = d.allocate(&d.routes, None)?;
        eprintln!("PickleDE: switching to KMS software buffers after a rendering error: {reason}");
        d.cursor.texture = None;
        self.background.restore_cpu();
        d.heads = heads;
        if let Some(gpu) = self.gpu.take()
            && let Some(global) = gpu.dmabuf
        {
            self.dmabuf.destroy_global::<Self>(&self.handle, global);
        }
        self.frame_damage = None;
        self.repaint = true;
        Ok(())
    }

    pub fn check_outputs(&mut self) {
        let Some(d) = &mut self.direct else { return };
        if d.paused {
            return;
        }
        let retry = d.retry_at.is_some_and(|t| t <= Instant::now());
        if !d.events {
            if !retry {
                return;
            }
            let Some(clock) = &self.frames else { return };
            if let Err(error) = watch_drm(&clock.handle, d.card.clone()) {
                eprintln!("PickleDE: DRM event registration deferred: {error}");
                d.retry_at = Some(Instant::now() + Duration::from_secs(3));
                return;
            }
            d.events = true;
            for head in &mut d.heads {
                head.blocked = true;
            }
        }
        if d.heads.iter().any(|h| {
            h.pending
                .is_some_and(|t| t.elapsed() > Duration::from_secs(1))
        }) {
            crate::gpu_trace::mark(crate::gpu_trace::Op::Timeout);
            eprintln!("PickleDE: page flip timed out. Rechecking displays.");
            for head in &mut d.heads {
                head.invalidate(&d.card);
            }
            d.rescan = true;
            self.repaint = true;
            self.frame_damage = None;
        }
        if retry {
            for head in d.heads.iter_mut().filter(|h| h.blocked) {
                head.invalidate(&d.card);
                self.repaint = true;
                self.frame_damage = None;
            }
            d.rescan = true;
            d.retry_at = None;
        }
        if !std::mem::take(&mut d.rescan) {
            return;
        }
        match self.update_displays() {
            Ok(()) => (),
            Err(e) => {
                eprintln!("PickleDE: display update failed: {e}");
                if let Some(d) = &mut self.direct {
                    d.retry_at = Some(Instant::now() + Duration::from_secs(3));
                }
            }
        }
    }

    fn update_displays(&mut self) -> Result<(), Error> {
        let Some(d) = &mut self.direct else {
            return Ok(());
        };
        let routes = output::routes(&d.card, d.desired)?;
        if routes == d.routes && d.heads.len() == routes.len() {
            return Ok(());
        }
        // A replacement monitor may reuse the same output index and resolution.
        self.access.sessions = Default::default();
        if routes.is_empty() {
            for head in &mut d.heads {
                let _ = head.disable(&d.card);
            }
            d.heads.clear();
            return Ok(());
        }
        let heads = d.allocate(&routes, self.gpu.as_mut())?;
        let count = routes.len();
        let old = std::mem::replace(&mut d.routes, routes);
        if let Err(e) = self.outputs(count, self.desktop.vertical) {
            if let Some(d) = &mut self.direct {
                d.routes = old;
            }
            return Err(e.into());
        }
        let d = self.direct.as_mut().unwrap();
        for h in &mut d.heads {
            if !d.routes.iter().any(|r| r.crtc == h.route.crtc) {
                let _ = h.disable(&d.card);
            }
        }
        frames::DIRECT_MHZ.store(d.routes[0].refresh(), Ordering::Relaxed);
        d.heads = heads;
        self.frame_damage = None;
        self.repaint = true;
        self.refresh_input_focus(true);
        Ok(())
    }
}

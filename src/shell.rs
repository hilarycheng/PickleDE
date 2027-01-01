use crate::{ClientState, ServerState, output_size, tree::Rect};
use smithay::wayland::shell::xdg::{
    PopupSurface, PositionerState, SurfaceCachedState, XdgPopupSurfaceData,
};
use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    delegate_layer_shell, delegate_session_lock, delegate_viewporter, delegate_xdg_activation,
    desktop::{PopupKind, find_popup_root_surface},
    reexports::wayland_server::{
        DisplayHandle, Resource,
        protocol::{wl_output::WlOutput, wl_surface::WlSurface},
    },
    utils::{Logical, Point, SERIAL_COUNTER},
    wayland::{
        compositor::with_states,
        session_lock::{LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker},
        shell::wlr_layer::{
            Anchor, ExclusiveZone, KeyboardInteractivity, Layer, LayerSurface,
            LayerSurfaceCachedState, WlrLayerShellHandler, WlrLayerShellState,
        },
        viewporter::ViewporterState,
        xdg_activation::{
            XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
        },
    },
};
use std::{
    process::Child,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

#[derive(Clone, PartialEq)]
pub struct View {
    pub surface: WlSurface,
    pub rect: Rect,
    pub origin: Point<i32, Logical>,
    pub border: Option<crate::effects::Border>,
    pub exclusive: bool,
    pub click_through: bool,
    panel_keyboard: Option<KeyboardInteractivity>,
}
impl View {
    pub fn new(surface: &WlSurface, rect: Rect, exclusive: bool) -> Self {
        Self {
            surface: surface.clone(),
            rect,
            origin: rect.loc,
            border: None,
            exclusive,
            click_through: false,
            panel_keyboard: None,
        }
    }
}

#[derive(PartialEq)]
enum LockerRecovery {
    Available,
    Delay(Instant),
    Requested,
    Spent,
}

pub struct Shell {
    pub menus: Vec<PopupSurface>,
    activation: XdgActivationState,
    layers: WlrLayerShellState,
    panels: Vec<(LayerSurface, usize)>,
    pub hover_notice: Option<WlSurface>,
    notices: Vec<(WlSurface, Option<Instant>)>,
    pub animating_notice: bool,
    manager: SessionLockManagerState,
    surfaces: Vec<(LockSurface, usize)>,
    pub locked: bool,
    pub lock_confirmed: bool,
    pub locker: Option<Child>,
    recovery: LockerRecovery,
    pub pending: Option<SessionLocker>,
    pub views: Vec<View>,
    pub background_count: usize,
    pub gaming_outputs: [bool; crate::desktop::MAX_OUTPUTS],
    pub last_input: Instant,
    pub blank: bool,
    pub retry: Option<Instant>,
}
impl Shell {
    pub fn new(dh: &DisplayHandle) -> Self {
        ViewporterState::new::<ServerState>(dh);
        dh.create_global::<ServerState,smithay::reexports::wayland_protocols_wlr::screencopy::v1::server::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,_>(3,());
        Self {
            layers: WlrLayerShellState::new::<ServerState>(dh),
            activation: XdgActivationState::new::<ServerState>(dh),
            menus: Vec::new(),
            panels: Vec::new(),
            hover_notice: None,
            notices: Vec::new(),
            animating_notice: false,
            manager: SessionLockManagerState::new::<ServerState, _>(dh, |client| {
                client
                    .get_data::<ClientState>()
                    .is_some_and(|s| s.locker.load(Ordering::Acquire))
            }),
            surfaces: Vec::new(),
            locked: false,
            lock_confirmed: false,
            locker: None,
            recovery: LockerRecovery::Available,
            pending: None,
            views: Vec::new(),
            background_count: 0,
            gaming_outputs: [false; crate::desktop::MAX_OUTPUTS],
            last_input: Instant::now(),
            blank: false,
            retry: None,
        }
    }
    pub fn locker_exited(&mut self) {
        self.locker = None;
        if self.locked && self.recovery == LockerRecovery::Available {
            // Let an unlock queued before process exit reach the display first.
            self.recovery = LockerRecovery::Delay(Instant::now());
        }
    }

    pub fn exclusive(&self) -> Option<WlSurface> {
        self.views
            .iter()
            .rev()
            .find(|v| v.exclusive)
            .map(|v| v.surface.clone())
    }

    pub fn passive_panel(&self, surface: &WlSurface) -> bool {
        self.views
            .iter()
            .any(|v| &v.surface == surface && v.panel_keyboard == Some(KeyboardInteractivity::None))
    }
}
fn mapped(s: &WlSurface) -> bool {
    with_renderer_surface_state(s, |state| state.view().is_some()).unwrap_or_default()
}

// The client can keep its popup surface alive after popup_done.
#[derive(Default)]
struct Dismissed(std::cell::Cell<bool>);

pub(super) fn menu_dismissed(popup: &PopupSurface) -> bool {
    with_states(popup.wl_surface(), |s| {
        s.data_map.get::<Dismissed>().is_some_and(|d| d.0.get())
    })
}

pub(super) fn dismiss_menu(popup: &PopupSurface) {
    if popup.alive()
        && !with_states(popup.wl_surface(), |s| {
            s.data_map.get_or_insert(Dismissed::default).0.replace(true)
        })
    {
        popup.send_popup_done();
    }
}

impl WlrLayerShellHandler for ServerState {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.shell.layers
    }
    fn new_layer_surface(
        &mut self,
        surface: LayerSurface,
        output: Option<WlOutput>,
        _: Layer,
        namespace: String,
    ) {
        let head = self
            .bound_outputs
            .iter()
            .find(|(_, o)| Some(o) == output.as_ref())
            .map_or(self.desktop.assigned[self.desktop.active], |(i, _)| *i);
        if namespace == "picklede-notifications"
            && let Some(child) = self.plugins.get("notifications")
            && surface
                .wl_surface()
                .client()
                .and_then(|c| c.get_credentials(&self.handle).ok())
                .is_some_and(|cred| cred.pid as u32 == child.child.id())
        {
            self.shell
                .notices
                .push((surface.wl_surface().clone(), None));
        }
        self.shell.panels.push((surface, head));
    }
    fn layer_destroyed(&mut self, surface: LayerSurface) {
        self.shell
            .notices
            .retain(|(s, _)| s != surface.wl_surface());
        self.shell.panels.retain(|(s, _)| s != &surface);
        self.repaint = true;
    }
}

const ATTENTION_LIFETIME: Duration = Duration::from_secs(5);

impl XdgActivationHandler for ServerState {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.shell.activation
    }

    fn token_created(&mut self, _: XdgActivationToken, data: XdgActivationTokenData) -> bool {
        if self.shell.locked || data.app_id.as_ref().is_some_and(|id| id.len() > 256) {
            return false;
        }
        // Bound pending requests without a periodic wakeup.
        let mut client_count = 0;
        let mut total = 0;
        self.shell.activation.retain_tokens(|_, existing| {
            if existing.timestamp.elapsed() >= ATTENTION_LIFETIME {
                return false;
            }
            total += 1;
            client_count += usize::from(existing.client_id == data.client_id);
            true
        });
        total < 64 && client_count < 8
    }

    fn request_activation(
        &mut self,
        token: XdgActivationToken,
        data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        self.shell.activation.remove_token(&token);
        // Activation requests can light the workspace button, never change focus or placement.
        if !self.shell.locked
            && data.timestamp.elapsed() < ATTENTION_LIFETIME
            && self.decorations.owner.as_ref() != Some(&surface)
            && let Some((id, _)) = self
                .windows
                .iter()
                .find(|(_, top)| top.wl_surface() == &surface)
            && self.desktop.locate(*id).is_some()
        {
            self.repaint |= self.urgent.insert(*id);
        }
    }
}

impl SessionLockHandler for ServerState {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.shell.manager
    }
    fn lock(&mut self, confirmation: SessionLocker) {
        if self.shell.locked {
            if self.shell.recovery != LockerRecovery::Requested || self.shell.locker.is_none() {
                return;
            }
            self.shell.recovery = LockerRecovery::Spent;
            self.shell.surfaces.clear();
        }
        self.isolate();
        self.shell.pending = Some(confirmation);
    }
    fn unlock(&mut self) {
        if !self.shell.lock_confirmed {
            return;
        }
        self.reset_lock_keyboard();
        if let Some(host) = &mut self.host {
            host.discard_scroll();
            host.set_cursor(smithay::input::pointer::CursorImageStatus::default_named());
        }
        #[cfg(feature = "standalone")]
        if let Some(direct) = &mut self.direct {
            direct
                .cursor
                .set(smithay::input::pointer::CursorImageStatus::default_named());
        }
        self.shell.locked = false;
        self.shell.recovery = LockerRecovery::Available;
        self.shell.lock_confirmed = false;
        self.shell.pending = None;
        self.shell.surfaces.clear();
        self.shell.views.clear();
        self.activity();
        self.recorder.resume_trace();
        self.focus_window();
    }
    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        if !self.shell.locked {
            return;
        }
        if let Some((head, _)) = self.bound_outputs.iter().find(|(_, o)| o == &output) {
            let (width, height) = output_size();
            surface.with_pending_state(|s| s.size = Some((width as u32, height as u32).into()));
            self.shell.surfaces.push((surface, *head));
        }
    }
}

fn axis(length: i32, desired: i32, start: bool, end: bool, before: i32, after: i32) -> (i32, i32) {
    let before = before.clamp(0, length - 1);
    let after = after.clamp(0, length - 1 - before);
    let available = length - before - after;
    let size = if desired == 0 {
        available
    } else {
        desired.clamp(1, available)
    };
    let delta = match (start, end) {
        (true, false) => 0,
        (false, true) => available - size,
        _ => (available - size) / 2,
    };
    (before + delta, size)
}

fn panel_rect(data: LayerSurfaceCachedState) -> Rect {
    let a = data.anchor;
    let m = data.margin;
    let (width, height) = output_size();
    let (x, w) = axis(
        width,
        data.size.w,
        a.contains(Anchor::LEFT),
        a.contains(Anchor::RIGHT),
        m.left,
        m.right,
    );
    let (y, h) = axis(
        height,
        data.size.h,
        a.contains(Anchor::TOP),
        a.contains(Anchor::BOTTOM),
        m.top,
        m.bottom,
    );
    Rect::new((x, y).into(), (w, h).into())
}

impl ServerState {
    pub(super) fn new_menu(&self, popup: &PopupSurface, position: PositionerState) {
        with_states(popup.wl_surface(), |s| {
            if let Some(dismissed) = s.data_map.get::<Dismissed>() {
                dismissed.0.set(false);
            }
        });
        self.position_menu(popup, position);
    }

    fn menu_window(&self, surface: &WlSurface) -> Option<(crate::tree::Id, usize)> {
        let id = self
            .windows
            .iter()
            .find(|(_, w)| w.wl_surface() == surface)
            .map(|(id, _)| *id)
            .or_else(|| {
                self.x11
                    .views
                    .iter()
                    .find(|(_, v)| &v.surface == surface)
                    .map(|(id, _)| *id)
            })?;
        Some((id, self.desktop.locate(id)?))
    }

    // A menu can span several tiles. Its root window determines the output and any region lock.
    fn menu_area(&self, popup: &PopupSurface) -> Option<(Rect, bool)> {
        let root = find_popup_root_surface(&PopupKind::Xdg(popup.clone())).ok()?;
        let (mut area, index, tiled) = if let Some((id, ws)) = self.menu_window(&root) {
            let space = &self.desktop.spaces[ws];
            let index = self.desktop.assigned[ws];
            let area = self
                .placement
                .group(id)
                .and_then(|g| g.region)
                .unwrap_or_else(|| {
                    if space.fullscreen == Some(id) {
                        Rect::from_size(output_size().into())
                    } else {
                        self.work_area(index)
                    }
                });
            (area, index, !space.floating(id))
        } else {
            let (_, index) = self
                .shell
                .panels
                .iter()
                .find(|(s, _)| s.wl_surface() == &root)?;
            (Rect::from_size(output_size().into()), *index, false)
        };
        area.loc += Point::from(self.desktop.origin(index));
        Some((area, tiled))
    }

    pub fn position_menu(&self, popup: &PopupSurface, position: PositionerState) {
        let parent = popup
            .get_parent_surface()
            .and_then(|s| self.shell.views.iter().find(|v| v.surface == s));
        let rect = if let Some(parent) = parent
            && let Some((mut area, _)) = self.menu_area(popup)
        {
            area.loc -= parent.rect.loc;
            position.get_unconstrained_geometry(area)
        } else {
            position.get_geometry()
        };
        popup.with_pending_state(|s| {
            s.positioner = position;
            s.geometry = rect;
        });
    }

    fn add_menus(&self, views: &mut Vec<View>) {
        let popups = self.xdg_shell.popup_surfaces();
        for popup in popups {
            if !popup.alive()
                || menu_dismissed(popup)
                || !mapped(popup.wl_surface())
                || !popup.ensure_configured()
            {
                continue;
            }
            let Some(parent_index) = popup
                .get_parent_surface()
                .and_then(|s| views.iter().position(|v| v.surface == s))
            else {
                continue;
            };
            let parent = &views[parent_index];
            let (mut rect, offset) = with_states(popup.wl_surface(), |s| {
                let rect = s
                    .data_map
                    .get::<XdgPopupSurfaceData>()
                    .unwrap()
                    .lock()
                    .unwrap()
                    .current
                    .geometry;
                let offset = s
                    .cached_state
                    .get::<SurfaceCachedState>()
                    .current()
                    .geometry
                    .map(|g| g.loc)
                    .unwrap_or_default();
                (rect, offset)
            });
            rect.loc += parent.rect.loc;
            let Some((bounds, tiled)) = self.menu_area(popup) else {
                continue;
            };
            let mut view = View::new(popup.wl_surface(), crate::space::fit(rect, bounds), false);
            // A pointer-only panel and its popups leave typing and clipboard focus with the app.
            if parent.panel_keyboard == Some(KeyboardInteractivity::None) {
                view.panel_keyboard = parent.panel_keyboard;
            }
            view.origin -= offset;
            // A tiled menu can overlap its neighbors. Floating windows and overlays stay above it.
            let index = views
                .iter()
                .enumerate()
                .skip(parent_index + 1)
                .find(|(_, v)| {
                    if popups.iter().any(|p| p.wl_surface() == &v.surface) {
                        return false;
                    }
                    !tiled
                        || self
                            .menu_window(&v.surface)
                            .is_none_or(|(id, ws)| self.desktop.spaces[ws].floating(id))
                })
                .map_or(views.len(), |(index, _)| index);
            views.insert(index, view);
        }
    }

    pub fn isolate(&mut self) {
        if let Err(error) = self.restore_outputs() {
            eprintln!("PickleDE: failed to restore outputs on lock: {error}");
        }
        self.menu_press = None;
        self.menu_key = None;
        self.decorations.pressed = None;
        self.shell.activation.retain_tokens(|_, _| false);
        for menu in self.shell.menus.drain(..).rev() {
            dismiss_menu(&menu);
        }
        self.clipboard.cancel_transfers(&self.handle);
        self.x11.pending_focus = None;
        self.revoke_sharing();
        crate::gpu_trace::stop();
        self.shell.locked = true;
        self.shell.lock_confirmed = false;
        self.frame_damage = None;
        #[cfg(feature = "standalone")]
        if let Some(direct) = &mut self.direct {
            direct.begin_lock();
        }
        self.shell.views.clear();
        if let Some(clock) = &mut self.frames {
            clock.visible.clear();
            clock.cursor = None;
        }
        self.reset_lock_keyboard();
        if let Some(host) = &mut self.host {
            host.discard_scroll();
            host.set_cursor(smithay::input::pointer::CursorImageStatus::Hidden);
        }
        self.refresh_input_focus(true);
        self.repaint = true;
    }

    pub fn confirm_lock(&mut self) {
        if let Some(confirmation) = self.shell.pending.take() {
            confirmation.lock();
            self.shell.lock_confirmed = true;
        }
    }

    pub fn start_locker(&mut self) -> Result<(), String> {
        if self.shell.locker.is_some()
            || (self.shell.locked && self.shell.recovery != LockerRecovery::Requested)
        {
            return Err("locker is already active".into());
        }
        // Keep the lock surface opaque. Only pass the validated palette background.
        let [r, g, b] = self
            .config
            .theme
            .as_ref()
            .map_or([28, 26, 25], |theme| theme.base);
        let color = format!("{r:02x}{g:02x}{b:02x}");
        self.shell.locker = Some(self.launch(&["picklede-lock".into(), "-c".into(), color])?);
        Ok(())
    }

    pub fn activity(&mut self) {
        self.shell.last_input = Instant::now();
        if self.shell.blank {
            self.shell.blank = false;
            self.repaint = true
        }
    }

    pub fn idle(&mut self) {
        let now = Instant::now();
        self.expire_outputs(now);
        self.access.sessions.expire(now);
        // Descendants outside the child list do not send us SIGCHLD.
        self.prune_launches();
        if let LockerRecovery::Delay(since) = self.shell.recovery
            && since.elapsed() >= Duration::from_millis(250)
        {
            self.shell.recovery = LockerRecovery::Requested;
            if let Err(error) = self.start_locker() {
                self.shell.recovery = LockerRecovery::Spent;
                eprintln!("replacement locker: {error}");
            }
        }
        let elapsed = self.shell.last_input.elapsed().as_secs();
        let (lock, blank) = self
            .preferences
            .as_ref()
            .map(|p| (p.idle_lock, p.idle_blank))
            .unwrap_or((self.config.idle_lock, self.config.idle_blank));
        if !self.shell.locked
            && lock > 0
            && elapsed >= lock
            && self.shell.locker.is_none()
            && self
                .shell
                .retry
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
        {
            self.shell.retry = Some(Instant::now());
            if let Err(e) = self.start_locker() {
                eprintln!("idle lock: {e}")
            }
        }
        if self.shell.locked && blank > 0 && elapsed >= blank && !self.shell.blank {
            self.shell.blank = true;
            self.repaint = true;
        }
    }

    pub fn configure_panel(&self, surface: &WlSurface) {
        if let Some((panel, _)) = self
            .shell
            .panels
            .iter()
            .find(|(p, _)| p.wl_surface() == surface)
        {
            let rect = panel_rect(with_states(surface, |s| {
                *s.cached_state.get::<LayerSurfaceCachedState>().current()
            }));
            panel.with_pending_state(|s| s.size = Some(rect.size));
            panel.send_pending_configure();
        }
    }

    pub fn update_views(&mut self) -> bool {
        let mut views = Vec::new();
        self.shell.background_count = 0;
        let output = output_size();
        // A region-locked game can leave other windows on the same output visible.
        let mut gaming = [false; crate::desktop::MAX_OUTPUTS];
        if self.config.gaming_mode && !self.shell.locked && !self.shell.blank {
            for (i, &ws) in self.desktop.visible.iter().enumerate() {
                if let Some(id) = self.desktop.spaces[ws].fullscreen {
                    gaming[i] = self
                        .placement
                        .group(id)
                        .and_then(|group| group.region)
                        .is_none_or(|region| region == Rect::from_size(output.into()));
                }
            }
        }
        if gaming != self.shell.gaming_outputs {
            // The wallpaper can change behind an unchanged transparent client.
            self.frame_damage = None;
            self.shell.gaming_outputs = gaming;
        }
        if self.shell.locked {
            self.shell.surfaces.retain(|(s, _)| s.alive());
            for (s, i) in &self.shell.surfaces {
                if mapped(s.wl_surface()) {
                    let rect = Rect::new(self.desktop.origin(*i).into(), output.into());
                    views.push(View::new(s.wl_surface(), rect, true));
                }
            }
        } else {
            let mut upper = Vec::new();
            let mut backgrounds = 0;
            self.shell.panels.retain(|(s, i)| {
                if s.alive() && *i >= self.desktop.visible.len() {
                    s.send_close()
                }
                s.alive() && *i < self.desktop.visible.len()
            });
            for (s, i) in &self.shell.panels {
                if !mapped(s.wl_surface()) || !s.ensure_configured() {
                    continue;
                }
                let data = with_states(s.wl_surface(), |st| {
                    *st.cached_state.get::<LayerSurfaceCachedState>().current()
                });
                // Excluded surfaces stop receiving frame callbacks until this output resumes.
                if gaming[*i]
                    && matches!(data.layer, Layer::Background | Layer::Bottom)
                    && data.keyboard_interactivity == KeyboardInteractivity::None
                {
                    continue;
                }
                if data.layer == Layer::Top
                    && matches!(data.exclusive_zone, ExclusiveZone::Exclusive(_))
                    && data.keyboard_interactivity != KeyboardInteractivity::Exclusive
                    && let Some(id) = self.desktop.spaces[self.desktop.visible[*i]].fullscreen
                    && self
                        .placement
                        .group(id)
                        .and_then(|group| group.region)
                        .is_none_or(|region| region.size == output.into())
                {
                    continue;
                }
                let mut rect = panel_rect(data);
                let notice = self
                    .shell
                    .notices
                    .iter()
                    .any(|(surface, _)| surface == s.wl_surface());
                if notice
                    && self.desktop.spaces[self.desktop.visible[*i]]
                        .fullscreen
                        .is_none()
                {
                    rect = crate::space::fit(rect, self.work_area(*i));
                }
                rect.loc += Point::from(self.desktop.origin(*i));
                let mut view = View::new(
                    s.wl_surface(),
                    rect,
                    !notice && data.keyboard_interactivity == KeyboardInteractivity::Exclusive,
                );
                view.click_through = notice;
                view.panel_keyboard = Some(if notice {
                    KeyboardInteractivity::None
                } else {
                    data.keyboard_interactivity
                });
                if data.layer == Layer::Background {
                    // GNOME can replace its wallpaper after a bottom-layer panel has mapped.
                    views.insert(backgrounds, view);
                    backgrounds += 1;
                } else if data.layer == Layer::Bottom {
                    views.push(view)
                } else {
                    upper.push((if data.layer == Layer::Overlay { 1 } else { 0 }, view))
                }
            }
            self.shell.background_count = views.len();
            // Merge both protocols in scene order for rendering and pointer hit testing.
            let mut x11 = self.x11.views.iter().map(|(_, view)| view.clone());
            let mut consumed = 0;
            for tile in &self.tiles {
                if tile.x11_before > consumed {
                    views.extend(x11.by_ref().take(tile.x11_before - consumed));
                    consumed = tile.x11_before;
                }
                let mut view = View::new(tile.toplevel.wl_surface(), tile.rect, false);
                view.origin = tile.origin;
                view.border = tile.border;
                views.push(view);
            }
            views.extend(x11);
            self.x11.add_overlays(&mut views);
            upper.sort_by_key(|(layer, _)| *layer);
            views.extend(upper.into_iter().map(|(_, v)| v));
            self.add_menus(&mut views);
            // A grab can precede the popup's first buffer. Its parent must already be visible.
            if let Some(index) = self.shell.menus.iter().position(|menu| {
                !menu.alive()
                    || !menu
                        .get_parent_surface()
                        .is_some_and(|parent| views.iter().any(|view| view.surface == parent))
                    || (self
                        .shell
                        .views
                        .iter()
                        .any(|view| &view.surface == menu.wl_surface())
                        && !views.iter().any(|view| &view.surface == menu.wl_surface()))
            }) {
                for menu in self.shell.menus.drain(index..).rev() {
                    dismiss_menu(&menu);
                }
            }
            if let Some(popup) = self
                .clipboard
                .popup
                .as_ref()
                .filter(|p| p.alive() && mapped(p.wl_surface()))
                && let Some(parent) = popup
                    .get_parent()
                    .and_then(|p| views.iter().find(|v| v.surface == p.surface))
            {
                let cursor = popup.text_input_rectangle();
                let bbox =
                    smithay::desktop::utils::bbox_from_surface_tree(popup.wl_surface(), (0, 0));
                let mut rect = Rect::new(parent.origin + cursor.loc, bbox.size);
                rect.loc.y = rect.loc.y.saturating_add(cursor.size.h);
                views.push(View::new(
                    popup.wl_surface(),
                    crate::space::fit(rect, Rect::from_size(self.desktop.size().into())),
                    false,
                ))
            }
        }
        if let Some((surface, clip, dy)) = self.reveal_clip()
            && let Some(view) = views.iter_mut().find(|view| view.surface == surface)
        {
            view.rect = clip;
            view.origin.y += dy;
        }
        self.shell.animating_notice = false;
        let duration = Duration::from_millis(self.config.effects.duration_ms.into());
        for (surface, start) in &mut self.shell.notices {
            let Some(view) = views.iter_mut().find(|v| v.surface == *surface) else {
                *start = None;
                continue;
            };
            let elapsed = start.get_or_insert_with(Instant::now).elapsed();
            if !self.config.notification_motion
                || elapsed >= duration
                || self.shell.locked
                || self.shell.blank
                || self.config.effects.animation == crate::config::Animation::Off
            {
                continue;
            }
            if !self.decorations.timer {
                let Some(clock) = &self.frames else { continue };
                if clock
                    .schedule_reveal((duration - elapsed).min(Duration::from_millis(16)))
                    .is_err()
                {
                    continue;
                }
                self.decorations.timer = true;
            }
            self.shell.animating_notice = true;
            let (clip, dy) = crate::effects::opening_view(
                view.rect,
                crate::config::Animation::SlideUp,
                elapsed,
                duration,
            );
            view.rect = clip;
            view.origin.y += dy;
        }
        // Moving a toast must not synthesize pointer motion on the window below.
        let changed = views.iter().filter(|v| !v.click_through).ne(self
            .shell
            .views
            .iter()
            .filter(|v| !v.click_through));
        let restore = self.shell.exclusive().is_some()
            || (changed
                && self.keyboard.current_focus().is_some_and(|focus| {
                    // An on-demand panel can release keyboard input or disappear.
                    let on_demand = |v: &View| {
                        v.surface == focus
                            && v.panel_keyboard == Some(KeyboardInteractivity::OnDemand)
                    };
                    self.shell.views.iter().any(on_demand) && !views.iter().any(on_demand)
                }));
        let lost_notice = self
            .shell
            .hover_notice
            .as_ref()
            .is_some_and(|s| !views.iter().any(|v| v.click_through && &v.surface == s));
        if lost_notice {
            self.shell.hover_notice = None;
        }
        self.shell.views = views;
        if let Some(surface) = self.shell.exclusive() {
            if self.keyboard.current_focus().as_ref() != Some(&surface) {
                self.keyboard
                    .clone()
                    .set_focus(self, Some(surface), SERIAL_COUNTER.next_serial());
            }
        } else if (restore || lost_notice) && !self.shell.locked {
            self.focus_window()
        }
        changed || lost_notice
    }
}
impl ServerState {
    pub fn work_area(&self, index: usize) -> Rect {
        let mut area = Rect::from_size(output_size().into());
        for (s, i) in &self.shell.panels {
            if index != *i || !s.alive() || !mapped(s.wl_surface()) {
                continue;
            }
            let d = with_states(s.wl_surface(), |st| {
                *st.cached_state.get::<LayerSurfaceCachedState>().current()
            });
            let ExclusiveZone::Exclusive(value) = d.exclusive_zone else {
                continue;
            };
            let side = d.anchor;
            for (edge, opposite, horizontal) in [
                (Anchor::TOP, Anchor::BOTTOM, false),
                (Anchor::BOTTOM, Anchor::TOP, false),
                (Anchor::LEFT, Anchor::RIGHT, true),
                (Anchor::RIGHT, Anchor::LEFT, true),
            ] {
                if side.contains(edge) && !side.contains(opposite) {
                    let n = if horizontal {
                        &mut area.size.w
                    } else {
                        &mut area.size.h
                    };
                    let inset = (value.min(*n as u32 - 1)) as i32;
                    *n -= inset;
                    if edge == Anchor::TOP {
                        area.loc.y += inset
                    }
                    if edge == Anchor::LEFT {
                        area.loc.x += inset
                    }
                    break;
                }
            }
        }
        area
    }
}
delegate_layer_shell!(ServerState);
delegate_session_lock!(ServerState);
delegate_viewporter!(ServerState);
delegate_xdg_activation!(ServerState);

#[cfg(test)]
impl Shell {
    // Socket-pair test clients have no plugin process. Mark their overlay after
    // layer creation, at the same boundary as the production PID check.
    pub(crate) fn register_test_notice(&mut self) {
        let surface = self.panels.last().unwrap().0.wl_surface().clone();
        self.notices.push((surface, None));
    }
}

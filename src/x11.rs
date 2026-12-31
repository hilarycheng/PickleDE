mod startup;

use crate::{
    ServerState,
    shell::View,
    tree::{Id, Rect},
};
use calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction, generic::Generic};
use smithay::{
    delegate_xwayland_shell,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge as Edge,
        wayland_server::{Display, DisplayHandle, protocol::wl_surface::WlSurface},
        x11rb::{
            self,
            connection::Connection,
            protocol::xproto::{ConnectionExt, InputFocus},
            rust_connection::RustConnection,
        },
    },
    wayland::xwayland_shell::{XWaylandShellHandler, XWaylandShellState},
    xwayland::{
        X11Surface, X11Wm, XWayland, XwmHandler,
        xwm::{Reorder, ResizeEdge, WmWindowProperty, WmWindowType, XwmId},
    },
};
use std::{
    collections::BTreeSet,
    ffi::OsString,
    os::fd::AsFd,
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant},
};

type Outer = LoopHandle<'static, (Display<ServerState>, ServerState)>;
struct Sources {
    server: XWayland,
    dispatch: calloop::RegistrationToken,
    startup: Option<calloop::RegistrationToken>,
}

pub struct X11 {
    pub enabled: Option<bool>,
    pub event_loop: Option<Outer>,
    sources: Option<Sources>,
    starting: Option<(
        Instant,
        smithay::reexports::wayland_server::backend::ClientId,
    )>,
    shell: XWaylandShellState,
    empty_shell: XWaylandShellState,
    wm: Option<X11Wm>,
    focus: Option<Arc<RustConnection>>,
    pub pending_focus: Option<Id>,
    pub display: Option<String>,
    pub dri3: Option<bool>,
    pub windows: Vec<(Id, X11Surface)>,
    pub waiting: Vec<(X11Surface, Instant)>,
    pub views: Vec<(Id, View)>,
    visible_stack: Vec<Id>,
    popups: Vec<X11Surface>,
    focused_popup: Option<u32>,
}
impl X11 {
    pub fn new(dh: &DisplayHandle) -> Self {
        let shell = XWaylandShellState::new::<ServerState>(dh);
        Self {
            enabled: None,
            event_loop: None,
            sources: None,
            starting: None,
            empty_shell: shell.clone(),
            shell,
            wm: None,
            focus: None,
            pending_focus: None,
            display: None,
            dri3: None,
            windows: Vec::new(),
            waiting: Vec::new(),
            views: Vec::new(),
            visible_stack: Vec::new(),
            popups: Vec::new(),
            focused_popup: None,
        }
    }
    pub fn status(&self) -> &'static str {
        if self.enabled != Some(true) {
            "disabled"
        } else if self.display.is_some() {
            "running"
        } else if self.starting.is_some() || self.wm.is_some() {
            "starting"
        } else {
            "failed"
        }
    }

    fn release_sources(&mut self) {
        if let (Some(handle), Some(sources)) = (&self.event_loop, self.sources.take()) {
            handle.remove(sources.dispatch);
            if let Some(token) = sources.startup {
                handle.remove(token);
            }
        }
    }

    pub fn window(&self, id: Id) -> Option<&X11Surface> {
        self.windows.iter().find(|(i, _)| *i == id).map(|(_, w)| w)
    }
    pub fn activate(
        &mut self,
        focused: Option<&WlSurface>,
        urgent: &mut BTreeSet<Id>,
        desktop: &crate::desktop::Desktop,
        rules: &[crate::placement::Rule],
        locked: bool,
    ) -> bool {
        let popup = focused.and_then(|s| self.popup(s));
        let owner = popup.and_then(|w| self.popup_owner(w));
        self.focused_popup = popup.map(X11Surface::window_id);
        let mut target = self.focused_popup;
        for (id, window) in &self.windows {
            let active = owner == Some(*id)
                || (focused.is_some() && window.wl_surface().as_ref() == focused);
            if active {
                urgent.remove(id);
                target.get_or_insert(window.window_id());
            }
            let was_active = window.is_activated();
            let activated = active
                || (was_active
                    && !locked
                    && desktop.keep_activation(*id, rules, || window.class()));
            if was_active != activated {
                let _ = window.set_activated(activated);
            }
        }
        if let Some(conn) = &self.focus {
            // Clearing Wayland focus alone does not send FocusOut inside XWayland.
            let _ = conn.set_input_focus(
                InputFocus::NONE,
                target.unwrap_or(x11rb::NONE),
                x11rb::CURRENT_TIME,
            );
            let _ = conn.flush();
        }
        target.is_some()
    }
    pub fn layout(&mut self, id: Id, rect: Rect, fullscreen: bool) {
        let Some(w) = self.window(id) else { return };
        if w.geometry() != rect {
            let _ = w.configure(rect);
        }
        if w.is_fullscreen() != fullscreen {
            let _ = w.set_fullscreen(fullscreen);
        }
        if let Some(surface) = w.wl_surface() {
            self.views.push((id, View::new(&surface, rect, false)))
        }
    }
    pub fn sync_stack(&mut self) {
        // X11 hit testing includes mapped windows hidden on other workspaces.
        // Raise visible clients in paint order, including floats above focused tiles.
        let Some(wm) = self.wm.as_mut() else { return };
        let ids = || self.views.iter().map(|(id, _)| *id);
        if self.visible_stack.iter().copied().eq(ids()) {
            return;
        }
        self.visible_stack.clear();
        if self.windows.len() > 1 {
            for id in ids() {
                if let Some((_, window)) = self.windows.iter().find(|(i, _)| *i == id)
                    && let Err(error) = wm.raise_window(window)
                {
                    eprintln!("X11 stacking: {error}");
                    return;
                }
            }
        }
        self.visible_stack.extend(ids());
    }

    fn popup(&self, surface: &WlSurface) -> Option<&X11Surface> {
        self.popups
            .iter()
            .find(|w| w.wl_surface().as_ref() == Some(surface))
    }

    pub fn popup_focused(&self) -> bool {
        self.focused_popup.is_some()
    }

    fn popup_owner(&self, popup: &X11Surface) -> Option<Id> {
        let mut parent = popup.is_transient_for()?;
        // WM_TRANSIENT_FOR can refer to a submenu. Bound traversal even for circular hints.
        for _ in 0..self.popups.len() {
            if let Some((id, _)) = self.windows.iter().find(|(_, w)| w.window_id() == parent) {
                return Some(*id);
            }
            parent = self
                .popups
                .iter()
                .find(|w| w.window_id() == parent)?
                .is_transient_for()?;
        }
        None
    }

    pub fn popup_input(&self, surface: &WlSurface) -> Option<(Option<Id>, bool)> {
        let popup = self.popup(surface)?;
        // Menus and tooltips use the owner's keyboard. Some unmanaged dialogs accept typing.
        let accepts_keys = matches!(
            popup.window_type(),
            Some(WmWindowType::Dialog | WmWindowType::Normal | WmWindowType::Toolbar)
        ) && popup.hints().and_then(|h| h.input) != Some(false);
        Some((self.popup_owner(popup), accepts_keys))
    }

    pub fn add_overlays(&self, views: &mut Vec<View>) {
        // Insert in reverse order so the newest sibling stays above earlier menus.
        let mut independent = 0;
        for popup in self.popups.iter().rev() {
            let Some(surface) = popup.wl_surface() else {
                continue;
            };
            let index = if let Some(owner) = self.popup_owner(popup) {
                let Some((_, view)) = self.views.iter().find(|(id, _)| *id == owner) else {
                    // Never draw a menu for a hidden workspace or inactive tab.
                    continue;
                };
                let Some(parent) = views.iter().position(|v| v.surface == view.surface) else {
                    continue;
                };
                parent + 1
            } else {
                let index = views.len() - independent;
                independent += 1;
                index
            };
            views.insert(index, View::new(&surface, popup.geometry(), false));
        }
    }
}

fn can_accelerate(imports: bool, software: Option<&str>, no_glamor: Option<&str>) -> bool {
    let enabled = |v: &str| {
        ["1", "true", "yes", "on"]
            .iter()
            .any(|flag| v.eq_ignore_ascii_case(flag))
    };
    imports && !software.is_some_and(enabled) && !no_glamor.is_some_and(enabled)
}

fn server_environment(
    accelerated: bool,
    lookup: impl Fn(&str) -> Option<OsString>,
) -> Vec<(&'static str, OsString)> {
    if !accelerated {
        return vec![
            ("XWAYLAND_NO_GLAMOR", "1".into()),
            ("LIBGL_ALWAYS_SOFTWARE", "1".into()),
        ];
    }
    // Smithay starts with a clean environment. Share only the session's GL driver
    // selection with the server, never client Vulkan overrides or loader hooks.
    [
        "LD_LIBRARY_PATH",
        "LIBGL_DRIVERS_PATH",
        "GBM_BACKENDS_PATH",
        "__EGL_VENDOR_LIBRARY_FILENAMES",
        "__GLX_VENDOR_LIBRARY_NAME",
    ]
    .into_iter()
    .filter_map(|key| lookup(key).filter(|v| !v.is_empty()).map(|v| (key, v)))
    .collect()
}

#[test]
fn xwayland_keeps_the_gpu_path_open_when_import_is_available() {
    assert!(can_accelerate(true, None, None));
    assert!(can_accelerate(true, Some("0"), Some("false")));
    assert!(!can_accelerate(false, None, None));
    assert!(!can_accelerate(true, Some("TRUE"), None));
    assert!(!can_accelerate(true, None, Some("1")));
    assert!(server_environment(true, |_| None).is_empty());
    assert!(server_environment(true, |_| Some(OsString::new())).is_empty());
    let fallback = server_environment(false, |_| Some("ignored".into()));
    assert_eq!(fallback.len(), 2);
    assert!(fallback.contains(&("LIBGL_ALWAYS_SOFTWARE", "1".into())));
    assert!(fallback.contains(&("XWAYLAND_NO_GLAMOR", "1".into())));
}

#[test]
fn xwayland_preserves_only_the_session_graphics_paths() {
    use std::os::unix::ffi::OsStringExt;
    let path = OsString::from_vec(b"/driver-\xff/lib:/driver/lib32".to_vec());
    let expected = [
        ("LD_LIBRARY_PATH", path),
        ("LIBGL_DRIVERS_PATH", "/driver/dri".into()),
        ("GBM_BACKENDS_PATH", "/driver/gbm".into()),
        (
            "__EGL_VENDOR_LIBRARY_FILENAMES",
            "/driver/vendor.json".into(),
        ),
        ("__GLX_VENDOR_LIBRARY_NAME", "mesa".into()),
    ];
    let env = server_environment(true, |key| {
        Some(
            expected
                .iter()
                .find(|(k, _)| *k == key)
                .map_or_else(|| "unrelated".into(), |(_, value)| value.clone()),
        )
    });
    assert_eq!(env, expected);
}

fn attach(
    handle: &Outer,
    dh: &DisplayHandle,
    accelerated: bool,
) -> Result<
    (
        Sources,
        smithay::reexports::wayland_server::backend::ClientId,
    ),
    Box<dyn std::error::Error>,
> {
    // Avoid the low-numbered displays normally used by desktop sessions.
    let start = 1000 + std::process::id() % 20000;
    let number = (start..start + 64)
        .find(|n| {
            [format!("/tmp/.X{n}-lock"), format!("/tmp/.X11-unix/X{n}")]
                .iter()
                .all(|path| {
                    std::fs::symlink_metadata(path)
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                })
        })
        .ok_or("no unused X11 display")?;
    let (server, client) = XWayland::spawn(
        dh,
        Some(number),
        server_environment(accelerated, |key| std::env::var_os(key)),
        false,
        Stdio::null(),
        Stdio::inherit(),
        |_| {},
    )?;
    let mut events = EventLoop::<ServerState>::try_new()?;
    let inner = events.handle().downgrade();
    let fd = events.as_fd().try_clone_to_owned()?;
    let client_id = client.id();
    // take_socket drains the pipe but also returns None at EOF. Edge triggering prevents
    // busy polling if the display pipe closes before the Wayland client disconnects.
    let ready = server.poll_fd().try_clone_to_owned()?;
    let startup = handle.insert_source(
        Generic::new(ready, Interest::READ, Mode::Edge),
        move |_, _, (_, state)| {
            let Some(sources) = &mut state.x11.sources else {
                return Ok(PostAction::Remove);
            };
            let socket = sources.server.take_socket();
            if matches!(socket, Ok(None)) {
                return Ok(PostAction::Continue);
            }
            sources.startup = None;
            state.x11.starting = None;
            let Ok(Some(x11_socket)) = socket else {
                eprintln!("XWayland startup failed");
                return Ok(PostAction::Remove);
            };
            let Some(inner) = inner.upgrade() else {
                return Ok(PostAction::Remove);
            };
            match startup::start(state, inner, x11_socket, client.clone(), number) {
                Ok(()) => {
                    if accelerated && state.x11.dri3 == Some(false) {
                        eprintln!("PickleDE XWayland: DRI3 unavailable. Check the render node and EGL driver.");
                    }
                    state.x11.display = Some(format!(":{number}"));
                    state.start_login_apps();
                    state.publish();
                }
                Err(error) => {
                    eprintln!("X11 window manager: {error}");
                    state.x11.dri3 = None;
                    state.x11.focus = None;
                    state.clipboard.x11.detach();
                    state.publish();
                }
            }
            Ok(PostAction::Remove)
        },
    )?;
    let dispatch = handle
        .insert_source(
            Generic::new(fd, Interest::READ, Mode::Level),
            move |_, _, (display, state)| {
                events
                    .dispatch(Some(Duration::ZERO), state)
                    .map_err(std::io::Error::other)?;
                state.render_if_needed().map_err(std::io::Error::other)?;
                display.flush_clients()?;
                Ok(PostAction::Continue)
            },
        )
        .inspect_err(|_| handle.remove(startup))?;
    Ok((
        Sources {
            server,
            dispatch,
            startup: Some(startup),
        },
        client_id,
    ))
}

impl XWaylandShellHandler for ServerState {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.x11.shell
    }
    fn surface_associated(&mut self, _: XwmId, _: WlSurface, window: X11Surface) {
        if self.config.effects.animation != crate::config::Animation::Off
            && let Some(&(id, _)) = self.x11.windows.iter().find(|(_, w)| *w == window)
        {
            self.begin_reveal(id);
        }
        if self.config.focus_on_map
            && self
                .desktop
                .current()
                .focus
                .and_then(|id| self.x11.window(id))
                == Some(&window)
        {
            self.focus_window();
        }
        self.repaint = true
    }
}

impl ServerState {
    pub fn start_xwayland(&mut self) -> Result<(), String> {
        if self.shell.locked {
            return Err("session locked".into());
        }
        if self.x11.status() != "failed" {
            return Err("XWayland must be enabled and stopped".into());
        }
        self.x11.release_sources();
        // A replacement XWayland restarts serials at one. Keep the registered global, but
        // never let an early X11 message pair a new window with a retired wl_surface.
        self.x11.shell = self.x11.empty_shell.clone();
        let handle = self
            .x11
            .event_loop
            .as_ref()
            .ok_or("XWayland event loop unavailable")?;
        // Smithay clears inherited environment variables before launching XWayland.
        let accelerated = can_accelerate(
            self.gpu.as_ref().is_some_and(|g| g.dmabuf.is_some()),
            std::env::var("LIBGL_ALWAYS_SOFTWARE").ok().as_deref(),
            std::env::var("XWAYLAND_NO_GLAMOR").ok().as_deref(),
        );
        let (sources, client) =
            attach(handle, &self.handle, accelerated).map_err(|e| e.to_string())?;
        self.x11.sources = Some(sources);
        self.x11.starting = Some((Instant::now(), client));
        Ok(())
    }

    pub fn check_xwayland(&mut self) {
        // Smithay's X11 source holds a strong handle to the inner event loop.
        // Drain its Closed event before dropping the loop after a late timeout.
        if self.x11.sources.is_none() || self.x11.wm.is_some() {
            return;
        }
        // A child that exits before writing its display number may never signal Ready or Error.
        if let Some((start, client)) = &self.x11.starting {
            if start.elapsed() < Duration::from_secs(12)
                && self
                    .handle
                    .backend_handle()
                    .get_client_data(client.clone())
                    .is_ok()
            {
                return;
            }
            self.x11.starting = None;
            eprintln!("XWayland did not complete startup");
        }
        // Drop the retired event loop and display lock outside their own callbacks.
        self.x11.release_sources();
    }

    pub(super) fn resolve_pending_x11(&mut self) {
        let mut i = 0;
        while i < self.x11.waiting.len() {
            let (window, end) = &self.x11.waiting[i];
            if Instant::now() >= *end || !window.class().is_empty() {
                let (window, _) = self.x11.waiting.remove(i);
                self.place_x11(window);
            } else {
                i += 1;
            }
        }
    }
    fn place_x11(&mut self, window: X11Surface) {
        let id = self.next_id;
        self.next_id += 1;
        if window.wl_surface().is_some() {
            self.begin_reveal(id);
        }
        let parent = window.is_transient_for().and_then(|wid| {
            self.x11
                .windows
                .iter()
                .find(|(_, w)| w.window_id() == wid)
                .map(|(i, _)| *i)
        });
        self.place_app(id, window.class(), parent, parent, window.pid(), None);
        if let Some(ws) = self.desktop.locate(id)
            && window.is_fullscreen()
        {
            self.desktop.spaces[ws].set_fullscreen(id, true)
        }
        if window.hints().is_some_and(|h| h.urgent) {
            self.urgent.insert(id);
        }
        self.x11.windows.push((id, window));
        self.repaint = true;
    }
    fn forget_x11(&mut self, window: &X11Surface) {
        self.x11.waiting.retain(|(w, _)| w != window);
        self.x11.popups.retain(|w| w != window);
        if self.x11.focused_popup == Some(window.window_id()) {
            self.x11.focused_popup = None;
            self.focus_window();
        }
        if let Some(pos) = self.x11.windows.iter().position(|(_, w)| w == window) {
            let (id, _) = self.x11.windows.remove(pos);
            self.urgent.remove(&id);
            let restore = self.config.focus_on_map && self.desktop.current().focus == Some(id);
            self.desktop.unmap(id);
            self.placement.members.remove(&id);
            if restore {
                self.focus_window();
            }
        }
        self.repaint = true;
    }
    fn x11_fullscreen(&mut self, w: X11Surface, enable: bool) {
        if let Some(&(id, _)) = self.x11.windows.iter().find(|(_, window)| w == *window)
            && let Some(ws) = self.desktop.locate(id)
        {
            self.desktop.spaces[ws].set_fullscreen(id, enable);
            self.repaint = true;
        }
    }
}
impl XwmHandler for ServerState {
    fn xwm_state(&mut self, _: XwmId) -> &mut X11Wm {
        self.x11
            .wm
            .as_mut()
            .expect("XWM is initialized before dispatch")
    }
    fn new_window(&mut self, _: XwmId, _: X11Surface) {}
    fn property_notify(&mut self, _: XwmId, window: X11Surface, property: WmWindowProperty) {
        if matches!(property, WmWindowProperty::Hints)
            && let Some(&(id, _)) = self.x11.windows.iter().find(|(_, w)| *w == window)
        {
            // Attention changes the workspace indicator without taking focus from another application.
            self.repaint |= if !window.is_activated() && window.hints().is_some_and(|h| h.urgent) {
                self.urgent.insert(id)
            } else {
                self.urgent.remove(&id)
            };
        }
        if matches!(property, WmWindowProperty::Title | WmWindowProperty::Class) {
            if let Some((id, _)) = self.x11.windows.iter().find(|(_, w)| *w == window) {
                self.tab_labels.retain(|(_, owner), _| owner != id);
            }
            self.repaint = true;
        }
    }
    fn new_override_redirect_window(&mut self, _: XwmId, _: X11Surface) {}
    fn map_window_request(&mut self, _: XwmId, window: X11Surface) {
        if let Err(e) = window.set_mapped(true) {
            eprintln!("X11 map: {e}");
            return;
        }
        if self.x11.windows.iter().any(|(_, w)| *w == window) {
            return;
        }
        if self.x11.waiting.iter().any(|(w, _)| *w == window) {
            return;
        }
        if window.class().is_empty()
            && window.is_transient_for().is_none()
            && self.x11.waiting.len() < 64
            && let Some(end) = self.identity_deadline()
        {
            self.x11.waiting.push((window, end));
            return;
        }
        self.place_x11(window);
    }
    fn map_window_notify(&mut self, _: XwmId, _: X11Surface) {
        // A background window can map above an unchanged visible stack.
        self.x11.visible_stack.clear();
        self.repaint = true;
    }
    fn mapped_override_redirect_window(&mut self, _: XwmId, w: X11Surface) {
        self.x11.popups.push(w);
        self.repaint = true;
    }
    fn unmapped_window(&mut self, _: XwmId, w: X11Surface) {
        if !w.is_override_redirect() {
            let _ = w.set_mapped(false);
        }
        self.forget_x11(&w)
    }
    fn destroyed_window(&mut self, _: XwmId, w: X11Surface) {
        self.forget_x11(&w)
    }
    fn configure_request(
        &mut self,
        _: XwmId,
        w: X11Surface,
        _: Option<i32>,
        _: Option<i32>,
        _: Option<u32>,
        _: Option<u32>,
        _: Option<Reorder>,
    ) {
        let _ = w.configure(None);
    }
    fn configure_notify(&mut self, _: XwmId, _: X11Surface, _: Rect, _: Option<u32>) {
        self.repaint = true;
    }
    fn resize_request(&mut self, id: XwmId, window: X11Surface, button: u32, edge: ResizeEdge) {
        if window.xwm_id() == Some(id) && self.x11.wm.as_ref().is_some_and(|wm| wm.id() == id) {
            self.x11_drag(
                window,
                button,
                match edge {
                    ResizeEdge::Top => Edge::Top,
                    ResizeEdge::Bottom => Edge::Bottom,
                    ResizeEdge::Left => Edge::Left,
                    ResizeEdge::Right => Edge::Right,
                    ResizeEdge::TopLeft => Edge::TopLeft,
                    ResizeEdge::TopRight => Edge::TopRight,
                    ResizeEdge::BottomLeft => Edge::BottomLeft,
                    ResizeEdge::BottomRight => Edge::BottomRight,
                },
            );
        }
    }

    fn move_request(&mut self, id: XwmId, window: X11Surface, button: u32) {
        if window.xwm_id() == Some(id) && self.x11.wm.as_ref().is_some_and(|wm| wm.id() == id) {
            self.x11_drag(window, button, Edge::None);
        }
    }
    fn fullscreen_request(&mut self, _: XwmId, w: X11Surface) {
        self.x11_fullscreen(w, true)
    }
    fn unfullscreen_request(&mut self, _: XwmId, w: X11Surface) {
        self.x11_fullscreen(w, false)
    }
    fn disconnected(&mut self, id: XwmId) {
        if self.x11.wm.as_ref().is_none_or(|wm| wm.id() != id) {
            return;
        }
        self.x11.display = None;
        self.x11.dri3 = None;
        self.x11.focus = None;
        self.x11.pending_focus = None;
        self.x11.wm = None;
        self.clipboard.x11.detach();
        for (_, window) in self.x11.windows.clone() {
            self.forget_x11(&window)
        }
        self.x11.popups.clear();
        self.x11.focused_popup = None;
        self.repaint = true;
    }
}
delegate_xwayland_shell!(ServerState);

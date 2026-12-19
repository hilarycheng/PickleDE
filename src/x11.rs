use crate::{
    ServerState,
    shell::View,
    tree::{Id, Rect},
};
use calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction, generic::Generic};
use smithay::{
    delegate_xwayland_shell,
    reexports::{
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
        X11Surface, X11Wm, XWayland, XWaylandEvent, XwmHandler,
        xwm::{Reorder, ResizeEdge, WmWindowProperty, XwmId},
    },
};
use std::{os::fd::AsFd, process::Stdio, sync::Arc, time::Duration};

pub struct X11 {
    pub enabled: Option<bool>,
    shell: XWaylandShellState,
    wm: Option<X11Wm>,
    focus: Option<Arc<RustConnection>>,
    pub pending_focus: Option<Id>,
    pub display: Option<String>,
    pub windows: Vec<(Id, X11Surface)>,
    pub views: Vec<(Id, View)>,
    popups: Vec<X11Surface>,
}
impl X11 {
    pub fn new(dh: &DisplayHandle) -> Self {
        Self {
            enabled: None,
            shell: XWaylandShellState::new::<ServerState>(dh),
            wm: None,
            focus: None,
            pending_focus: None,
            display: None,
            windows: Vec::new(),
            views: Vec::new(),
            popups: Vec::new(),
        }
    }
    pub fn window(&self, id: Id) -> Option<&X11Surface> {
        self.windows.iter().find(|(i, _)| *i == id).map(|(_, w)| w)
    }
    pub fn activate(&self, focused: Option<&WlSurface>) -> bool {
        let mut x11_focus = false;
        for (_, window) in &self.windows {
            let active = focused.is_some() && window.wl_surface().as_ref() == focused;
            x11_focus |= active;
            if window.is_activated() != active {
                let _ = window.set_activated(active);
            }
            if active && let Some(conn) = &self.focus {
                let _ =
                    conn.set_input_focus(InputFocus::NONE, window.window_id(), x11rb::CURRENT_TIME);
                let _ = conn.flush();
            }
        }
        x11_focus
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
    pub fn overlays(&self) -> impl Iterator<Item = View> + '_ {
        self.popups
            .iter()
            .filter_map(|w| Some(View::new(&w.wl_surface()?, w.geometry(), false)))
    }
}

pub fn attach(
    handle: &LoopHandle<'static, (Display<ServerState>, ServerState)>,
    dh: &DisplayHandle,
) -> Result<(), Box<dyn std::error::Error>> {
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
        [("XWAYLAND_NO_GLAMOR", "1"), ("LIBGL_ALWAYS_SOFTWARE", "1")],
        false,
        Stdio::null(),
        Stdio::inherit(),
        |_| {},
    )?;
    let mut events = EventLoop::<ServerState>::try_new()?;
    let inner = events.handle().downgrade();
    // The XWM event source retains its loop. Let the outer loop own the server
    // so shutdown always releases the display lock and the listening sockets.
    handle.insert_source(server, move |event, _, (_, state)| match event {
        XWaylandEvent::Ready {
            x11_socket,
            display_number,
        } => {
            let Some(inner) = inner.upgrade() else { return };
            match X11Wm::start_wm(inner.clone(), x11_socket, client.clone()) {
                Ok(wm) => {
                    let name = format!(":{display_number}");
                    state.x11.wm = Some(wm);
                    if let Ok((conn, screen)) = RustConnection::connect(Some(&name)) {
                        let conn = Arc::new(conn);
                        state.x11.focus = Some(conn.clone());
                        if let Err(error) = state.clipboard.x11.attach(inner, conn, screen) {
                            eprintln!("X11 clipboard: {error}");
                        }
                    }
                    state.x11.display = Some(name);
                    state.publish();
                }
                Err(e) => eprintln!("X11 window manager: {e}"),
            }
        }
        XWaylandEvent::Error => eprintln!("XWayland startup failed"),
    })?;
    handle.insert_source(
        Generic::new(
            events.as_fd().try_clone_to_owned()?,
            Interest::READ,
            Mode::Level,
        ),
        move |_, _, (display, state)| {
            events
                .dispatch(Some(Duration::ZERO), state)
                .map_err(std::io::Error::other)?;
            state.render_if_needed().map_err(std::io::Error::other)?;
            display.flush_clients()?;
            Ok(PostAction::Continue)
        },
    )?;
    Ok(())
}

impl XWaylandShellHandler for ServerState {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.x11.shell
    }
    fn surface_associated(&mut self, _: XwmId, _: WlSurface, window: X11Surface) {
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
    fn forget_x11(&mut self, window: &X11Surface) {
        self.x11.popups.retain(|w| w != window);
        if let Some(pos) = self.x11.windows.iter().position(|(_, w)| w == window) {
            let (id, _) = self.x11.windows.remove(pos);
            let restore = self.config.focus_on_map && self.desktop.current().focus == Some(id);
            if let Some(ws) = self.desktop.locate(id) {
                self.desktop.spaces[ws].remove(id)
            }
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
        let id = self.next_id;
        self.next_id += 1;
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
        self.x11.windows.push((id, window));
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
    fn resize_request(&mut self, _: XwmId, _: X11Surface, _: u32, _: ResizeEdge) {}
    fn move_request(&mut self, _: XwmId, _: X11Surface, _: u32) {}
    fn fullscreen_request(&mut self, _: XwmId, w: X11Surface) {
        self.x11_fullscreen(w, true)
    }
    fn unfullscreen_request(&mut self, _: XwmId, w: X11Surface) {
        self.x11_fullscreen(w, false)
    }
    fn disconnected(&mut self, _: XwmId) {
        self.x11.display = None;
        self.x11.focus = None;
        for (_, window) in self.x11.windows.clone() {
            self.forget_x11(&window)
        }
        self.x11.popups.clear();
        self.repaint = true;
    }
}
delegate_xwayland_shell!(ServerState);

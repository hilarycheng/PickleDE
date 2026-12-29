//! Interactive geometry is always relative to the original press and its assigned output.
use crate::{
    ServerState,
    input_grab::TilingGrab,
    space::fit,
    tree::{Id, Rect},
};
use smithay::{
    backend::input::ButtonState,
    input::{
        Seat,
        pointer::{ButtonEvent, Focus, GrabStartData},
    },
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel::{ResizeEdge as Edge, State},
        wayland_server::{
            Resource,
            protocol::{wl_seat::WlSeat, wl_surface::WlSurface},
        },
    },
    utils::{Logical, Point, Serial, Size},
    wayland::{
        compositor::with_states,
        shell::xdg::{SurfaceCachedState, ToplevelSurface},
    },
    xwayland::X11Surface,
};

const LEFT: u32 = 0x110;
type Position = Point<f64, Logical>;
type Extent = Size<i32, Logical>;

pub(super) struct Drag {
    id: Id,
    workspace: usize,
    output: usize,
    area: Rect,
    initial: Rect,
    edge: Edge,
    min: Extent,
    max: Extent,
}

fn bounds(data: &ServerState, id: Id, output: usize) -> Option<Rect> {
    let space = data.desktop.current();
    if data.pointer_outside
        || data.shell.blank
        || data.shell.locked
        || data.shell.exclusive().is_some()
        || !data.shell.menus.is_empty()
        || space.focus != Some(id)
        || space.fullscreen.is_some()
        || space.is_maximized(id)
        || space.hidden(id)
        || !space.floating(id)
        || data.desktop.visible.get(output) != Some(&data.desktop.active)
    {
        return None;
    }
    let area = data.work_area(output);
    match data.placement.group(id).and_then(|g| g.region) {
        Some(region) => area.intersection(region).filter(|r| !r.is_empty()),
        None => Some(area),
    }
}

fn frame_size(data: &ServerState, id: Id) -> Extent {
    // The saved rectangle includes the frame, while client size hints do not.
    let border = 2 * data.config.effects.border_width();
    let strip = data
        .headers
        .iter()
        .rev()
        .take(data.floating_headers)
        .find(|(i, _, _)| *i == id)
        .map_or(0, |(_, bar, _)| bar.size.h);

    (border, border + strip).into()
}

fn border_edge(body: Rect, at: Position) -> Edge {
    use Edge::*;
    let side = |v: f64, lo: i32, n: i32| {
        if v < lo as f64 {
            -1
        } else if v >= (lo + n) as f64 {
            1
        } else {
            0
        }
    };
    match (
        side(at.x, body.loc.x, body.size.w),
        side(at.y, body.loc.y, body.size.h),
    ) {
        (-1, -1) => TopLeft,
        (1, -1) => TopRight,
        (-1, 1) => BottomLeft,
        (1, 1) => BottomRight,
        (-1, _) => Left,
        (1, _) => Right,
        (_, -1) => Top,
        (_, 1) => Bottom,
        _ => None,
    }
}

impl Drag {
    fn new(data: &mut ServerState, id: Id, edge: Edge) -> Option<Self> {
        let workspace = data.desktop.active;
        let output = data.desktop.assigned[workspace];
        let area = bounds(data, id, output)?;
        let initial = fit(*data.desktop.current_mut().float_rect_mut(id)?, area);
        let (min, max) = if let Some((_, top)) = data.windows.iter().find(|(i, _)| *i == id) {
            with_states(top.wl_surface(), |s| {
                let mut states = s.cached_state.get::<SurfaceCachedState>();
                let hints = states.current();
                (hints.min_size, hints.max_size)
            })
        } else {
            let x = data.x11.window(id)?;
            (
                x.min_size().unwrap_or_default(),
                x.max_size().unwrap_or_default(),
            )
        };
        let frame = frame_size(data, id);
        if edge != Edge::None && min == max && min.w > 0 && min.h > 0 {
            return None;
        }
        let extent = |s: Extent, base: i32| -> Extent {
            let dimension = |v: i32, extra: i32| if v > 0 { v.saturating_add(extra) } else { base };
            (dimension(s.w, frame.w), dimension(s.h, frame.h)).into()
        };
        Some(Self {
            id,
            workspace,
            output,
            area,
            initial,
            edge,
            min: extent(min, 48),
            max: extent(max, i32::MAX),
        })
    }

    pub(super) fn resizing(&self, data: &mut ServerState, on: bool) {
        if self.edge != Edge::None
            && let Some((_, top)) = data
                .windows
                .iter()
                .find(|(id, t)| *id == self.id && t.alive())
        {
            top.with_pending_state(|s| {
                if on {
                    s.states.set(State::Resizing)
                } else {
                    s.states.unset(State::Resizing)
                }
            });
            data.repaint = true;
        }
    }

    pub(super) fn motion(&self, data: &mut ServerState, delta: Position) -> bool {
        if self.workspace != data.desktop.active
            || bounds(data, self.id, self.output) != Some(self.area)
        {
            return false;
        }
        let Some(rect) = data.desktop.current_mut().float_rect_mut(self.id) else {
            return false;
        };
        let mut next = self.initial;
        let delta = delta.to_i32_round::<i32>();
        let end = self.area.loc + self.area.size.to_point();
        if self.edge == Edge::None {
            // A fixed-size GTK calculator can occupy only part of its allocation.
            // Let its visible right and bottom edges reach the work-area boundaries.
            let w = next.size.w.min(self.max.w);
            let h = next.size.h.min(self.max.h);
            next.loc.x = next
                .loc
                .x
                .saturating_add(delta.x)
                .clamp(self.area.loc.x, end.x - w);
            next.loc.y = next
                .loc
                .y
                .saturating_add(delta.y)
                .clamp(self.area.loc.y, end.y - h);
            next.size.w = next.size.w.min(end.x - next.loc.x);
            next.size.h = next.size.h.min(end.y - next.loc.y);
        } else {
            use Edge::*;
            let left = matches!(self.edge, Left | TopLeft | BottomLeft);
            let top = matches!(self.edge, Top | TopLeft | TopRight);
            let resize = |value: i32, min: i32, max: i32, available: i32| {
                value.clamp(min.min(available), max.max(min).min(available))
            };
            if left || matches!(self.edge, Right | TopRight | BottomRight) {
                let anchor = next.loc.x + next.size.w;
                let available = if left {
                    anchor - self.area.loc.x
                } else {
                    end.x - next.loc.x
                };
                let value = if left {
                    next.size.w.saturating_sub(delta.x)
                } else {
                    next.size.w.saturating_add(delta.x)
                };
                next.size.w = resize(value, self.min.w, self.max.w, available);
                if left {
                    next.loc.x = anchor - next.size.w;
                }
            }
            if top || matches!(self.edge, Bottom | BottomLeft | BottomRight) {
                let anchor = next.loc.y + next.size.h;
                let available = if top {
                    anchor - self.area.loc.y
                } else {
                    end.y - next.loc.y
                };
                let value = if top {
                    next.size.h.saturating_sub(delta.y)
                } else {
                    next.size.h.saturating_add(delta.y)
                };
                next.size.h = resize(value, self.min.h, self.max.h, available);
                if top {
                    next.loc.y = anchor - next.size.h;
                }
            }
        }
        if next != *rect {
            *rect = next;
            data.repaint = true;
        }
        true
    }
}

impl ServerState {
    // A fixed-size application may grow on a mode switch after a move to the screen edge.
    // Expand its saved allocation and let layout fit it back inside the work area.
    pub(super) fn grow_fixed_float(&mut self, surface: &WlSurface) {
        let Some(size) = with_states(surface, |states| {
            let mut cache = states.cached_state.get::<SurfaceCachedState>();
            let hints = cache.current();
            let size = hints.min_size;
            (size.w > 0 && size.h > 0 && size == hints.max_size).then_some(size)
        }) else {
            return;
        };
        let Some(&(id, _)) = self.windows.iter().find(|(_, t)| t.wl_surface() == surface) else {
            return;
        };
        let Some(ws) = self.desktop.locate(id) else {
            return;
        };
        let frame = frame_size(self, id);
        if let Some(rect) = self.desktop.spaces[ws].float_rect_mut(id) {
            let (width, height) = crate::output_size();
            rect.size.w = rect.size.w.max(size.w.saturating_add(frame.w).min(width));
            rect.size.h = rect.size.h.max(size.h.saturating_add(frame.h).min(height));
        }
    }

    pub(super) fn drag_frame(&mut self, id: Id, body: Option<Rect>, serial: Serial, time: u32) {
        if !self.pressed_buttons.is_empty() || self.pointer.is_grabbed() {
            return;
        }
        let Some(owner) = self
            .windows
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, top)| top.wl_surface().clone())
            .or_else(|| self.x11.window(id)?.wl_surface())
        else {
            return;
        };
        let edge = body.map_or(Edge::None, |rect| {
            border_edge(rect, self.pointer.current_location())
        });
        let Some(drag) = Drag::new(self, id, edge) else {
            return;
        };
        let pointer = self.pointer.clone();
        let location = pointer.current_location();
        let start = GrabStartData {
            focus: Some((owner, location)),
            location,
            button: LEFT,
        };
        self.pressed_buttons.push(LEFT);
        drag.resizing(self, true);
        pointer.set_grab(self, TilingGrab::drag(start, drag), serial, Focus::Clear);
        pointer.button(
            self,
            &ButtonEvent {
                button: LEFT,
                state: ButtonState::Pressed,
                serial,
                time,
            },
        );
        pointer.frame(self);
    }

    pub(super) fn xdg_drag(
        &mut self,
        top: ToplevelSurface,
        seat: WlSeat,
        serial: Serial,
        edge: Edge,
    ) {
        if Seat::<Self>::from_resource(&seat)
            .and_then(|s| s.get_pointer())
            .as_ref()
            != Some(&self.pointer)
            || !seat.id().same_client_as(&top.wl_surface().id())
        {
            return;
        }
        if let Some(&(id, _)) = self.windows.iter().find(|(_, w)| *w == top) {
            self.client_drag(id, top.wl_surface(), serial, edge);
        }
    }

    pub(super) fn x11_drag(&mut self, window: X11Surface, button: u32, edge: Edge) {
        // EWMH has a button number but no serial. Require our current owner and actual press.
        if button == 1
            && let Some(press) = &self.menu_press
            && let Some(&(id, _)) = self.x11.windows.iter().find(|(_, w)| *w == window)
            && let Some(surface) = window.wl_surface()
        {
            self.client_drag(id, &surface, press.serial, edge);
        }
    }

    fn client_drag(&mut self, id: Id, owner: &WlSurface, serial: Serial, edge: Edge) {
        let pointer = self.pointer.clone();
        if self.pressed_buttons != [LEFT]
            || self.keyboard.current_focus().as_ref() != Some(owner)
            || !self
                .menu_press
                .as_ref()
                .is_some_and(|p| p.serial == serial && p.released.is_none() && &p.owner == owner)
            || !pointer
                .with_grab(|token, g| {
                    token == serial && g.downcast_ref::<TilingGrab>().is_some_and(|g| !g.is_drag())
                })
                .unwrap_or(false)
        {
            return;
        }
        let Some(start) = pointer.grab_start_data() else {
            return;
        };
        if start.button != LEFT
            || start
                .focus
                .as_ref()
                .and_then(|(s, _)| self.mapped_root(s))
                .as_ref()
                != Some(owner)
        {
            return;
        }
        let Some(drag) = Drag::new(self, id, edge) else {
            return;
        };
        self.menu_press = None;
        drag.resizing(self, true);
        // GTK requests the grab after crossing a threshold. Include that first delta.
        drag.motion(self, pointer.current_location() - start.location);
        pointer.set_grab(self, TilingGrab::drag(start, drag), serial, Focus::Clear);
        pointer.frame(self);
    }
}

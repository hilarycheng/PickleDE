use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    desktop::{PopupKind, find_popup_root_surface, utils::bbox_from_surface_tree},
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Rectangle},
    wayland::{
        compositor::with_states,
        shell::xdg::{SurfaceCachedState, ToplevelSurface, XdgToplevelSurfaceData},
    },
};

use crate::{ServerState, output_size};

pub(super) struct Tile {
    pub toplevel: ToplevelSurface,
    pub rect: Rectangle<i32, Logical>,
    pub origin: Point<i32, Logical>,
}

fn mapped(toplevel: &ToplevelSurface) -> bool {
    toplevel.alive()
        && with_renderer_surface_state(toplevel.wl_surface(), |state| state.buffer().is_some())
            .unwrap_or(false)
        && toplevel.ensure_configured()
}

fn column(index: usize, count: usize) -> Rectangle<i32, Logical> {
    let (width, height) = output_size();
    let left = index as i64 * i64::from(width) / count as i64;
    let right = (index + 1) as i64 * i64::from(width) / count as i64;
    Rectangle::new(
        (left as i32, 0).into(),
        ((right - left) as i32, height).into(),
    )
}

// XDG clients also wait for a configure when policy keeps their current state.
// A pending reply or a real layout change already supplies that configure.
pub(super) fn reply_to_state_request(top: &ToplevelSurface, fullscreen: Option<bool>) {
    let reply = with_states(top.wl_surface(), |states| {
        let data = states
            .data_map
            .get::<XdgToplevelSurfaceData>()
            .unwrap()
            .lock()
            .unwrap();
        data.initial_configure_sent
            && data.pending_configures().is_empty()
            && fullscreen.is_none_or(|enabled| {
                data.current_server_state()
                    .states
                    .contains(xdg_toplevel::State::Fullscreen)
                    == enabled
            })
    });
    if reply {
        top.send_configure();
    }
}

fn configure(
    toplevel: &ToplevelSurface,
    rect: Rectangle<i32, Logical>,
    tiled: bool,
    fullscreen: bool,
) {
    toplevel.with_pending_state(|state| {
        state.size = Some(rect.size);
        for edge in [
            xdg_toplevel::State::TiledLeft,
            xdg_toplevel::State::TiledRight,
            xdg_toplevel::State::TiledTop,
            xdg_toplevel::State::TiledBottom,
        ] {
            if tiled {
                state.states.set(edge);
            } else {
                state.states.unset(edge);
            }
        }
        if fullscreen {
            state.states.set(xdg_toplevel::State::Fullscreen);
        } else {
            state.states.unset(xdg_toplevel::State::Fullscreen);
        }
    });
    toplevel.send_pending_configure();
}

impl ServerState {
    pub(super) fn activate_toplevel(&self, focused: Option<&WlSurface>) {
        // The owner stays active while one of its menus receives keyboard events.
        let owner = self
            .xdg_shell
            .popup_surfaces()
            .iter()
            .find(|popup| Some(popup.wl_surface()) == focused)
            .and_then(|popup| find_popup_root_surface(&PopupKind::Xdg(popup.clone())).ok());
        let active = owner.as_ref().or(focused).filter(|_| !self.shell.locked);
        for (_, top) in &self.windows {
            if !top.alive() {
                continue;
            }
            let changed = top.with_pending_state(|state| {
                if Some(top.wl_surface()) == active {
                    state.states.set(xdg_toplevel::State::Activated)
                } else {
                    state.states.unset(xdg_toplevel::State::Activated)
                }
            });
            if changed {
                top.send_pending_configure();
            }
        }
    }

    pub(super) fn configure_new_toplevel(&self, toplevel: &ToplevelSurface) {
        if self.initial_fullscreen.contains(toplevel.wl_surface()) {
            // Suggest the configured region without reserving a workspace before map.
            let (app, _) = crate::placement::metadata(toplevel);
            let rect = self
                .config
                .rules
                .iter()
                .find(|rule| rule.matches(&app))
                .and_then(|rule| rule.region.as_ref())
                .and_then(|name| self.config.regions.get(name))
                .and_then(|rect| crate::placement::region(*rect).ok())
                .unwrap_or_else(|| Rectangle::from_size(output_size().into()));
            configure(toplevel, rect, false, true);
            return;
        }
        // Unmapped clients receive a suggested size without reserving space from mapped windows.
        let candidates: Vec<_> = self
            .xdg_shell
            .toplevel_surfaces()
            .iter()
            .filter(|candidate| {
                candidate.wl_surface() == toplevel.wl_surface() || mapped(candidate)
            })
            .collect();
        let index = candidates
            .iter()
            .position(|candidate| candidate.wl_surface() == toplevel.wl_surface())
            .unwrap();
        let mut preview = self.desktop.current().clone();
        preview.insert(self.next_id);
        let rect = preview
            .scene(Rectangle::from_size(output_size().into()))
            .windows
            .into_iter()
            .find_map(|(id, r)| (id == self.next_id).then_some(r))
            .unwrap_or_else(|| column(index, candidates.len()));
        configure(toplevel, rect, true, false);
    }

    pub(super) fn update_tiles(&mut self) -> bool {
        let mapped: Vec<_> = self
            .xdg_shell
            .toplevel_surfaces()
            .iter()
            .filter(|toplevel| mapped(toplevel))
            .cloned()
            .collect();
        self.windows.retain(|(id, surface)| {
            if mapped.contains(surface) {
                return true;
            }
            if let Some(ws) = self.desktop.locate(*id) {
                self.desktop.spaces[ws].remove(*id);
            }
            self.placement.members.remove(id);
            false
        });
        for surface in mapped {
            if !self.windows.iter().any(|(_, old)| old == &surface) {
                let id = self.next_id;
                self.next_id += 1;
                self.place(id, &surface);
                // Launch choices and inherited locks determine the actual destination.
                if self.initial_fullscreen.remove(surface.wl_surface())
                    && let Some(ws) = self.desktop.locate(id)
                {
                    self.desktop.spaces[ws].set_fullscreen(id, true);
                }
                self.windows.push((id, surface));
            }
        }
        self.placement.prune();
        let areas: Vec<_> = (0..self.desktop.visible.len())
            .map(|i| self.work_area(i))
            .collect();
        let scene = self.desktop.scene(&areas, &self.placement);
        // Use the same rounded edges for window contents and clickable tab or stack headers.
        let project =
            |rect: crate::tree::Rect, offset: Point<i32, Logical>, bound: crate::tree::Rect| {
                let (width, height) = output_size();
                let local = rect.loc - offset;
                let x = local.x * bound.size.w / width;
                let y = local.y * bound.size.h / height;
                let right = (local.x + rect.size.w) * bound.size.w / width;
                let bottom = (local.y + rect.size.h) * bound.size.h / height;
                Rectangle::new(
                    (bound.loc.x + x, bound.loc.y + y).into(),
                    ((right - x).max(1), (bottom - y).max(1)).into(),
                )
            };
        self.headers = scene.headers;
        for (id, rect, _) in &mut self.headers {
            if !rect.is_empty()
                && let Some(mut bound) = self.placement.group(*id).and_then(|group| group.region)
                && let Some(ws) = self.desktop.locate(*id)
            {
                let offset = Point::from(self.desktop.origin(self.desktop.assigned[ws]));
                bound.loc += offset;
                *rect = project(*rect, offset, bound);
            }
        }
        self.x11.views.clear();
        let tiles: Vec<_> = scene
            .windows
            .into_iter()
            .filter_map(|(id, mut rect)| {
                let space = &self.desktop.spaces[self.desktop.locate(id)?];
                let fullscreen = space.fullscreen == Some(id);
                if let Some(mut bound) = self.placement.group(id).and_then(|group| group.region) {
                    let ws = self.desktop.locate(id)?;
                    let offset =
                        smithay::utils::Point::from(self.desktop.origin(self.desktop.assigned[ws]));
                    bound.loc += offset;
                    rect = if fullscreen {
                        bound
                    } else if space.floating(id) {
                        crate::space::fit(rect, bound)
                    } else {
                        project(rect, offset, bound)
                    };
                }
                let Some((_, toplevel)) = self.windows.iter().find(|(i, _)| *i == id) else {
                    self.x11.layout(id, rect, fullscreen);
                    return None;
                };
                configure(
                    toplevel,
                    rect,
                    !fullscreen && !space.floating(id),
                    fullscreen,
                );
                let surface = toplevel.wl_surface();
                let bbox = bbox_from_surface_tree(surface, (0, 0));
                let geometry = with_states(surface, |states| {
                    states
                        .cached_state
                        .get::<SurfaceCachedState>()
                        .current()
                        .geometry
                        .and_then(|geometry| geometry.intersection(bbox))
                })
                .unwrap_or(bbox);
                Some(Tile {
                    toplevel: toplevel.clone(),
                    rect,
                    origin: rect.loc - geometry.loc,
                })
            })
            .collect();
        let changed = self.tiles.len() != tiles.len()
            || self.tiles.iter().zip(&tiles).any(|(old, new)| {
                old.toplevel.wl_surface() != new.toplevel.wl_surface()
                    || old.rect != new.rect
                    || old.origin != new.origin
            });
        self.tiles = tiles;
        changed
    }
}

use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    desktop::utils::bbox_from_surface_tree,
    reexports::wayland_protocols::xdg::shell::server::xdg_toplevel,
    utils::{Logical, Point, Rectangle},
    wayland::{
        compositor::with_states,
        shell::xdg::{SurfaceCachedState, ToplevelSurface},
    },
};

use crate::{OUTPUT_SIZE, ServerState};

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
    let left = index as i64 * i64::from(OUTPUT_SIZE.0) / count as i64;
    let right = (index + 1) as i64 * i64::from(OUTPUT_SIZE.0) / count as i64;
    Rectangle::new(
        (left as i32, 0).into(),
        ((right - left) as i32, OUTPUT_SIZE.1).into(),
    )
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
    pub(super) fn configure_new_toplevel(&self, toplevel: &ToplevelSurface) {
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
            .scene(Rectangle::from_size(OUTPUT_SIZE.into()))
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
            false
        });
        for surface in mapped {
            if !self.windows.iter().any(|(_, old)| old == &surface) {
                let id = self.next_id;
                self.next_id += 1;
                self.windows.push((id, surface));
                self.desktop.current_mut().insert(id);
            }
        }
        let scene = self.desktop.scene();
        self.headers = scene.headers;
        let tiles: Vec<_> = scene
            .windows
            .into_iter()
            .filter_map(|(id, rect)| {
                let (_, toplevel) = self.windows.iter().find(|(i, _)| *i == id)?;
                let space = &self.desktop.spaces[self.desktop.locate(id)?];
                let fullscreen = space.fullscreen == Some(id);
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

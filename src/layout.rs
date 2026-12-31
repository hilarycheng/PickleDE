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
    pub border: Option<crate::effects::Border>,
    pub x11_before: usize,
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

// Initial buffers, mapped windows and clickable headers must round both edges identically.
fn project(
    rect: crate::tree::Rect,
    offset: Point<i32, Logical>,
    bound: crate::tree::Rect,
) -> crate::tree::Rect {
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
    pub(super) fn activate_toplevel(&mut self, focused: Option<&WlSurface>) {
        // The owner stays active while one of its menus receives keyboard events.
        let owner = self
            .xdg_shell
            .popup_surfaces()
            .iter()
            .find(|popup| Some(popup.wl_surface()) == focused)
            .and_then(|popup| find_popup_root_surface(&PopupKind::Xdg(popup.clone())).ok());
        let active = owner.as_ref().or(focused).filter(|_| !self.shell.locked);
        if self.decorations.owner.as_ref() != active {
            // A temporary screenshot overlay must preserve the menu it is capturing.
            if let Some(previous) = &self.decorations.owner
                && (self.shell.locked || self.shell.exclusive().is_none())
            {
                // Dismiss descendants first, even when the client keeps its buffers attached.
                for menu in self.xdg_shell.popup_surfaces().iter().rev() {
                    if find_popup_root_surface(&PopupKind::Xdg(menu.clone()))
                        .is_ok_and(|root| &root == previous)
                    {
                        self.shell.menus.retain(|grab| grab != menu);
                        crate::shell::dismiss_menu(menu);
                        self.repaint = true;
                    }
                }
            }
            self.decorations.owner = active.cloned();
            self.repaint |= self.config.effects.border_width() > 0;
        }
        for (id, top) in &self.windows {
            if !top.alive() {
                continue;
            }
            if Some(top.wl_surface()) == active {
                self.repaint |= self.urgent.remove(id);
            }
            let retain = !self.shell.locked
                && self.desktop.keep_activation(*id, &self.config.rules, || {
                    crate::placement::metadata(top).0
                });
            let changed = top.with_pending_state(|state| {
                if Some(top.wl_surface()) == active {
                    state.states.set(xdg_toplevel::State::Activated)
                } else if retain {
                    // Only preserve an existing activation, never activate a background launch.
                    false
                } else {
                    state.states.unset(xdg_toplevel::State::Activated)
                }
            });
            if changed {
                top.send_pending_configure();
            }
        }
    }

    pub(super) fn settings_size(&mut self, top: &ToplevelSurface, expand: bool) {
        if !self.shell.locked
            && let Some((id, _)) = self.windows.iter().find(|(_, t)| t == top)
            && Self::settings_window(top)
            && let Some(ws) = self.desktop.locate(*id)
            && self.desktop.spaces[ws].focus == Some(*id)
            && self.desktop.spaces[ws].fullscreen.is_none()
        {
            let space = &mut self.desktop.spaces[ws];
            if space.floating(*id) {
                if expand {
                    space.expanded_settings.insert(*id);
                } else {
                    space.expanded_settings.remove(id);
                }
            } else {
                space.maximized = expand.then_some(*id);
            }
            self.repaint = true;
            self.update_tiles();
        }
        reply_to_state_request(top, None);
    }

    pub(super) fn settings_window(top: &ToplevelSurface) -> bool {
        let (app, title) = crate::placement::metadata(top);
        app == "org.picklede.Preferences" && title == "PickleDE Settings"
    }

    pub(super) fn configure_new_toplevel(&self, toplevel: &ToplevelSurface) {
        let settings = Self::settings_window(toplevel);
        if settings {
            toplevel.with_pending_state(|state| {
                state
                    .capabilities
                    .set(xdg_toplevel::WmCapabilities::Maximize);
            });
        }
        // The first buffer can already appear in an opening animation. Predict its geometry
        // without assigning a workspace, consuming a launch choice or moving keyboard focus.
        let (app, _) = crate::placement::metadata(toplevel);
        let rule = self.config.rules.iter().find(|rule| rule.matches(&app));
        let parent = toplevel.parent().and_then(|root| {
            self.windows
                .iter()
                .find(|(_, top)| top.wl_surface() == &root)
        });
        let group = parent
            .or_else(|| {
                self.windows
                    .iter()
                    .find(|(_, top)| top.client() == toplevel.client())
            })
            .and_then(|(id, _)| self.placement.group(*id));
        let region = group.map(|g| g.region).unwrap_or_else(|| {
            rule.and_then(|r| r.region.as_ref())
                .and_then(|name| self.config.regions.get(name))
                .and_then(|r| crate::placement::region(*r).ok())
        });
        let screen = Rectangle::from_size(output_size().into());
        if self.initial_fullscreen.contains(toplevel.wl_surface())
            || rule.is_some_and(|r| r.fullscreen)
        {
            configure(toplevel, region.unwrap_or(screen), false, true);
            return;
        }
        let output = rule
            .and_then(|r| r.output)
            .filter(|_| group.is_none())
            .map(|i| i - 1)
            .filter(|i| *i < self.desktop.visible.len());
        let ws = parent
            .and_then(|(id, _)| self.desktop.locate(*id))
            .or_else(|| group.map(|g| g.workspace))
            .or_else(|| rule.and_then(|r| r.workspace).map(|w| w - 1))
            .or_else(|| output.map(|i| self.desktop.visible[i]))
            .unwrap_or(self.desktop.active);
        let area = self.work_area(output.unwrap_or(self.desktop.assigned[ws]));
        let id = self.next_id;
        let floating = parent.is_some() || rule.is_some_and(|r| r.floating);
        let mut preview = if floating {
            // Floating clients do not depend on the split tree or its gaps.
            let mut space = crate::space::Space::default();
            if let Some(size) = rule
                .and_then(|r| r.floating_size)
                .filter(|_| parent.is_none())
            {
                space.float_centered(id, area, size);
            } else {
                space.float_window(id, screen);
            }
            if settings {
                space.expanded_settings.insert(id);
                toplevel.with_pending_state(|state| {
                    state.states.set(xdg_toplevel::State::Maximized);
                });
            }
            space
        } else {
            self.desktop.spaces[ws].clone()
        };
        preview.insert(id);
        let mut rect = preview
            .scene(area)
            .windows
            .into_iter()
            .find_map(|(i, r)| (i == id).then_some(r))
            .unwrap_or_else(|| {
                let candidates: Vec<_> = self
                    .xdg_shell
                    .toplevel_surfaces()
                    .iter()
                    .filter(|t| t.wl_surface() == toplevel.wl_surface() || mapped(t))
                    .collect();
                let index = candidates
                    .iter()
                    .position(|t| t.wl_surface() == toplevel.wl_surface())
                    .unwrap();
                column(index, candidates.len())
            });
        if let Some(bound) = region {
            rect = if floating {
                crate::space::fit(rect, bound)
            } else {
                project(rect, (0, 0).into(), bound)
            };
        }
        if floating {
            crate::titlebar::floating_strip(
                toplevel,
                &mut rect,
                self.desktop.spaces[ws].tab_height(),
            );
        }
        configure(
            toplevel,
            crate::effects::inset(rect, self.config.effects.border_width()),
            !floating,
            false,
        );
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
            self.desktop.unmap(*id);
            self.placement.members.remove(id);
            self.urgent.remove(id);
            false
        });
        self.placement
            .waiting
            .retain(|(top, _)| mapped.contains(top));
        for surface in mapped {
            if !self.windows.iter().any(|(_, old)| old == &surface) {
                let pending = self
                    .placement
                    .waiting
                    .iter()
                    .position(|(top, _)| top == &surface);
                if surface.parent().is_none() && crate::placement::metadata(&surface).0.is_empty() {
                    if let Some(index) = pending {
                        if std::time::Instant::now() < self.placement.waiting[index].1 {
                            continue;
                        }
                    } else if self.placement.waiting.len() < 64
                        && let Some(end) = self.identity_deadline()
                    {
                        self.placement.waiting.push((surface, end));
                        continue;
                    }
                }
                if let Some(index) = pending {
                    self.placement.waiting.swap_remove(index);
                }
                let id = self.next_id;
                self.next_id += 1;
                self.begin_reveal(id);
                self.place(id, &surface);
                if Self::settings_window(&surface)
                    && let Some(ws) = self.desktop.locate(id)
                    && self.desktop.spaces[ws].floating(id)
                {
                    self.desktop.spaces[ws].expanded_settings.insert(id);
                }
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
        // Navigation can rebuild hit targets several times before the next frame.
        // Damage the last painted headers, not an intermediate workspace's layout.
        if self.previous_headers.is_none() {
            self.previous_headers = Some(std::mem::take(&mut self.headers));
        }
        self.headers = scene.headers;
        self.title_regions.clear();
        self.titles_under_notices.clear();
        self.floating_headers = 0;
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
        let border_width = self.config.effects.border_width();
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
                if !fullscreen
                    && space.floating(id)
                    && let Some((_, top)) = self.windows.iter().find(|(i, _)| *i == id)
                    && let Some(strip) =
                        crate::titlebar::floating_strip(top, &mut rect, space.tab_height())
                {
                    self.headers.push((id, strip, space.focus == Some(id)));
                    self.floating_headers += 1;
                }
                let outer = rect;
                if !fullscreen && border_width > 0 {
                    rect = crate::effects::inset(rect, border_width);
                }
                let width = rect.loc.x - outer.loc.x;
                let border = (width > 0).then_some(crate::effects::Border { id, width });
                let maximized = !fullscreen && space.is_maximized(id);
                let Some((_, toplevel)) = self.windows.iter().find(|(i, _)| *i == id) else {
                    if let Some(window) = self.x11.window(id)
                        && window.is_maximized() != maximized
                        && (maximized || self.config.title_bar.enabled())
                    {
                        let _ = window.set_maximized(maximized);
                    }
                    self.x11.layout(id, rect, fullscreen);
                    if let Some((_, view)) = self.x11.views.last_mut().filter(|(i, _)| *i == id) {
                        view.border = border;
                    }
                    return None;
                };
                toplevel.with_pending_state(|state| {
                    if maximized {
                        state.states.set(xdg_toplevel::State::Maximized);
                    } else {
                        state.states.unset(xdg_toplevel::State::Maximized);
                    }
                });
                configure(
                    toplevel,
                    rect,
                    !fullscreen && !maximized && !space.floating(id),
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
                    border,
                    x11_before: self.x11.views.len(),
                })
            })
            .collect();
        self.x11.sync_stack();
        let changed = self.tiles.len() != tiles.len()
            || self.tiles.iter().zip(&tiles).any(|(old, new)| {
                old.toplevel.wl_surface() != new.toplevel.wl_surface()
                    || old.x11_before != new.x11_before
                    || old.rect != new.rect
                    || old.origin != new.origin
            });
        self.tiles = tiles;
        changed
    }
}

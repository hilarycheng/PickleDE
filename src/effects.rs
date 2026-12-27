//! Window decoration and short, event-driven reveals. No snapshots or idle animation loop.
use crate::{
    ServerState,
    config::{Animation, BorderStyle, Theme},
    tree::{Id, Rect},
};
use smithay::{
    backend::renderer::element::{
        Kind,
        solid::{SolidColorBuffer, SolidColorRenderElement},
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    wayland::compositor::with_states,
};
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

pub fn inset(mut rect: Rect, amount: i32) -> Rect {
    let n = amount.min((rect.size.w.min(rect.size.h) - 1) / 2).max(0);
    rect.loc.x += n;
    rect.loc.y += n;
    rect.size.w -= n * 2;
    rect.size.h -= n * 2;
    rect
}

#[derive(Default)]
pub struct Decorations {
    pub owner: Option<WlSurface>,
    pub opening: Option<(Id, Instant)>,
    pub timer: bool,
    pub pressed: Option<crate::titlebar::Hit>,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Border {
    pub id: Id,
    pub width: i32,
}

impl Decorations {
    pub fn visible_border(&self, view: &crate::shell::View, style: BorderStyle) -> Option<Border> {
        let border = view.border?;
        match style {
            BorderStyle::None => None,
            BorderStyle::Focused if self.owner.as_ref() != Some(&view.surface) => None,
            _ => Some(border),
        }
    }
}

fn blend(a: [u8; 3], b: [u8; 3], percent: u32) -> [u8; 3] {
    std::array::from_fn(|i| {
        ((u32::from(a[i]) * (100 - percent) + u32::from(b[i]) * percent + 50) / 100) as u8
    })
}

pub struct BorderColors {
    bright: [u8; 3],
    dark: [u8; 3],
}

impl BorderColors {
    pub fn new(theme: Option<&Theme>, light: bool, active: bool, style: BorderStyle) -> Self {
        let (base, text, accent) = if let Some(theme) = theme {
            (theme.base, theme.text, theme.accent)
        } else if light {
            ([246, 242, 233], [45, 39, 34], [145, 67, 43])
        } else {
            ([28, 26, 25], [246, 241, 233], [230, 183, 134])
        };
        let color = if active {
            accent
        } else {
            blend(base, text, 35)
        };
        if style == BorderStyle::Thin3d {
            Self {
                bright: blend(color, [255; 3], 25),
                dark: blend(color, [0; 3], 35),
            }
        } else {
            Self {
                bright: color,
                dark: color,
            }
        }
    }
}

impl Border {
    pub fn edges(
        self,
        view: &crate::shell::View,
        colors: &BorderColors,
    ) -> [SolidColorRenderElement; 4] {
        let width = self.width;
        let rect = view.rect;
        let x = rect.loc.x;
        let y = rect.loc.y;
        let w = rect.size.w;
        let h = rect.size.h;
        let sides = [
            (x - width, y - width, w + 2 * width, width, colors.bright),
            (x - width, y + h, w + 2 * width, width, colors.dark),
            (x - width, y, width, h, colors.bright),
            (x + w, y, width, h, colors.dark),
        ];
        // Stable element IDs let Smithay damage just the changed edges. The surface owns the cache.
        with_states(&view.surface, |states| {
            let cache: &RefCell<[SolidColorBuffer; 4]> =
                states.data_map.get_or_insert(Default::default);
            let mut strips = cache.borrow_mut();
            std::array::from_fn(|i| {
                let (left, top, w, h, color) = sides[i];
                let [r, g, b] = color.map(|value| f32::from(value) / 255.);
                strips[i].update((w, h), [r, g, b, 1.]);
                SolidColorRenderElement::from_buffer(
                    &strips[i],
                    (left, top),
                    1.,
                    1.,
                    Kind::Unspecified,
                )
            })
        })
    }
}

const STEP: Duration = Duration::from_millis(30);

// The client receives one final size. Move only its view and matching input region.
pub(super) fn opening_view(
    rect: Rect,
    animation: Animation,
    elapsed: Duration,
    duration: Duration,
) -> (Rect, i32) {
    let step = elapsed.as_millis() / STEP.as_millis();
    let remaining = 1. - (step * STEP.as_millis()) as f32 / duration.as_millis() as f32;
    let ease = remaining * remaining;
    match animation {
        Animation::Off => (rect, 0),
        Animation::Reveal => {
            let amount = (rect.size.w.min(rect.size.h).min(800) as f32 * 0.06 * ease).ceil() as i32;
            (inset(rect, amount), 0)
        }
        Animation::SlideUp => {
            let dy = ((rect.size.h.min(420) as f32 * 0.1 * ease).ceil() as i32)
                .min(rect.size.h - 1)
                .max(0);
            let mut clip = rect;
            clip.loc.y += dy;
            clip.size.h -= dy;
            (clip, dy)
        }
    }
}

impl ServerState {
    pub(super) fn begin_reveal(&mut self, id: Id) {
        if self.config.effects.animation != Animation::Off && !self.shell.locked {
            self.decorations.opening = Some((id, Instant::now()));
        }
    }

    pub(super) fn reveal_clip(&mut self) -> Option<(WlSurface, Rect, i32)> {
        let (id, start) = self.decorations.opening.take()?;
        let elapsed = start.elapsed();
        let effects = self.config.effects;
        let duration = Duration::from_millis(effects.duration_ms.into());
        if elapsed >= duration
            || self.shell.locked
            || self.shell.blank
            || effects.animation == Animation::Off
            || !self.shell.menus.is_empty()
        {
            return None;
        }
        let ws = self.desktop.locate(id)?;
        if self.desktop.spaces[ws].fullscreen == Some(id)
            || self.shell.gaming_outputs[self.desktop.assigned[ws]]
        {
            return None;
        }
        let (surface, rect) = if let Some((_, top)) = self.windows.iter().find(|(i, _)| *i == id) {
            let tile = self.tiles.iter().find(|t| &t.toplevel == top)?;
            (top.wl_surface().clone(), tile.rect)
        } else {
            let (_, view) = self.x11.views.iter().find(|(i, _)| *i == id)?;
            (view.surface.clone(), view.rect)
        };
        let (clip, dy) = opening_view(rect, effects.animation, elapsed, duration);
        if clip == rect {
            return None;
        }
        if !self.decorations.timer {
            self.frames
                .as_ref()?
                .schedule_reveal((duration - elapsed).min(STEP))
                .ok()?;
            self.decorations.timer = true;
        }
        self.decorations.opening = Some((id, start));
        Some((surface, clip, dy))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_effects_open_inside_the_tile_at_each_speed() {
        let rect = Rect::new((101, 31).into(), (641, 359).into());
        for ms in [80, 120, 180] {
            let duration = Duration::from_millis(ms);
            for animation in [Animation::Reveal, Animation::SlideUp] {
                let mut previous = 0;
                for tick in (0..ms).step_by(30) {
                    let (clip, dy) =
                        opening_view(rect, animation, Duration::from_millis(tick), duration);
                    assert_eq!(clip.intersection(rect), Some(clip));
                    assert!(clip.size.h > previous);
                    previous = clip.size.h;
                    if animation == Animation::SlideUp {
                        assert_eq!(clip.loc.y, rect.loc.y + dy);
                        assert_eq!(clip.size.h + dy, rect.size.h);
                        assert_eq!(clip.size.w, rect.size.w);
                    } else {
                        assert_eq!(dy, 0);
                        assert_eq!(2 * (clip.loc.x - rect.loc.x), rect.size.w - clip.size.w);
                        assert_eq!(2 * (clip.loc.y - rect.loc.y), rect.size.h - clip.size.h);
                    }
                }
                let tiny = Rect::from_size((1, 1).into());
                assert_eq!(
                    opening_view(tiny, animation, Duration::ZERO, duration),
                    (tiny, 0)
                );
            }
        }
    }
}

//! Compact compositor controls share the same rectangles for painting and hit testing.
use crate::{
    ServerState,
    tree::{Id, Rect},
};
use pangocairo::cairo;
use serde::{Deserialize, Serialize};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            ImportMem,
            pixman::{PixmanRenderer, PixmanTexture},
        },
    },
    utils::{Logical, Physical, Point, Rectangle},
};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Standard,
    Compact,
    #[serde(rename = "thin_3d")]
    Thin3d,
}

impl Mode {
    pub fn enabled(self) -> bool {
        self != Self::Standard
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Maximize,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    pub id: Id,
    pub bar: Rect,
    pub action: Action,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Style {
    pub raised: bool,
    pub maximized: bool,
    pub hot: Option<Action>,
}

pub struct Buttons {
    pub bounds: Rectangle<i32, Physical>,
    pub texture: PixmanTexture,
}

pub fn slot((w, h): (i32, i32)) -> i32 {
    if w < 40 || h < 14 {
        return 0;
    }
    (h + 2).clamp(22, 36).min((w - 6) / 2)
}

impl ServerState {
    pub(super) fn title_hit(&self, at: Point<f64, Logical>) -> Option<Hit> {
        if !self.config.title_bar.enabled()
            || self.pointer_outside
            || self.shell.locked
            || self.shell.blank
            || self.shell.exclusive().is_some()
            || !self.shell.menus.is_empty()
        {
            return None;
        }
        let &(id, bar, _) = self
            .headers
            .iter()
            .find(|(_, rect, _)| rect.to_f64().contains(at))?;
        let width = bar.size.w - 1;
        let cell = slot((width, bar.size.h - 1));
        let x = at.x - f64::from(bar.loc.x + width - 4 - 2 * cell);
        if x < 0.
            || x >= f64::from(2 * cell)
            || self
                .shell
                .views
                .iter()
                .skip(self.shell.background_count)
                .any(|view| view.rect.to_f64().contains(at) || self.border_hit(view, at))
        {
            return None;
        }
        let action = if x < f64::from(cell) {
            Action::Maximize
        } else {
            Action::Close
        };
        Some(Hit { id, bar, action })
    }

    pub(super) fn title_release(&mut self, start: Hit) {
        if self.title_hit(self.pointer.current_location()) != Some(start)
            || self.pointer.is_grabbed()
        {
            return;
        }
        match start.action {
            // Address the original window directly. Never close a newly focused neighbour.
            Action::Close => {
                if let Some((_, top)) = self.windows.iter().find(|(id, _)| *id == start.id) {
                    top.send_close();
                } else if let Some(x) = self.x11.window(start.id) {
                    let _ = x.close();
                }
            }
            Action::Maximize => {
                self.select_window(start.id);
                let space = self.desktop.current_mut();
                if space.focus == Some(start.id)
                    && space.fullscreen.is_none()
                    && !space.floating(start.id)
                {
                    space.maximized = (space.maximized != Some(start.id)).then_some(start.id);
                    self.repaint = true;
                }
            }
        }
    }
}

pub fn buttons(
    renderer: &mut PixmanRenderer,
    size: (i32, i32),
    ink: [u8; 3],
    style: Style,
) -> Option<Buttons> {
    let cell = slot(size);
    if cell == 0 {
        return None;
    }
    // Only cache the two small controls. Wide title bars never require a full-width texture.
    let (width, height) = (cell * 2, size.1.min(36));
    let mut image = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height).ok()?;
    {
        let c = cairo::Context::new(&image).ok()?;
        let [r, g, b] = ink.map(|v| f64::from(v) / 255.);
        let y = f64::from(height / 2) + 0.5;
        c.set_line_cap(cairo::LineCap::Round);
        c.set_line_join(cairo::LineJoin::Round);
        c.set_line_width(1.45);
        for (i, action) in [Action::Maximize, Action::Close].into_iter().enumerate() {
            let x = f64::from(i as i32 * cell + cell / 2) + 0.5;
            let hot = style.hot == Some(action);
            if style.raised {
                let half = f64::from((height - 5).min(cell - 5).min(18) / 2);
                let (left, right) = (x - half - 1., x + half + 1.);
                let (top, bottom) = (y - half, y + half);
                let bevel = cairo::LinearGradient::new(x, top, x, bottom);
                if hot && action == Action::Close {
                    bevel.add_color_stop_rgb(0., 0.90, 0.29, 0.34);
                    bevel.add_color_stop_rgb(1., 0.69, 0.10, 0.18);
                } else {
                    bevel.add_color_stop_rgba(0., 1., 1., 1., if hot { 0.34 } else { 0.16 });
                    bevel.add_color_stop_rgba(0.52, r, g, b, if hot { 0.17 } else { 0.06 });
                    bevel.add_color_stop_rgba(1., 0., 0., 0., 0.13);
                }
                let arc = std::f64::consts::FRAC_PI_2;
                for (cx, cy, quadrant) in [
                    (right - 3., top + 3., -1.),
                    (right - 3., bottom - 3., 0.),
                    (left + 3., bottom - 3., 1.),
                    (left + 3., top + 3., 2.),
                ] {
                    c.arc(cx, cy, 3., quadrant * arc, (quadrant + 1.) * arc);
                }
                c.close_path();
                c.set_source(&bevel).ok()?;
                c.fill_preserve().ok()?;
                c.set_line_width(1.);
                c.set_source_rgba(0., 0., 0., 0.32);
                c.stroke().ok()?;
                c.set_source_rgba(1., 1., 1., 0.43);
                c.move_to(left + 2., top + 1.);
                c.line_to(right - 2., top + 1.);
                c.stroke().ok()?;
                c.set_line_width(1.35);
            } else if hot {
                if action == Action::Close {
                    c.set_source_rgb(0.76, 0.18, 0.25);
                } else {
                    c.set_source_rgba(r, g, b, 0.16);
                }
                c.arc(
                    x,
                    y,
                    f64::from((height.min(cell) - 2).min(24)) / 2.,
                    0.,
                    std::f64::consts::TAU,
                );
                c.fill().ok()?;
            }
            if hot && action == Action::Close {
                c.set_source_rgb(1., 1., 1.);
            } else {
                c.set_source_rgba(r, g, b, if hot { 1. } else { 0.86 });
            }
            let s = if height < 20 || style.raised { 3. } else { 4. };
            match action {
                Action::Close => {
                    c.move_to(x - s, y - s);
                    c.line_to(x + s, y + s);
                    c.move_to(x + s, y - s);
                    c.line_to(x - s, y + s);
                }
                Action::Maximize if style.maximized => {
                    c.rectangle(x - s - 1., y - s + 1., 2. * s, 2. * s);
                    c.move_to(x - s + 1., y - s - 1.);
                    c.line_to(x + s + 1., y - s - 1.);
                    c.line_to(x + s + 1., y + s - 1.);
                }
                Action::Maximize => c.rectangle(x - s, y - s, 2. * s, 2. * s),
            }
            c.stroke().ok()?;
        }
    }
    let pixels = image.data().ok()?;
    let texture = renderer
        .import_memory(&pixels, Fourcc::Argb8888, (width, height).into(), false)
        .ok()?;
    let bounds = Rectangle::new(
        (size.0 - 4 - width, (size.1 - height) / 2).into(),
        (width, height).into(),
    );
    Some(Buttons { texture, bounds })
}

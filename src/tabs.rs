//! Cache only visible, bounded tab labels. Client titles are plain text, never markup.
use crate::{ServerState, tree::Id};
use pangocairo::{cairo, functions, pango};
use smithay::backend::{
    allocator::Fourcc,
    renderer::{
        ImportMem,
        pixman::{PixmanRenderer, PixmanTexture},
    },
};
use smithay::utils::{Physical, Rectangle};
use std::collections::HashMap;

// A nested container can display the same window in several differently sized headers.
pub type Labels = HashMap<(usize, Id), Label>;

pub struct Label {
    size: (i32, i32),
    ink: [u8; 3],
    style: Option<crate::titlebar::Style>,
    pub buttons: Option<crate::titlebar::Buttons>,
    pub bounds: Rectangle<i32, Physical>,
    pub texture: PixmanTexture,
}

fn render(
    renderer: &mut PixmanRenderer,
    title: &str,
    (w, h): (i32, i32),
    ink: [u8; 3],
    style: Option<crate::titlebar::Style>,
) -> Option<Label> {
    let compact = style.is_some();
    let left = if compact { 21 } else { 8 };
    let right = if compact {
        crate::titlebar::controls_width((w, h), style.unwrap().floating) + 10
    } else {
        8
    };
    // Keep layout and ellipsizing relative to the whole bar. Only allocate pixels
    // for the measured ink, including a small margin for antialiasing.
    let layout = {
        let sample = cairo::ImageSurface::create(cairo::Format::ARgb32, 1, 1).ok()?;
        let context = cairo::Context::new(&sample).ok()?;
        let layout = functions::create_layout(&context);
        layout.set_text(if compact && w < 96 { "" } else { title });
        layout.set_single_paragraph_mode(true);
        let font = match h {
            35.. => "Sans Medium 16px",
            23.. => "Sans Medium 14px",
            _ => "Sans Medium 12px",
        };
        layout.set_font_description(Some(&pango::FontDescription::from_string(font)));
        layout.set_width((w - left - right).max(1) * pango::SCALE);
        layout.set_ellipsize(pango::EllipsizeMode::End);
        layout.set_alignment(if compact {
            pango::Alignment::Left
        } else {
            pango::Alignment::Center
        });
        layout
    };
    let y = (h - layout.pixel_size().1) / 2;
    let (extents, _) = layout.pixel_extents();
    let bounds = Rectangle::new(
        (left + extents.x() - 2, y + extents.y() - 2).into(),
        (extents.width() + 4, extents.height() + 4).into(),
    )
    .intersection(Rectangle::from_size((w, h).into()))
    .unwrap_or_else(|| Rectangle::from_size((1, 1).into()));
    let size = (bounds.size.w, bounds.size.h);
    let mut image = cairo::ImageSurface::create(cairo::Format::ARgb32, size.0, size.1).ok()?;
    {
        let context = cairo::Context::new(&image).ok()?;
        context.move_to(f64::from(left - bounds.loc.x), f64::from(y - bounds.loc.y));
        let [r, g, b] = ink.map(|c| f64::from(c) / 255.);
        context.set_source_rgb(r, g, b);
        functions::show_layout(&context, &layout);
    }
    let pixels = image.data().ok()?;
    let texture = renderer
        .import_memory(&pixels, Fourcc::Argb8888, size.into(), false)
        .ok()?;
    Some(Label {
        size: (w, h),
        style,
        buttons: style.and_then(|s| crate::titlebar::buttons(renderer, (w, h), ink, s)),
        ink,
        bounds,
        texture,
    })
}

impl ServerState {
    pub(super) fn prepare_tab_labels(&mut self) -> bool {
        if self.shell.locked || self.shell.blank {
            self.tab_labels.clear();
            return false;
        }
        let mut changed = false;
        self.tab_labels
            .retain(|&(index, id), _| self.headers.get(index).is_some_and(|header| header.0 == id));
        let light = self.preferences.as_ref().is_some_and(|p| p.light);
        let hover = self.title_hit(self.pointer.current_location());
        for (index, &(id, rect, _)) in self.headers.iter().enumerate() {
            let key = (index, id);
            let floating = index >= self.headers.len() - self.floating_headers;
            let style =
                (floating || self.config.title_bar.enabled()).then(|| crate::titlebar::Style {
                    floating,
                    raised: self.config.title_bar == crate::titlebar::Mode::Thin3d,
                    maximized: self
                        .desktop
                        .locate(id)
                        .is_some_and(|ws| self.desktop.spaces[ws].is_maximized(id)),
                    hot: hover
                        .filter(|hit| hit.id == id && hit.bar == rect)
                        .map(|hit| hit.action),
                });
            let size = (rect.size.w - 1, rect.size.h - 1);
            if size.0 < 32 || size.1 < 14 {
                self.tab_labels.remove(&key);
                continue;
            }
            let ink = if let Some(theme) = &self.config.theme {
                theme.text
            } else if light {
                [45, 39, 34]
            } else {
                [246, 241, 233]
            };
            if self
                .tab_labels
                .get(&key)
                .is_some_and(|label| (label.size, label.ink, label.style) == (size, ink, style))
            {
                continue;
            }
            // A title or app ID change also invalidates a label without moving its bar.
            changed = true;
            self.tab_labels.remove(&key);
            let (app, title) = if let Some((_, top)) = self.windows.iter().find(|(i, _)| *i == id) {
                crate::placement::metadata(top)
            } else if let Some(window) = self.x11.window(id) {
                (window.class(), window.title())
            } else {
                continue;
            };
            let name = if title.trim().is_empty() { app } else { title };
            let title = if name.trim().is_empty() {
                format!("Window {id}")
            } else {
                name.chars().take(256).filter(|c| !c.is_control()).collect()
            };
            if let Some(label) = render(&mut self.renderer, &title, size, ink, style) {
                self.tab_labels.insert(key, label);
            }
        }
        changed
    }
}

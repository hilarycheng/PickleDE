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
use std::collections::HashMap;

// A nested container can display the same window in several differently sized headers.
pub type Labels = HashMap<(usize, Id), Label>;

pub struct Label {
    size: (i32, i32),
    ink: [u8; 3],
    pub texture: PixmanTexture,
}

fn render(
    renderer: &mut PixmanRenderer,
    title: &str,
    (w, h): (i32, i32),
    ink: [u8; 3],
) -> Option<PixmanTexture> {
    let mut image = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).ok()?;
    {
        let context = cairo::Context::new(&image).ok()?;
        let layout = functions::create_layout(&context);
        layout.set_text(title);
        layout.set_single_paragraph_mode(true);
        let font = match h {
            35.. => "Sans Medium 16px",
            23.. => "Sans Medium 14px",
            _ => "Sans Medium 12px",
        };
        layout.set_font_description(Some(&pango::FontDescription::from_string(font)));
        layout.set_width((w - 16) * pango::SCALE);
        layout.set_ellipsize(pango::EllipsizeMode::End);
        layout.set_alignment(pango::Alignment::Center);
        let y = (h - layout.pixel_size().1) / 2;
        context.move_to(8., f64::from(y));
        let [r, g, b] = ink.map(|c| f64::from(c) / 255.);
        context.set_source_rgb(r, g, b);
        functions::show_layout(&context, &layout);
    }
    let pixels = image.data().ok()?;
    renderer
        .import_memory(&pixels, Fourcc::Argb8888, (w, h).into(), false)
        .ok()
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
        for (index, &(id, rect, _)) in self.headers.iter().enumerate() {
            let key = (index, id);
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
                .is_some_and(|label| (label.size, label.ink) == (size, ink))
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
            if let Some(texture) = render(&mut self.renderer, &title, size, ink) {
                self.tab_labels.insert(key, Label { size, ink, texture });
            }
        }
        changed
    }
}

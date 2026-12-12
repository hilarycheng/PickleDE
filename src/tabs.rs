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

pub type Labels = HashMap<Id, Label>;

pub struct Label {
    title: String,
    size: (i32, i32),
    dark_text: bool,
    pub texture: PixmanTexture,
}

fn render(
    renderer: &mut PixmanRenderer,
    title: &str,
    (w, h): (i32, i32),
    dark_text: bool,
) -> Option<PixmanTexture> {
    let mut image = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).ok()?;
    {
        let context = cairo::Context::new(&image).ok()?;
        let layout = functions::create_layout(&context);
        layout.set_text(title);
        layout.set_single_paragraph_mode(true);
        layout.set_font_description(Some(&pango::FontDescription::from_string(
            "Sans Medium 12px",
        )));
        layout.set_width((w - 16) * pango::SCALE);
        layout.set_ellipsize(pango::EllipsizeMode::End);
        layout.set_alignment(pango::Alignment::Center);
        let y = (h - layout.pixel_size().1) / 2;
        context.move_to(8., f64::from(y));
        let ink = if dark_text { 0.1 } else { 1.0 };
        context.set_source_rgb(ink, ink, ink);
        functions::show_layout(&context, &layout);
    }
    let pixels = image.data().ok()?;
    renderer
        .import_memory(&pixels, Fourcc::Argb8888, (w, h).into(), false)
        .ok()
}

impl ServerState {
    pub(super) fn prepare_tab_labels(&mut self) {
        let mut old = std::mem::take(&mut self.tab_labels);
        if self.shell.locked || self.shell.blank {
            return;
        }
        let light = self.preferences.as_ref().is_some_and(|p| p.light);
        for &(id, rect, active) in &self.headers {
            let size = (rect.size.w - 1, rect.size.h - 1);
            if size.0 < 32 || size.1 < 14 {
                continue;
            }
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
            let dark_text = light && !active;
            if let Some(label) = old.remove(&id)
                && (label.size, label.dark_text) == (size, dark_text)
                && label.title == title
            {
                self.tab_labels.insert(id, label);
            } else if let Some(texture) = render(&mut self.renderer, &title, size, dark_text) {
                self.tab_labels.insert(
                    id,
                    Label {
                        title,
                        size,
                        dark_text,
                        texture,
                    },
                );
            }
        }
    }
}

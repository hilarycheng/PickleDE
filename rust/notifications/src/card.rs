//! Notification content geometry and pointer targets use the same logical coordinates.
use crate::{
    config::Config,
    queue::{Data, Notice},
};
use cairo::{Context, Format, ImageSurface};
use pangocairo::{
    functions as pc,
    pango::{self, FontDescription, SCALE, Weight},
};
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Body,
    Close,
    Action(usize),
}
#[derive(Clone, Copy)]
struct Rect {
    i: i32,
    j: i32,
    w: i32,
    h: i32,
}
impl Rect {
    fn contains(self, x: f64, y: f64) -> bool {
        x >= self.i as f64
            && x < (self.i + self.w) as f64
            && y >= self.j as f64
            && y < (self.j + self.h) as f64
    }
    fn round(self, c: &Context, radius: f64) {
        let (x, y, w, h) = (self.i as f64, self.j as f64, self.w as f64, self.h as f64);
        round(c, x, y, w, h, radius)
    }
}
#[derive(Clone)]
pub struct Card {
    pub width: i32,
    pub height: i32,
    pub revision: u64,
    pub image: bool,
    close: Rect,
    title: Rect,
    app: Option<Rect>,
    body: Option<Rect>,
    icon: Rect,
    preview: Option<Rect>,
    progress: Option<Rect>,
    buttons: Vec<Rect>,
}
impl Card {
    pub fn banner_height(&self) -> i32 {
        self.height
    }

    pub fn has_preview(&self) -> bool {
        self.preview.is_some()
    }

    pub fn hit(&self, x: f64, y: f64) -> Option<Target> {
        if !(Rect {
            i: 0,
            j: 0,
            w: self.width,
            h: self.height,
        })
        .contains(x, y)
        {
            return None;
        }
        if self.close.contains(x, y) {
            return Some(Target::Close);
        }
        self.buttons
            .iter()
            .position(|r| r.contains(x, y))
            .map(Target::Action)
            .or(Some(Target::Body))
    }
}
fn round(c: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.).min(h / 2.).max(0.);
    if r == 0. {
        c.rectangle(x, y, w, h);
        return;
    }
    c.new_sub_path();
    c.arc(x + w - r, y + r, r, -PI / 2., 0.);
    c.arc(x + w - r, y + h - r, r, 0., PI / 2.);
    c.arc(x + r, y + h - r, r, PI / 2., PI);
    c.arc(x + r, y + r, r, PI, PI * 1.5);
    c.close_path();
}
fn color(c: &Context, rgb: u32, a: f64) {
    c.set_source_rgba(
        (rgb >> 16) as f64 / 255.,
        ((rgb >> 8) & 255) as f64 / 255.,
        (rgb & 255) as f64 / 255.,
        a,
    );
}

pub struct Canvas {
    layout: pango::Layout,
}
impl Canvas {
    pub fn new() -> cairo::Result<Self> {
        let image = ImageSurface::create(Format::ARgb32, 1, 1)?;
        let ctx = Context::new(&image)?;
        Ok(Self {
            layout: pc::create_layout(&ctx),
        })
    }
    fn setup(&self, text: &str, size: i32, weight: Weight, width: i32, height: i32) -> (i32, i32) {
        let mut font = FontDescription::new();
        font.set_family("Inter, Cantarell, sans-serif");
        font.set_absolute_size((size * SCALE) as f64);
        font.set_weight(weight);
        self.layout.set_font_description(Some(&font));
        self.layout.set_text(text);
        self.layout.set_width(width.max(1) * SCALE);
        self.layout
            .set_height(if height > 0 { height * SCALE } else { -1 });
        self.layout.set_single_paragraph_mode(height <= 0);
        self.layout.set_ellipsize(pango::EllipsizeMode::End);
        self.layout.set_wrap(pango::WrapMode::WordChar);
        self.layout.set_spacing(2 * SCALE);
        self.layout.pixel_size()
    }

    pub fn measure(&self, notice: &Notice, cfg: &Config, width: i32) -> Card {
        let data = &notice.data;
        let size = (cfg.font * 4 + 1) / 3;
        // Keep sender identity in a small header. The image belongs beside the message.
        let side = notice.preview.is_some() && !data.screenshot && width >= 220;
        let icon_size = if side { 18 } else { 38 };
        let icon = Rect {
            i: 14,
            j: if side { 10 } else { 14 },
            w: icon_size,
            h: icon_size,
        };
        let close = Rect {
            i: width - 32,
            j: 4,
            w: 28,
            h: 28,
        };
        let app_x = if side { 39 } else { 64 };
        let app_width = (width - app_x - 36).max(1);
        let mut top = if side { 10 } else { 12 };
        let app = if !data.app.is_empty() && data.app != data.title {
            let h = self
                .setup(&data.app, (size - 3).max(11), Weight::Medium, app_width, 0)
                .1
                .max(if side { icon_size } else { 0 });
            let rect = Rect {
                i: app_x,
                j: top,
                w: app_width,
                h,
            };
            top += h + 3;
            Some(rect)
        } else {
            None
        };
        if side {
            top = top.max(icon.j + icon.h + 3) + 5;
        }
        let mut preview = notice.preview.as_ref().map(|image| {
            let (max_w, max_h) = if side {
                (
                    (width / 4).min(crate::preview::SIDE_WIDTH),
                    crate::preview::SIDE_HEIGHT,
                )
            } else {
                (width - 28, crate::preview::HEIGHT)
            };
            let scale = (f64::from(max_w) / f64::from(image.width()))
                .min(f64::from(max_h) / f64::from(image.height()))
                .min(1.);
            let w = (f64::from(image.width()) * scale).round().max(1.) as i32;
            let h = (f64::from(image.height()) * scale).round().max(1.) as i32;
            Rect {
                i: if side { 14 } else { (width - w) / 2 },
                j: top,
                w,
                h,
            }
        });
        let start = preview.filter(|_| side).map_or(64, |r| r.i + r.w + 12);
        let line = (width - start - if side { 16 } else { 36 }).max(1);
        let header_height = self
            .setup(&data.title, size, Weight::Semibold, line, size * 3)
            .1;
        let title = Rect {
            i: start,
            j: top,
            w: line,
            h: header_height,
        };
        top += header_height;
        let body = if !data.body.is_empty() {
            top += 4;
            let w = (width - start - 16).max(1);
            let h = self
                .setup(&data.body, size - 1, Weight::Normal, w, size * 6)
                .1;
            let rect = Rect {
                i: start,
                j: top,
                w,
                h,
            };
            top += h;
            Some(rect)
        } else {
            None
        };
        top = top.max(icon.j + icon.h);
        if let Some(r) = &mut preview {
            if !side {
                r.j = top + 10;
            }
            top = top.max(r.j + r.h);
        }
        let progress = if data.value.is_some() {
            top += 9;
            let rect = Rect {
                i: start,
                j: top,
                w: (width - start - 16).max(1),
                h: 4,
            };
            top += 4;
            Some(rect)
        } else {
            None
        };
        let mut buttons = vec![];
        let per_line = if width >= 350 { 3 } else { 2 };
        let mut actions = data.actions.as_slice();
        if data.saved.is_some() {
            top += 8;
            buttons.push(Rect {
                i: 14,
                j: top,
                w: width - 28,
                h: size + 15,
            });
            top += size + 15;
            actions = &actions[1..];
        }
        for row in actions.chunks(per_line) {
            top += 8;
            let slot = (width - 22) / row.len() as i32;
            for i in 0..row.len() {
                buttons.push(Rect {
                    i: 14 + slot * i as i32,
                    j: top,
                    w: slot - 6,
                    h: size + 15,
                });
            }
            top += size + 15;
        }
        let height = top + 14;
        Card {
            width,
            height,
            close,
            app,
            icon,
            title,
            body,
            preview,
            progress,
            buttons,
            revision: notice.revision,
            image: notice.image.is_some(),
        }
    }

    fn label(&self, c: &Context, r: Rect, text: &str, size: i32, weight: Weight, center: bool) {
        let (w, h) = self.setup(text, size, weight, r.w, if center { 0 } else { r.h });
        let x = if center { r.i + (r.w - w) / 2 } else { r.i };
        c.move_to(x as f64, (r.j + (r.h - h) / 2) as f64);
        pc::show_layout(c, &self.layout);
    }

    fn application_icon(
        &self,
        c: &Context,
        r: Rect,
        data: &Data,
        image: Option<&ImageSurface>,
        accent: u32,
    ) -> cairo::Result<()> {
        if let Some(surface) = image {
            let scale = r.w as f64 / f64::from(surface.width().max(surface.height()));
            c.save()?;
            c.translate(
                r.i as f64 + (r.w as f64 - f64::from(surface.width()) * scale) / 2.,
                r.j as f64 + (r.h as f64 - f64::from(surface.height()) * scale) / 2.,
            );
            c.scale(scale, scale);
            c.set_source_surface(surface, 0., 0.)?;
            c.paint()?;
            c.restore()?;
        } else {
            r.round(c, 11.);
            color(c, accent, 0.14);
            c.fill()?;
            color(c, accent, 1.);
            let initial = data
                .app
                .chars()
                .chain(data.title.chars())
                .find(|ch| ch.is_alphanumeric())
                .unwrap_or('i')
                .to_uppercase()
                .collect::<String>();
            self.label(c, r, &initial, (r.h / 2).max(11), Weight::Semibold, true);
        }
        Ok(())
    }

    pub fn draw(
        &self,
        c: &Context,
        card: &Card,
        notice: &Notice,
        cfg: &Config,
        hover: Option<Target>,
    ) -> cairo::Result<()> {
        let data = &notice.data;
        let [base, ink, theme, _] = cfg.palette;
        let light = ((base >> 16) * 299 + ((base >> 8) & 255) * 587 + (base & 255) * 114) > 128000;
        let accent = if data.urgent {
            if light { 0xaa282d } else { 0xff8887 }
        } else {
            theme
        };
        c.set_operator(cairo::Operator::Clear);
        c.paint()?;
        c.set_operator(cairo::Operator::Over);
        let (w, h) = (card.width as f64, card.banner_height() as f64);
        round(
            c,
            0.5,
            0.5,
            w - 1.,
            h - 1.,
            (cfg.radius as f64 - 0.5).max(0.),
        );
        color(c, base, 1.);
        c.fill_preserve()?;
        if hover == Some(Target::Body) && data.default {
            color(c, accent, 0.06);
            c.fill_preserve()?;
        }
        color(c, accent, 1.);
        c.set_line_width(1.);
        c.stroke()?;
        if hover == Some(Target::Close) {
            card.close.round(c, 6.);
            color(c, accent, 0.22);
            c.fill()?;
        }
        color(c, ink, 0.9);
        self.label(c, card.close, "×", 19, Weight::Medium, true);
        for (index, (rect, action)) in card.buttons.iter().zip(&data.actions).enumerate() {
            let primary = data.saved.is_some() && index == 0;
            let hovered = hover == Some(Target::Action(index));
            rect.round(c, 7.);
            color(
                c,
                if primary || hovered { accent } else { ink },
                if hovered {
                    0.32
                } else if primary {
                    0.19
                } else {
                    0.09
                },
            );
            c.fill()?;
            color(c, ink, 1.);
            self.label(
                c,
                *rect,
                &action.title,
                (cfg.font * 4 / 3 - 1).max(11),
                Weight::Medium,
                true,
            );
        }
        self.application_icon(c, card.icon, data, notice.image.as_ref(), accent)?;
        let size = (cfg.font * 4 + 1) / 3;
        if let Some(r) = card.app {
            color(c, accent, 1.);
            self.label(c, r, &data.app, (size - 3).max(11), Weight::Medium, false);
        }
        color(c, ink, 1.);
        self.label(c, card.title, &data.title, size, Weight::Semibold, false);
        if let Some(body) = card.body {
            color(c, ink, 0.85);
            self.label(c, body, &data.body, size - 1, Weight::Normal, false);
        }
        if let (Some(r), Some(image)) = (card.preview, notice.preview.as_ref()) {
            c.save()?;
            r.round(c, f64::from(cfg.radius.min(8)));
            c.clip();
            c.translate(f64::from(r.i), f64::from(r.j));
            c.scale(
                f64::from(r.w) / f64::from(image.width()),
                f64::from(r.h) / f64::from(image.height()),
            );
            c.set_source_surface(image, 0., 0.)?;
            c.source().set_filter(cairo::Filter::Good);
            c.paint()?;
            c.restore()?;
        }
        if let (Some(r), Some(value)) = (card.progress, data.value) {
            r.round(c, 2.);
            color(c, ink, 0.14);
            c.fill()?;
            if value > 0 {
                let active = Rect {
                    w: (value * r.w / 100).max(1),
                    ..r
                };
                active.round(c, 2.);
                color(c, accent, 1.);
                c.fill()?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glib::variant::ToVariant;
    use std::collections::HashMap;
    #[test]
    fn nt10_saved_capture_popup_exposes_all_actions_without_truncation() {
        let name = "PickleDE-20260101-120000-abc123.png";
        let path = glib::home_dir().join("Pictures/Screenshots").join(name);
        let params = (
            "PickleDE",
            0u32,
            "camera-photo",
            "Screenshot saved",
            name,
            vec![
                "default", "Copy", "copy", "Copy", "open", "Open", "markup", "Markup", "folder",
                "Folder", "trash", "Delete",
            ],
            HashMap::from([
                ("image-path", path.to_str().unwrap().to_variant()),
                ("x-picklede-screenshot", true.to_variant()),
            ]),
            10000i32,
        )
            .to_variant();
        let (_, data) = Data::read(&params).unwrap();
        assert_eq!(data.saved.as_ref(), Some(&path));
        let notice = Notice {
            id: 8,
            revision: 1,
            data,
            image: None,
            preview: Some(ImageSurface::create(Format::ARgb32, 640, 320).unwrap()),
            deadline: None,
            remaining: None,
            visible: true,
        };
        let canvas = Canvas::new().unwrap();
        let theme = Config::parse(&serde_json::Value::Null);
        for width in [300, 364, 420] {
            let card = canvas.measure(&notice, &theme, width);
            assert_eq!(card.buttons.len(), 5);
            for (i, rect) in card.buttons.iter().enumerate() {
                assert!(rect.j + rect.h <= card.banner_height());
                assert_eq!(
                    card.hit((rect.i + 1).into(), (rect.j + 1).into()),
                    Some(Target::Action(i))
                );
            }
        }
    }

    #[test]
    fn close_and_action_hit_boxes_follow_width() {
        let params = (
            "Example",
            0u32,
            "",
            "Calendar",
            "Hello",
            vec!["default", "Open", "later", "Later"],
            HashMap::<String, glib::Variant>::new(),
            -1,
        )
            .to_variant();
        let (_, data) = Data::read(&params).unwrap();
        let mut notice = Notice {
            id: 7,
            revision: 1,
            data,
            image: None,
            preview: None,
            deadline: None,
            remaining: None,
            visible: true,
        };
        let theme = Config::parse(&serde_json::Value::Null);
        let canvas = Canvas::new().unwrap();
        for width in [300, 364, 420] {
            notice.preview = None;
            notice.data.screenshot = false;
            let card = canvas.measure(&notice, &theme, width);
            assert_eq!(card.hit((width - 18) as f64, 18.), Some(Target::Close));
            assert_eq!(card.hit(18., 18.), Some(Target::Body));
            assert_eq!(
                card.hit(18., (card.height - 20) as f64),
                Some(Target::Action(0))
            );
            assert_eq!(card.hit(width as f64, 18.), None);

            notice.preview = Some(ImageSurface::create(Format::ARgb32, 640, 320).unwrap());
            let compact = canvas.measure(&notice, &theme, width);
            let left = compact.preview.unwrap();
            assert_eq!(left.i, 14);
            assert!(left.i + left.w < compact.title.i);
            assert!(compact.icon.j + compact.icon.h < left.j);
            assert!(compact.icon.i + compact.icon.w < compact.app.unwrap().i);
            assert_eq!(left.j, compact.title.j);
            assert_eq!(compact.body.unwrap().i, compact.title.i);
            assert!(left.j + left.h < compact.buttons[0].j);
            assert_eq!(compact.hit(20., f64::from(left.j + 4)), Some(Target::Body));
            assert_eq!(compact.hit(f64::from(width - 18), 18.), Some(Target::Close));
            notice.data.screenshot = true;
            let extended = canvas.measure(&notice, &theme, width);
            assert!(compact.height < extended.height);
            let preview = extended.preview.unwrap();
            let body = extended.body.unwrap();
            assert_eq!(preview.w, preview.h * 2);
            assert!(preview.i >= 14 && preview.i + preview.w <= width - 14);
            assert!(preview.j > body.j + body.h);
            assert!(extended.buttons[0].j > preview.j + preview.h);
            for popup in [&card, &compact, &extended] {
                for button in &popup.buttons {
                    assert!(
                        button.j + button.h <= popup.banner_height(),
                        "NT09 clipped action"
                    );
                }
            }
            assert_eq!(extended.height, card.height + 10 + preview.h);
            assert_eq!(
                extended.hit(f64::from(width - 18), 18.),
                Some(Target::Close)
            );
            assert_eq!(
                extended.hit(100., f64::from(card.height - 20)),
                Some(Target::Body)
            );
            assert_eq!(
                extended.hit(18., f64::from(extended.height - 20)),
                Some(Target::Action(0))
            );
        }
    }

    #[test]
    fn nt11_popup_actions_paint_labels_inside_each_hit_box() {
        let canvas = Canvas::new().unwrap();
        let cfg = Config::parse(&serde_json::Value::Null);
        let params = (
            "PickleDE",
            0u32,
            "",
            "Screenshot saved",
            "Capture",
            vec![
                "copy", "Copy", "open", "Open", "markup", "Markup", "folder", "Folder", "trash",
                "Delete",
            ],
            HashMap::<String, glib::Variant>::new(),
            -1,
        )
            .to_variant();
        let mut queue = crate::queue::Queue::default();
        queue.push(0, Data::read(&params).unwrap().1);
        let notice = queue.iter_mut().next().unwrap();
        let card = canvas.measure(notice, &cfg, 364);
        assert_eq!(card.buttons.len(), 5);
        let mut image =
            ImageSurface::create(Format::ARgb32, card.width, card.banner_height()).unwrap();
        canvas
            .draw(&Context::new(&image).unwrap(), &card, notice, &cfg, None)
            .unwrap();
        let stride = image.stride();
        let bytes = image.data().unwrap();
        for rect in card.buttons.iter().chain([&card.close]) {
            let pixel = |x, y| {
                let i = (y * stride + x * 4) as usize;
                &bytes[i..i + 4]
            };
            let background = pixel(rect.i + 5, rect.j + rect.h / 2);
            assert!(
                (rect.j + 4..rect.j + rect.h - 4)
                    .any(|y| (rect.i + 6..rect.i + rect.w - 6).any(|x| pixel(x, y) != background))
            );
        }
    }

    #[test]
    fn thumbnail_and_app_icon_paint_separate_pixels() {
        let solid = |w, h, value: u32| {
            ImageSurface::create_for_data(
                value.to_ne_bytes().repeat((w * h) as usize),
                Format::ARgb32,
                w,
                h,
                w * 4,
            )
            .unwrap()
        };
        let cfg = Config::parse(&serde_json::Value::Null);
        let canvas = Canvas::new().unwrap();
        let mut queue = crate::queue::Queue::default();
        let params = (
            "Photo",
            0u32,
            "",
            "Finished",
            "Preview",
            vec!["show", "Show"],
            HashMap::from([("value", 50i32.to_variant())]),
            -1,
        )
            .to_variant();
        queue.push(0, Data::read(&params).unwrap().1);
        let notice = queue.iter_mut().next().unwrap();
        notice.image = Some(solid(38, 38, 0xffff0000));
        notice.preview = Some(solid(200, 400, 0xff00ff00));
        let card = canvas.measure(notice, &cfg, cfg.width);
        let preview = card.preview.unwrap();
        assert_eq!(preview.h, 72);
        assert_eq!(preview.w * 2, preview.h);
        assert!(card.progress.unwrap().j > preview.j + preview.h);
        let mut result = ImageSurface::create(Format::ARgb32, card.width, card.height).unwrap();
        canvas
            .draw(&Context::new(&result).unwrap(), &card, notice, &cfg, None)
            .unwrap();
        let stride = result.stride();
        let bytes = result.data().unwrap();
        for (r, color) in [(card.icon, 0xffff0000u32), (preview, 0xff00ff00u32)] {
            let pos = ((r.j + r.h / 2) * stride + (r.i + r.w / 2) * 4) as usize;
            assert_eq!(bytes[pos..pos + 4], color.to_ne_bytes());
        }
    }
}

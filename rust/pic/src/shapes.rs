//! All geometry, including the width of strokes, is in original image pixels.
use gtk::{
    cairo::{self, Context, Error, ImageSurface},
    pango,
};
use picklede_pic::Size;
use std::f64::consts::TAU;

pub type Point = (f64, f64);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Circle,
    Rectangle,
    Arrow,
    Pen,
    Eraser,
    Text,
    Highlight,
    Crop,
    Redact,
    Rotate,
}

impl Tool {
    pub const TOOLS: [Self; 9] = [
        Self::Circle,
        Self::Rectangle,
        Self::Arrow,
        Self::Pen,
        Self::Eraser,
        Self::Text,
        Self::Highlight,
        Self::Crop,
        Self::Redact,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Circle => "Circle",
            Self::Rectangle => "Rectangle",
            Self::Arrow => "Arrow",
            Self::Pen => "Pen",
            Self::Eraser => "Eraser",
            Self::Text => "Text",
            Self::Highlight => "Highlight",
            Self::Crop => "Crop",
            Self::Redact => "Redact",
            Self::Rotate => "Rotate",
        }
    }
}

// Keep replay time and memory bounded even if a pointer delivers unusually dense motion.
pub const MAX_EDITS: usize = 1024;
pub const MAX_POINTS: usize = 65536;

#[derive(Clone)]
pub struct Mark {
    pub tool: Tool,
    pub points: Vec<Point>,
    pub text: String,
    pub from: Point,
    pub to: Point,
    pub width: f64,
    pub color: [u8; 3],
}

impl Mark {
    pub fn new(tool: Tool, from: Point, width: f64, color: [u8; 3]) -> Self {
        Self {
            tool,
            from,
            to: from,
            width,
            color,
            points: vec![],
            text: String::new(),
        }
    }

    pub fn update(&mut self, to: Point) {
        if matches!(self.tool, Tool::Pen | Tool::Eraser)
            && self.points.len() < 8192
            && (to.0 - self.to.0).hypot(to.1 - self.to.1) >= 0.75
        {
            self.points.push(self.to);
        }
        self.to = to;
    }

    pub fn valid(&self) -> bool {
        let (dx, dy) = (
            (self.from.0 - self.to.0).abs(),
            (self.from.1 - self.to.1).abs(),
        );
        match self.tool {
            Tool::Rotate | Tool::Pen | Tool::Eraser => true,
            Tool::Arrow => dx.hypot(dy) >= 2.,
            Tool::Text => !self.text.trim().is_empty(),
            _ => dx >= 1. && dy >= 1.,
        }
    }

    fn bounds(&self) -> (f64, f64, f64, f64) {
        let x = self.from.0.min(self.to.0).floor();
        let y = self.from.1.min(self.to.1).floor();
        (
            x,
            y,
            self.from.0.max(self.to.0).ceil() - x,
            self.from.1.max(self.to.1).ceil() - y,
        )
    }

    pub fn draw(&self, cr: &Context) -> Result<(), Error> {
        if !self.valid() {
            return Ok(());
        }
        cr.save()?;
        cr.set_line_cap(cairo::LineCap::Round);
        cr.set_line_join(cairo::LineJoin::Round);
        self.stroke(cr)?;
        cr.restore()
    }

    fn stroke(&self, cr: &Context) -> Result<(), Error> {
        let [r, g, b] = self.color.map(|v| v as f64 / 255.);
        cr.set_source_rgb(r, g, b);
        cr.set_line_width(self.width);
        let (x, y) = self.from;
        let (dx, dy) = (self.to.0 - x, self.to.1 - y);
        match self.tool {
            Tool::Rotate => return Ok(()),
            Tool::Crop | Tool::Rectangle | Tool::Redact | Tool::Highlight => {
                let (x, y, w, h) = self.bounds();
                cr.rectangle(x, y, w, h);
                match self.tool {
                    Tool::Redact => {
                        cr.set_antialias(cairo::Antialias::None);
                        cr.set_operator(cairo::Operator::Source);
                        cr.set_source_rgb(0., 0., 0.);
                        return cr.fill();
                    }
                    Tool::Highlight => {
                        cr.set_source_rgba(r, g, b, 0.38);
                        return cr.fill();
                    }
                    Tool::Crop => cr.set_dash(&[6., 4.], 0.),
                    _ => (),
                }
                return cr.stroke();
            }
            Tool::Text => {
                let layout = pangocairo::functions::create_layout(cr);
                let mut font = pango::FontDescription::from_string("Sans Bold");
                font.set_absolute_size((self.width * 4. + 10.) * pango::SCALE as f64);
                layout.set_font_description(Some(&font));
                layout.set_text(&self.text);
                cr.move_to(x, y);
                pangocairo::functions::show_layout(cr, &layout);
                return cr.status();
            }
            Tool::Pen | Tool::Eraser => {
                if self.tool == Tool::Eraser {
                    cr.set_operator(cairo::Operator::Clear);
                    cr.set_line_width(self.width * 3.);
                }
                cr.move_to(x, y);
                for &(px, py) in &self.points {
                    cr.line_to(px, py)
                }
                cr.line_to(self.to.0, self.to.1);
                return cr.stroke();
            }
            Tool::Arrow => {
                let (end_x, end_y) = self.to;
                let angle = dy.atan2(dx);
                let length = (self.width * 3.5 + 6.).min(dx.hypot(dy) * 0.6);
                cr.move_to(x, y);
                cr.line_to(end_x, end_y);
                for a in [angle + 0.52, angle - 0.52] {
                    cr.move_to(end_x, end_y);
                    cr.line_to(end_x - length * a.cos(), end_y - length * a.sin());
                }
                return cr.stroke();
            }
            Tool::Circle => (),
        }
        cr.save()?;
        cr.translate(x + dx * 0.5, y + dy * 0.5);
        cr.scale(dx.abs() * 0.5, dy.abs() * 0.5);
        cr.arc(0., 0., 1., 0., TAU);
        cr.restore()?;
        cr.stroke()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub crop: (f64, f64, f64, f64),
    pub turns: u8,
}

impl Layout {
    pub fn after(size: Size, marks: &[Mark]) -> Self {
        let mut crop = (0., 0., size.0 as f64, size.1 as f64);
        let mut turns = 0;
        for mark in marks {
            match mark.tool {
                Tool::Rotate => turns = (turns + 1) % 4,
                Tool::Crop if mark.valid() => {
                    let (x, y, w, h) = mark.bounds();
                    let left = x.max(crop.0);
                    let top = y.max(crop.1);
                    let right = (x + w).min(crop.0 + crop.2);
                    let bottom = (y + h).min(crop.1 + crop.3);
                    if right > left && bottom > top {
                        crop = (left, top, right - left, bottom - top);
                    }
                }
                _ => (),
            }
        }
        Self { crop, turns }
    }

    pub fn output(self) -> Size {
        let (_, _, w, h) = self.crop;
        if self.turns % 2 == 0 {
            (w as i32, h as i32)
        } else {
            (h as i32, w as i32)
        }
    }

    pub fn view(self, canvas: Size, zoom: Option<f64>, pan: Point) -> View {
        let (width, height) = self.output();
        let scale = zoom.unwrap_or_else(|| {
            (canvas.0.max(1) as f64 / width as f64)
                .min(canvas.1.max(1) as f64 / height as f64)
                .min(1.)
        });
        let axis = |viewport: i32, n: i32, pan: f64| {
            let edge = ((n as f64 * scale - viewport as f64) * 0.5).max(0.);
            let delta = pan.clamp(-edge, edge);
            (viewport as f64 * 0.5 + delta, delta)
        };
        let (cx, px) = axis(canvas.0, width, pan.0);
        let (cy, py) = axis(canvas.1, height, pan.1);
        let (x, y, w, h) = self.crop;
        let mut matrix = cairo::Matrix::identity();
        matrix.translate(cx, cy);
        matrix.rotate(self.turns as f64 * TAU * 0.25);
        matrix.scale(scale, scale);
        matrix.translate(-x - w * 0.5, -y - h * 0.5);
        // Integer-aligned 1:1 rendering preserves each source pixel on odd-sized canvases.
        if scale == 1. {
            matrix.set_x0(matrix.x0().round());
            matrix.set_y0(matrix.y0().round());
        }
        View {
            matrix,
            scale,
            crop: self.crop,
            pan: (px, py),
        }
    }
}

#[derive(Clone, Copy)]
pub struct View {
    matrix: cairo::Matrix,
    crop: (f64, f64, f64, f64),
    pub scale: f64,
    pub pan: Point,
}

impl View {
    pub fn image_point(&self, point: Point) -> Point {
        let (x, y, w, h) = self.crop;
        let (px, py) = self
            .matrix
            .try_invert()
            .expect("Positive view scale")
            .transform_point(point.0, point.1);
        (px.clamp(x, x + w), py.clamp(y, y + h))
    }

    pub fn paint(
        &self,
        cr: &Context,
        size: Size,
        source: &ImageSurface,
        marks: &[Mark],
        draft: Option<&Mark>,
    ) -> Result<(), Error> {
        cr.save()?;
        cr.transform(self.matrix);
        let (x, y, w, h) = self.crop;
        cr.rectangle(x, y, w, h);
        cr.clip();
        cr.save()?;
        cr.scale(
            size.0 as f64 / source.width() as f64,
            size.1 as f64 / source.height() as f64,
        );
        cr.set_source_surface(source, 0., 0.)?;
        cr.source().set_extend(cairo::Extend::Pad);
        if self.scale >= 1. && size == (source.width(), source.height()) {
            cr.source().set_filter(cairo::Filter::Nearest);
        }
        cr.paint()?;
        cr.restore()?;
        paint_marks(cr, marks, draft)?;
        cr.restore()
    }
}

pub fn paint_marks(cr: &Context, marks: &[Mark], draft: Option<&Mark>) -> Result<(), Error> {
    // Allocate an annotation layer only when erasing. Never clear the source pixels.
    let erasing = marks.iter().chain(draft).any(|m| m.tool == Tool::Eraser);
    if erasing {
        cr.push_group();
    }
    for op in marks.iter().filter(|m| m.tool != Tool::Crop).chain(draft) {
        if op.tool != Tool::Redact {
            op.draw(cr)?;
        }
    }
    if erasing {
        cr.pop_group_to_source()?;
        cr.paint()?;
    }
    // An eraser must never reveal the contents of a still-active redaction.
    for op in marks.iter().chain(draft).filter(|m| m.tool == Tool::Redact) {
        op.draw(cr)?;
    }
    Ok(())
}

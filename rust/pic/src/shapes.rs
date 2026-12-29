//! All geometry, including the width of strokes, is in original image pixels.
use gtk::cairo::{Context, Error, ImageSurface};
use picklede_pic::Size;
use std::f64::consts::TAU;

pub type Point = (f64, f64);

#[derive(Clone)]
pub struct Mark {
    pub from: Point,
    pub to: Point,
    pub width: f64,
    pub color: [u8; 3],
}

impl Mark {
    pub fn draw(&self, cr: &Context) -> Result<(), Error> {
        let [r, g, b] = self.color.map(|v| v as f64 / 255.);
        cr.set_source_rgb(r, g, b);
        cr.set_line_width(self.width);
        let (x, y) = self.from;
        let (dx, dy) = (self.to.0 - x, self.to.1 - y);
        if dx.abs() < 1. || dy.abs() < 1. {
            return Ok(());
        }
        cr.save()?;
        cr.translate(x + dx * 0.5, y + dy * 0.5);
        cr.scale(dx.abs() * 0.5, dy.abs() * 0.5);
        cr.arc(0., 0., 1., 0., TAU);
        cr.restore()?;
        cr.stroke()
    }
}

#[derive(Clone, Copy)]
pub struct View {
    offset: Point,
    scale: f64,
}

impl View {
    pub fn fit(canvas: Size, size: Size) -> Self {
        let scale = (canvas.0.max(1) as f64 / size.0 as f64)
            .min(canvas.1.max(1) as f64 / size.1 as f64)
            .min(1.);
        Self {
            scale,
            offset: (
                (canvas.0 as f64 - size.0 as f64 * scale) * 0.5,
                (canvas.1 as f64 - size.1 as f64 * scale) * 0.5,
            ),
        }
    }

    pub fn image_point(&self, point: Point) -> Point {
        (
            (point.0 - self.offset.0) / self.scale,
            (point.1 - self.offset.1) / self.scale,
        )
    }

    pub fn paint(
        &self,
        cr: &Context,
        size: Size,
        source: &ImageSurface,
        marks: &[Mark],
    ) -> Result<(), Error> {
        cr.save()?;
        cr.translate(self.offset.0, self.offset.1);
        cr.scale(self.scale, self.scale);
        cr.rectangle(0., 0., size.0 as f64, size.1 as f64);
        cr.clip();
        cr.save()?;
        cr.scale(
            size.0 as f64 / source.width() as f64,
            size.1 as f64 / source.height() as f64,
        );
        cr.set_source_surface(source, 0., 0.)?;
        cr.paint()?;
        cr.restore()?;
        for op in marks {
            op.draw(cr)?
        }
        cr.restore()
    }
}

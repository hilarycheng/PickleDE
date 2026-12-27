use anyhow::{Result, ensure};
use cairo::{Context, FontSlant, FontWeight, Format, ImageSurface, LineCap};
use memmap2::MmapMut;
use rustix::fs::{MemfdFlags, memfd_create};
use std::{f64::consts::PI, fs::File};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Ready,
    Input,
    Checking,
    Failure,
    Overflow,
    Unavailable,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Status {
    pub mode: Mode,
    pub caps: bool,
}

fn label(ctx: &Context, y: f64, size: f64, weight: FontWeight, value: &str) -> Result<()> {
    ctx.select_font_face("Sans", FontSlant::Normal, weight);
    ctx.set_font_size(size);
    let ext = ctx.text_extents(value)?;
    ctx.move_to((-ext.width() / 2. - ext.x_bearing()).round(), y);
    ctx.show_text(value)?;
    Ok(())
}

fn draw(ctx: &Context, width: i32, height: i32, base: [u8; 3], status: Status) -> Result<()> {
    let [r, g, b] = base.map(|v| f64::from(v) / 255.);
    ctx.set_source_rgb(r, g, b);
    ctx.paint()?;
    let dark = r * 0.21 + g * 0.72 + b * 0.07 <= 0.54;
    let ink = if dark { 1. } else { 0. };
    let error = matches!(
        status.mode,
        Mode::Failure | Mode::Overflow | Mode::Unavailable
    );
    let accent = match (dark, error) {
        (true, true) => [1., 0.57, 0.48],
        (true, false) => [0.56, 0.88, 0.81],
        (false, true) => [0.63, 0.14, 0.10],
        (false, false) => [0.03, 0.35, 0.32],
    };
    ctx.translate((width / 2).into(), (height / 2).into());
    let scale = (f64::from(width) / 470.)
        .min(f64::from(height) / 315.)
        .min(1.);
    ctx.scale(scale, scale);
    let [r, g, b] = accent;
    ctx.set_source_rgba(r, g, b, 0.13);
    ctx.arc(0., -51., 38., 0., PI * 2.);
    ctx.fill()?;
    ctx.set_source_rgb(r, g, b);
    ctx.set_line_cap(LineCap::Round);
    ctx.set_line_width(3.);
    ctx.move_to(-9., -54.);
    ctx.arc(0., -59., 9., PI, PI * 2.);
    ctx.line_to(9., -54.);
    ctx.stroke()?;
    ctx.rectangle(-14., -54., 28., 20.);
    ctx.stroke()?;
    ctx.move_to(0., -46.);
    ctx.line_to(0., -42.);
    ctx.stroke()?;
    ctx.set_source_rgb(ink, ink, ink);
    label(ctx, 29., 25., FontWeight::Bold, "Screen locked")?;
    let message = match status.mode {
        Mode::Ready => "Type your password and press Enter",
        Mode::Input => "Press Enter to unlock  ·  Esc to clear",
        Mode::Checking => "Checking password…",
        Mode::Failure => "Unable to unlock. Please try again.",
        Mode::Overflow => "Password is too long. Press Esc to clear.",
        Mode::Unavailable => "Secure input unavailable. Please try again.",
    };
    if error {
        ctx.set_source_rgb(r, g, b);
    } else {
        ctx.set_source_rgba(ink, ink, ink, 0.78);
    }
    label(ctx, 63., 16., FontWeight::Normal, message)?;
    if status.caps {
        ctx.set_source_rgb(r, g, b);
        label(ctx, 97., 14., FontWeight::Bold, "Caps Lock is on")?;
    }
    Ok(())
}

// Every update gets an independent, opaque, anonymous SHM buffer. Neither the
// number of characters nor any part of the password is drawn.
pub struct Frame {
    pub file: File,
    pub stride: i32,
    pub bytes: i32,
}

pub fn render(width: i32, height: i32, base: [u8; 3], status: Status) -> Result<Frame> {
    ensure!(width > 0 && height > 0, "invalid lock size");
    let stride = Format::Rgb24.stride_for_width(width as u32)?;
    let bytes = stride
        .checked_mul(height)
        .filter(|&n| n <= 256 << 20)
        .ok_or_else(|| anyhow::anyhow!("oversized lock surface"))?;
    let file = File::from(memfd_create("picklede-lock", MemfdFlags::CLOEXEC)?);
    file.set_len(bytes as u64)?;
    // No descriptors are shared with the compositor until drawing finishes.
    let mmap = unsafe { MmapMut::map_mut(&file)? };
    let surface = ImageSurface::create_for_data(mmap, Format::Rgb24, width, height, stride)?;
    let ctx = Context::new(&surface)?;
    draw(&ctx, width, height, base, status)?;
    surface.flush();
    surface.status()?;
    Ok(Frame {
        file,
        stride,
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::FileExt;

    #[test]
    fn opaque_background_follows_palette() {
        for base in [[5, 10, 17], [246, 241, 233]] {
            let frame = render(640, 360, base, Status::default()).unwrap();
            let mut bytes = [0; 4];
            frame.file.read_exact_at(&mut bytes, 0).unwrap();
            assert_eq!(u32::from_ne_bytes(bytes).to_be_bytes()[1..], base);
            assert_eq!(frame.bytes, 640 * 360 * 4);
        }
        assert!(render(i32::MAX, 2, [0; 3], Status::default()).is_err());
    }
}

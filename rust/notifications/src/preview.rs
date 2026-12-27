//! Notification attachments are local raster images or freedesktop RGB(A) bytes.
use crate::icon::Pixels;
use cairo::{Format, ImageSurface};
use gdk_pixbuf::{Colorspace, InterpType, Pixbuf, PixbufLoader, prelude::*};
use glib::Variant;
use std::{
    fs::File,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

pub const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_PIXELS: i64 = 4096 * 2160;
pub const HEIGHT: i32 = 156;
const WIDTH: i32 = 420 - 28;
pub const SIDE_WIDTH: i32 = 104;
pub const SIDE_HEIGHT: i32 = 72;

pub enum Preview {
    Raw(Variant),
    File(PathBuf),
}

pub fn local_path(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.len() > 4096 || name.contains('\0') {
        return None;
    }
    let path = if name.starts_with("file:") {
        let (file, host) = glib::filename_from_uri(name).ok()?;
        if host
            .as_ref()
            .is_some_and(|h| !h.is_empty() && h != "localhost")
        {
            return None;
        }
        file
    } else {
        PathBuf::from(name)
    };
    (path.is_absolute() && !path.as_os_str().as_encoded_bytes().starts_with(b"//")).then_some(path)
}

fn dimensions(w: i32, h: i32, screenshot: bool) -> Option<(i32, i32)> {
    if !(1..=8192).contains(&w)
        || !(1..=8192).contains(&h)
        || i64::from(w) * i64::from(h) > MAX_PIXELS
    {
        return None;
    }
    // Keep at most one 2× thumbnail per decoded notification, including on HiDPI screens.
    let (max_w, max_h) = if screenshot {
        (WIDTH, HEIGHT)
    } else {
        (SIDE_WIDTH, SIDE_HEIGHT)
    };
    let scale = (f64::from(max_w * 2) / f64::from(w))
        .min(f64::from(max_h * 2) / f64::from(h))
        .min(1.);
    let size = |x| ((f64::from(x) * scale).round() as i32).max(1);
    Some((size(w), size(h)))
}

// Check dimensions before starting a decoder. Some loaders allocate the entire
// original image even when asked to return a thumbnail.
fn raster_header(bytes: &[u8]) -> Option<(&'static str, i32, i32)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
        let w = i32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
        let h = i32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
        return Some(("png", w, h));
    }
    // JPEG segments include their two length bytes, excluding the marker.
    let mut rest = bytes.strip_prefix(&[0xff, 0xd8])?;
    while let Some(after) = rest.strip_prefix(&[0xff]) {
        rest = after;
        while let Some(next) = rest.strip_prefix(&[0xff]) {
            rest = next;
        }
        let (&marker, segment) = rest.split_first()?;
        let len = u16::from_be_bytes(segment.get(..2)?.try_into().ok()?) as usize;
        if len < 2 || len > segment.len() || matches!(marker, 0xd9 | 0xda) {
            return None;
        }
        if matches!(marker, 0xc0..=0xc2) && len >= 8 {
            let h = u16::from_be_bytes([segment[3], segment[4]]);
            let w = u16::from_be_bytes([segment[5], segment[6]]);
            return Some(("jpeg", i32::from(w), i32::from(h)));
        }
        rest = &segment[len..];
    }
    None
}

fn file_image(path: &Path, screenshot: bool) -> Option<Pixbuf> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES as u64 {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize + 1);
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_BYTES {
        return None;
    }
    // Use an explicit raster loader. A disguised document cannot reference remote content.
    let (format, w, h) = raster_header(&bytes)?;
    let (width, height) = dimensions(w, h, screenshot)?;
    let loader = PixbufLoader::with_type(format).ok()?;
    loader.set_size(width, height);
    let result = loader.write(&bytes);
    loader.close().ok()?;
    result.ok()?;
    loader.pixbuf()?.apply_embedded_orientation()
}

fn raw_image(raw: Variant) -> Option<Pixbuf> {
    if raw.type_().as_str() != "(iiibiiay)" || raw.size() > MAX_BYTES + 64 {
        return None;
    }
    let (width, height, stride, alpha, bits, channels, data) = (
        raw.child_value(0).get::<i32>()?,
        raw.child_value(1).get::<i32>()?,
        raw.child_value(2).get::<i32>()?,
        raw.child_value(3).get::<bool>()?,
        raw.child_value(4).get::<i32>()?,
        raw.child_value(5).get::<i32>()?,
        raw.child_value(6).data_as_bytes(),
    );
    dimensions(width, height, false)?;
    if bits != 8
        || channels != if alpha { 4 } else { 3 }
        || !(width * channels..=32768).contains(&stride)
        || data.len() > MAX_BYTES
        || data.len() < ((height - 1) * stride + width * channels) as usize
    {
        return None;
    }
    Some(Pixbuf::from_bytes(
        &data,
        Colorspace::Rgb,
        alpha,
        bits,
        width,
        height,
        stride,
    ))
}

impl Preview {
    pub fn decode(self, screenshot: bool) -> Option<Pixels> {
        let image = match self {
            Self::Raw(v) => raw_image(v)?,
            Self::File(path) => file_image(&path, screenshot)?,
        };
        let (w, h) = dimensions(image.width(), image.height(), screenshot)?;
        let image = if (w, h) == (image.width(), image.height()) {
            image
        } else {
            image.scale_simple(w, h, InterpType::Bilinear)?
        };
        Pixels::rgba(
            w,
            h,
            image.rowstride(),
            image.n_channels(),
            &image.read_pixel_bytes(),
        )
    }
}

pub fn surface(pixels: Pixels) -> Option<ImageSurface> {
    ImageSurface::create_for_data(
        pixels.data,
        Format::ARgb32,
        pixels.width,
        pixels.height,
        pixels.width * 4,
    )
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glib::variant::ToVariant;
    use rustix::fs::{MemfdFlags, memfd_create};
    use std::{io::Write, os::fd::AsRawFd};

    #[test]
    fn paths_accept_local_files_only() {
        for path in [
            "/tmp/a b",
            "file:///tmp/a%20b",
            "file://localhost/tmp/a%20b",
        ] {
            assert_eq!(local_path(path).unwrap(), Path::new("/tmp/a b"));
        }
        for path in [
            "",
            "relative",
            "https://host/pic.png",
            "file://host/pic.png",
            "//host/pic.png",
            "file:////host/pic.png",
            "data:image/png;base64,",
        ] {
            assert!(local_path(path).is_none(), "{path}");
        }
        assert!(file_image(Path::new("/dev/null"), false).is_none());
    }

    fn decode_file(bytes: &[u8]) -> Option<Pixels> {
        let mut file = File::from(memfd_create(c"notification-test", MemfdFlags::CLOEXEC).unwrap());
        file.write_all(bytes).unwrap();
        Preview::File(format!("/proc/self/fd/{}", file.as_raw_fd()).into()).decode(true)
    }

    #[test]
    fn local_png_and_jpeg_generate_bounded_raster_previews() {
        let image = Pixbuf::new(Colorspace::Rgb, false, 8, 1280, 640).unwrap();
        image.fill(0x2244aaff);
        for format in ["png", "jpeg"] {
            let bytes = image.save_to_bufferv(format, &[]).unwrap();
            assert_eq!(raster_header(&bytes), Some((format, 1280, 640)));
            let pixels = decode_file(&bytes).unwrap();
            assert_eq!((pixels.width, pixels.height), (624, 312));
            let image = surface(pixels).unwrap();
            assert_eq!((image.width(), image.height()), (624, 312));
        }
    }

    #[test]
    fn malformed_or_excessive_input_is_ignored() {
        assert!(decode_file(b"<svg><image href='https://invalid'/></svg>").is_none());
        assert!(decode_file(&[0xff, 0xd8, 0xff, 0xe0, 0, 0]).is_none());
        assert!(dimensions(4096, 2161, true).is_none());
        assert!(dimensions(8193, 1, false).is_none());
        for invalid in [
            (2, 1, 5, false, 8, 3, vec![0u8; 6]),
            (2, 1, 6, true, 8, 3, vec![0u8; 6]),
            (2, 1, 6, false, 16, 3, vec![0u8; 6]),
            (2, 2, 6, false, 8, 3, vec![0u8; 11]),
            (2, i32::MAX, i32::MAX, false, 8, 3, vec![0u8; 6]),
        ] {
            assert!(Preview::Raw(invalid.to_variant()).decode(false).is_none());
        }
    }

    #[test]
    fn raw_rgb_handles_row_padding_and_rgba_is_premultiplied() {
        let rgb = (1, 2, 4, false, 8, 3, vec![255u8, 0, 0, 0, 0, 255, 0]).to_variant();
        let pixels = Preview::Raw(rgb).decode(false).unwrap();
        assert_eq!(
            pixels.data,
            [0xffff0000u32.to_ne_bytes(), 0xff00ff00u32.to_ne_bytes()].concat()
        );
        let rgba = (1, 1, 4, true, 8, 4, vec![255u8, 0, 0, 128]).to_variant();
        let pixels = Preview::Raw(rgba).decode(false).unwrap();
        assert_eq!(pixels.data, 0x80800000u32.to_ne_bytes());
    }

    #[test]
    fn full_hd_raw_data_is_reduced_before_retention() {
        let raw = Variant::tuple_from_iter([
            1920.to_variant(),
            1080.to_variant(),
            7680.to_variant(),
            true.to_variant(),
            8.to_variant(),
            4.to_variant(),
            Variant::array_from_fixed_array(&vec![255u8; 1920 * 1080 * 4]),
        ]);
        let side = Preview::Raw(raw.clone()).decode(false).unwrap();
        assert_eq!((side.width, side.height), (208, 117));
        assert!(side.data.len() < 100 * 1024);
        let pixels = Preview::Raw(raw).decode(true).unwrap();
        assert_eq!((pixels.width, pixels.height), (555, 312));
        assert!(pixels.data.len() < 1024 * 1024);
    }
}

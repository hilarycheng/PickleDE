//! Decode only supported local image formats. A worker owns every temporary pixel buffer.
use gtk::{
    cairo::{self, ImageSurface, ImageSurfaceDataOwned},
    gdk_pixbuf::{Colorspace, InterpType, Pixbuf, PixbufLoader},
    prelude::*,
};
use image::{ImageFormat, ImageReader, Limits};
use std::{
    cell::Cell,
    fs::{File, Metadata},
    io::{BufReader, Read, Seek},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};

pub type Size = (i32, i32);
const MAX_BYTES: u64 = 64 << 20;
const MAX_SIDE: i32 = 16384;
const TOO_LARGE: &str = "Image exceeds 16,384 pixels per side or 32 megapixels";
const CANCELLED: &str = "Image request cancelled";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    dev: u64,
    ino: u64,
    pub bytes: u64,
    changed: (i64, i64),
}

impl From<Metadata> for Stamp {
    fn from(m: Metadata) -> Self {
        Self {
            dev: m.dev(),
            ino: m.ino(),
            bytes: m.len(),
            changed: (m.ctime(), m.ctime_nsec()),
        }
    }
}

impl Stamp {
    pub fn matches(self, path: &Path) -> bool {
        path.metadata().is_ok_and(|m| Self::from(m) == self)
    }
}

pub struct Frame {
    pub pixels: ImageSurfaceDataOwned,
    pub size: Size,
    pub stamp: Stamp,
    pub format: ImageFormat,
}

/// Compare lowercase filename keys from both the viewer and the file manager.
/// Digit runs need no integer conversion, even for very long camera sequence numbers.
pub fn filename_order(left: &str, right: &str) -> std::cmp::Ordering {
    fn number(bytes: &[u8]) -> (&[u8], &[u8]) {
        bytes.split_at(bytes.iter().take_while(|v| v.is_ascii_digit()).count())
    }
    fn significant(number: &[u8]) -> &[u8] {
        &number[number.iter().take_while(|&&v| v == b'0').count()..]
    }

    let (mut a, mut b) = (left.as_bytes(), right.as_bytes());
    while let (Some(&x), Some(&y)) = (a.first(), b.first()) {
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let (n, rest_a) = number(a);
            let (m, rest_b) = number(b);
            let (u, v) = (significant(n), significant(m));
            let order = u
                .len()
                .cmp(&v.len())
                .then_with(|| u.cmp(v))
                .then(n.len().cmp(&m.len()));
            if !order.is_eq() {
                return order;
            }
            (a, b) = (rest_a, rest_b);
        } else if x == y {
            (a, b) = (&a[1..], &b[1..]);
        } else {
            return x.cmp(&y);
        }
    }
    a.len().cmp(&b.len())
}

pub fn supported(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
            )
        })
}

fn check(size: Size) -> Result<(), String> {
    if (1..=MAX_SIDE).contains(&size.0)
        && (1..=MAX_SIDE).contains(&size.1)
        && size.0 * size.1 <= 32_000_000
    {
        Ok(())
    } else {
        Err(TOO_LARGE.into())
    }
}

fn fit((w, h): Size, limit: Option<Size>) -> Size {
    let Some((mw, mh)) = limit else { return (w, h) };
    let scale = (mw.max(1) as f64 / w as f64)
        .min(mh.max(1) as f64 / h as f64)
        .min(1.0);
    (
        ((w as f64 * scale).round() as i32).max(1),
        ((h as f64 * scale).round() as i32).max(1),
    )
}

fn problem(err: impl std::fmt::Display) -> String {
    err.to_string()
}

fn active(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err(CANCELLED.into())
    } else {
        Ok(())
    }
}

// GdkPixbuf publishes EXIF orientation at area-prepared, after size-prepared.
// Use only the first input block as a sizing hint. The decoder still owns orientation.
fn jpeg_swaps_axes(bytes: &[u8]) -> bool {
    let Some(mut segments) = bytes.strip_prefix(&[0xff, 0xd8]) else {
        return false;
    };
    while let [0xff, marker, hi, lo, body @ ..] = segments {
        if matches!(*marker, 0xda | 0xd9) {
            break;
        }
        let Some(length) = u16::from_be_bytes([*hi, *lo]).checked_sub(2) else {
            break;
        };
        let n = usize::from(length);
        if *marker == 0xe1
            && let Some(exif) = body[..n.min(body.len())].strip_prefix(b"Exif\0\0")
        {
            return image::metadata::Orientation::from_exif_chunk(exif)
                .is_some_and(|orientation| orientation.to_exif() >= 5);
        }
        let Some(next) = body.get(n..) else { break };
        segments = next;
    }
    false
}

fn scaled(
    mut file: File,
    kind: &str,
    limit: Option<Size>,
    cancel: &AtomicBool,
) -> Result<(Pixbuf, Size), String> {
    // Request display resolution from the JPEG / PNG loader before the pixel allocation.
    let loader = PixbufLoader::with_type(kind).map_err(problem)?;
    let dimensions = Rc::new(Cell::new((0, 0)));
    let output = dimensions.clone();
    let requested = Rc::new(Cell::new(limit));
    let bounds = requested.clone();
    loader.connect_size_prepared(move |loader, w, h| {
        output.set((w, h));
        let (dw, dh) = if check((w, h)).is_ok() {
            fit((w, h), bounds.get())
        } else {
            (1, 1)
        };
        loader.set_size(dw, dh);
    });
    let result = (|| {
        let mut remaining = MAX_BYTES;
        let mut bytes = [0; 32 * 1024];
        loop {
            active(cancel)?;
            let n = file.read(&mut bytes).map_err(problem)?;
            if n == 0 {
                break;
            }
            if remaining == MAX_BYTES
                && kind == "jpeg"
                && limit.is_some()
                && jpeg_swaps_axes(&bytes[..n])
            {
                requested.set(limit.map(|(w, h)| (h, w)));
            }
            remaining = remaining
                .checked_sub(n as u64)
                .ok_or("Image exceeds 64 MiB")?;
            loader.write(&bytes[..n]).map_err(problem)?;
            if dimensions.get() != (0, 0) {
                check(dimensions.get())?
            }
        }
        Ok::<_, String>(())
    })();
    let done = loader.close();
    result?;
    done.map_err(problem)?;
    let mut size = dimensions.get();
    check(size)?;
    let pixbuf = loader.pixbuf().ok_or("No image data")?;
    if matches!(
        pixbuf.option("orientation").as_deref(),
        Some("5" | "6" | "7" | "8")
    ) {
        size = (size.1, size.0);
    }
    Ok((
        pixbuf
            .apply_embedded_orientation()
            .ok_or("Invalid orientation")?,
        size,
    ))
}

fn raster(file: File, kind: ImageFormat, cancel: &AtomicBool) -> Result<(Pixbuf, Size), String> {
    // Only the first frame is needed. Do not accumulate every GIF or WebP frame.
    let mut reader = ImageReader::with_format(BufReader::new(file), kind);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE as u32);
    limits.max_image_height = Some(MAX_SIDE as u32);
    limits.max_alloc = Some(160 << 20);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(problem)?;
    let (w, h) = image::ImageDecoder::dimensions(&decoder);
    let size = (w as i32, h as i32);
    check(size)?;
    active(cancel)?;
    let pixels = image::DynamicImage::from_decoder(decoder)
        .map_err(problem)?
        .into_rgba8();
    let buf = Pixbuf::from_mut_slice(
        pixels.into_raw(),
        Colorspace::Rgb,
        true,
        8,
        size.0,
        size.1,
        size.0 * 4,
    );
    Ok((buf, size))
}

fn surface(buf: &Pixbuf) -> Result<ImageSurfaceDataOwned, String> {
    // GDK converts the pixbuf to a premultiplied Cairo source. Keep that one surface.
    let source = {
        let scratch = ImageSurface::create(cairo::Format::ARgb32, 1, 1).map_err(problem)?;
        let cr = cairo::Context::new(scratch).map_err(problem)?;
        cr.set_source_pixbuf(buf, 0., 0.);
        let pattern =
            cairo::SurfacePattern::try_from(cr.source()).map_err(|_| "Invalid pixel source")?;
        pattern.surface().map_err(problem)?
    };
    ImageSurface::try_from(source)
        .map_err(|_| "Invalid image surface")?
        .take_data()
        .map_err(problem)
}

pub fn decode(path: &Path, limit: Option<Size>, cancel: &AtomicBool) -> Result<Frame, String> {
    active(cancel)?;
    let mut file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(problem)?;
    let meta = file.metadata().map_err(problem)?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err("Choose a regular image file up to 64 MiB".into());
    }
    let stamp = Stamp::from(meta);
    let mut magic = [0u8; 16];
    file.read_exact(&mut magic).map_err(|e| match e.kind() {
        std::io::ErrorKind::UnexpectedEof => "This file is empty or incomplete.".to_owned(),
        _ => problem(e),
    })?;
    file.rewind().map_err(problem)?;
    let format = image::guess_format(&magic).map_err(problem)?;
    let (mut buf, size) = match format {
        ImageFormat::Jpeg => scaled(file, "jpeg", limit, cancel)?,
        ImageFormat::Png => scaled(file, "png", limit, cancel)?,
        ImageFormat::Gif | ImageFormat::WebP | ImageFormat::Bmp => raster(file, format, cancel)?,
        _ => return Err("Choose a PNG, JPEG, WebP, BMP or GIF image".into()),
    };
    active(cancel)?;
    if !stamp.matches(path) {
        return Err("Image changed while opening. Reload it first.".into());
    }
    let (width, height) = fit(size, limit);
    if (width, height) != (buf.width(), buf.height()) {
        buf = buf
            .scale_simple(width, height, InterpType::Bilinear)
            .ok_or("Unable to scale image")?;
    }
    Ok(Frame {
        pixels: surface(&buf)?,
        stamp,
        size,
        format,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn file(path: &Path, format: ImageFormat) {
        if matches!(format, ImageFormat::Png | ImageFormat::Jpeg) {
            let image = Pixbuf::new(Colorspace::Rgb, false, 8, 96, 64).unwrap();
            image.fill(0x135987ff);
            let kind = if format == ImageFormat::Png {
                "png"
            } else {
                "jpeg"
            };
            image.savev(path, kind, &[]).unwrap();
        } else {
            let image = image::RgbaImage::from_pixel(96, 64, image::Rgba([19, 89, 135, 255]));
            image.save_with_format(path, format).unwrap();
        }
    }

    #[test]
    fn numbered_names_compare_by_value_without_overflow() {
        let sorted = [
            "0", "00", "1", "02", "9", "10", "圖1-2", "圖1-10", "圖2", "圖02", "圖10",
        ];
        for (i, a) in sorted.iter().enumerate() {
            for (j, b) in sorted.iter().enumerate() {
                assert_eq!(filename_order(a, b), i.cmp(&j), "{a} vs {b}");
            }
        }
        assert!(filename_order(&"9".repeat(128), &"1".repeat(129)).is_lt());
    }

    #[test]
    fn jpeg_orientation_hint_uses_only_the_exif_directory() {
        let mut jpeg = b"\xff\xd8\xff\xe0\x00\x04ab\xff\xe1\x00\x22Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec();
        for orientation in 1..=8 {
            jpeg[36] = orientation;
            assert_eq!(jpeg_swaps_axes(&jpeg), orientation >= 5);
        }
        for end in 0..36 {
            assert!(!jpeg_swaps_axes(&jpeg[..end]));
        }
        jpeg[9] = 0xda; // Start of scan. Never search the compressed data.
        assert!(!jpeg_swaps_axes(&jpeg));
        assert!(!jpeg_swaps_axes(b"\xff\xd8\xff\xe1\x00\x01"));
    }

    #[test]
    fn all_formats_use_signature_and_keep_original_size() {
        let temp = tempdir().unwrap();
        let path = temp.path().join("unlabelled");
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Gif,
            ImageFormat::WebP,
            ImageFormat::Bmp,
        ] {
            file(&path, format);
            for limit in [None, Some((40, 20))] {
                let frame = decode(&path, limit, &AtomicBool::new(false)).unwrap();
                assert_eq!(frame.format, format);
                assert_eq!(frame.size, (96, 64));
                let surface = frame.pixels.into_inner();
                assert_eq!(
                    (surface.width(), surface.height()),
                    limit.map_or((96, 64), |_| (30, 20))
                );
                assert!(frame.stamp.matches(&path));
                assert!(frame.stamp.bytes > 0);
            }
        }
    }

    #[test]
    fn stale_corrupt_large_and_cancelled_inputs_never_replace_a_frame() {
        let temp = tempdir().unwrap();
        let path = temp.path().join("A picture.PNG");
        file(&path, ImageFormat::Png);
        assert!(supported(&path));
        assert!(!supported(&temp.path().join("picture.svg")));
        let cancel = AtomicBool::new(false);
        let frame = decode(&path, None, &cancel).unwrap();
        fs::write(&path, b"\x89PNG\r\n\x1a\ntruncated data").unwrap();
        assert!(!frame.stamp.matches(&path));
        assert!(decode(&path, None, &cancel).is_err());
        File::create(&path).unwrap().set_len(MAX_BYTES + 1).unwrap();
        assert!(decode(&path, None, &cancel).is_err());
        assert!(decode(temp.path(), None, &cancel).is_err());
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            decode(&path, None, &cancel).err().as_deref(),
            Some(CANCELLED)
        );
        assert!(check((16384, 20)).is_ok());
        assert!(check((4096, 8192)).is_err());
        assert!(check((i32::MAX, i32::MAX)).is_err());
        assert_eq!(fit((4, 9), Some((20, 21))), (4, 9));
        assert_eq!(fit((1, 9000), Some((100, 100))), (1, 100));
    }
}

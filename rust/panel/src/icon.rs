//! Bounded ARGB icon decoding shared by tray entries and notifications.
use cairo::{Format, ImageSurface};
use gdk_pixbuf::Pixbuf;
use glib::Variant;
use std::path::{Path, PathBuf};

pub struct Pixels {
    pub width: i32,
    pub height: i32,
    pub data: Vec<u8>,
}

fn pixel(r: u8, g: u8, b: u8, a: u8) -> [u8; 4] {
    let alpha = |v: u8| (u32::from(a) * u32::from(v) + 127) / 255;
    (u32::from(a) << 24 | alpha(r) << 16 | alpha(g) << 8 | alpha(b)).to_ne_bytes()
}

impl Pixels {
    pub fn surface(self) -> Option<ImageSurface> {
        let original = ImageSurface::create_for_data(
            self.data,
            Format::ARgb32,
            self.width,
            self.height,
            self.width * 4,
        )
        .ok()?;
        // Keep at most a 2× copy of the largest supported icon. Some clients
        // advertise a single 512 px application icon for a 16 px tray slot.
        let extent = self.width.max(self.height);
        if extent <= 96 {
            return Some(original);
        }
        let scale = 96. / f64::from(extent);
        let pixels = |n: i32| (f64::from(n) * scale).round().max(1.) as i32;
        let small =
            ImageSurface::create(Format::ARgb32, pixels(self.width), pixels(self.height)).ok()?;
        let c = cairo::Context::new(&small).ok()?;
        c.scale(scale, scale);
        c.set_source_surface(&original, 0., 0.).ok()?;
        c.source().set_filter(cairo::Filter::Good);
        c.paint().ok()?;
        Some(small)
    }

    pub fn rgba(width: i32, height: i32, pitch: i32, channels: i32, data: &[u8]) -> Option<Self> {
        if !(1..=1024).contains(&width)
            || !(1..=1024).contains(&height)
            || !matches!(channels, 3 | 4)
            || pitch < width * channels
            || pitch > 16384
            || data.len() < ((height - 1) * pitch + width * channels) as usize
        {
            return None;
        }
        let mut bytes = Vec::with_capacity((width * height * 4) as usize);
        for row in data.chunks(pitch as usize).take(height as usize) {
            for p in row.chunks_exact(channels as usize).take(width as usize) {
                bytes.extend_from_slice(&pixel(p[0], p[1], p[2], p.get(3).copied().unwrap_or(255)));
            }
        }
        Some(Self {
            width,
            height,
            data: bytes,
        })
    }

    pub fn pixmap(value: &Variant, size: i32) -> Option<Self> {
        if value.type_().as_str() != "a(iiay)" {
            return None;
        }
        let mut best = None;
        for item in value.iter().take(32) {
            let w = item.child_value(0).get::<i32>()?;
            let h = item.child_value(1).get::<i32>()?;
            if !(1..=512).contains(&w) || !(1..=512).contains(&h) {
                continue;
            }
            let data = item.child_value(2);
            if data.size() != (w * h * 4) as usize {
                continue;
            }
            let diff = (w.max(h) - size).abs();
            if best.as_ref().is_none_or(|&(d, _, _, _)| diff < d) {
                best = Some((diff, w, h, data));
            }
        }
        let (_, width, height, data) = best?;
        let raw = data.fixed_array::<u8>().ok()?;
        let mut bytes = Vec::with_capacity(raw.len());
        for value in raw.chunks_exact(4) {
            bytes.extend_from_slice(&pixel(value[1], value[2], value[3], value[0]));
        }
        Some(Self {
            width,
            height,
            data: bytes,
        })
    }

    fn decode(path: &Path, size: i32) -> Option<Self> {
        if !path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() < 4 * 1024 * 1024)
        {
            return None;
        }
        let image = Pixbuf::from_file_at_scale(path, size, size, true).ok()?;
        if image.bits_per_sample() != 8 {
            return None;
        }
        Self::rgba(
            image.width(),
            image.height(),
            image.rowstride(),
            image.n_channels(),
            &image.read_pixel_bytes(),
        )
    }

    pub fn named(name: &str, dir: &str, size: i32) -> Option<Self> {
        if name.is_empty() || name.len() > 4096 || name.contains('\0') {
            return None;
        }
        let path = Path::new(name);
        if path.is_absolute() {
            if !matches!(
                path.extension()?.to_str()?,
                "png" | "svg" | "xpm" | "jpg" | "jpeg"
            ) {
                return None;
            }
            return Self::decode(path, size);
        }
        if name.contains('/') || name.len() > 180 {
            return None;
        }
        let load = |path: PathBuf| {
            ["png", "svg", "xpm"]
                .into_iter()
                .find_map(|ext| Self::decode(&path.join(format!("{name}.{ext}")), size))
        };
        if Path::new(dir).is_absolute()
            && let Some(icon) = load(PathBuf::from(dir))
        {
            return Some(icon);
        }
        let user = glib::user_data_dir();
        let mut dirs = glib::system_data_dirs();
        dirs.insert(0, user);
        for directory in &dirs {
            for theme in ["hicolor", "Adwaita", "Yaru"] {
                let root = directory.join("icons").join(theme);
                if !root.is_dir() {
                    continue;
                }
                for resolution in [
                    "32x32", "24x24", "22x22", "16x16", "scalable", "48x48", "64x64", "128x128",
                ] {
                    for key in ["status", "apps", "panel", "devices", "actions"] {
                        if let Some(icon) = load(root.join(resolution).join(key)) {
                            return Some(icon);
                        }
                    }
                }
            }
            if let Some(icon) = load(directory.join("pixmaps")) {
                return Some(icon);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glib::variant::ToVariant;
    #[test]
    fn row_padding_and_premultiplication() {
        let rgba = Pixels::rgba(1, 2, 6, 4, &[255, 0, 0, 128, 55, 77, 1, 2, 3, 255]).unwrap();
        assert_eq!(
            rgba.data,
            [0x80800000u32.to_ne_bytes(), 0xff010203u32.to_ne_bytes()].concat()
        );
        assert!(Pixels::rgba(1, 2, 6, 4, &[1; 9]).is_none());
        assert!(Pixels::rgba(1, 2, 3, 4, &[1; 9]).is_none());
    }

    #[test]
    fn validate_pixmap_lengths_and_byte_order() {
        let variants = vec![(32, 32, vec![0u8]), (1, 1, vec![128u8, 0, 255, 0])].to_variant();
        let icon = Pixels::pixmap(&variants, 32).unwrap();
        assert_eq!(icon.width, 1);
        assert_eq!(icon.data, 0x80008000u32.to_ne_bytes());
    }
    #[test]
    fn oversized_icons_keep_only_a_thumbnail() {
        let source = Pixels::rgba(512, 256, 2048, 4, &vec![255; 512 * 256 * 4]).unwrap();
        let image = source.surface().unwrap();
        assert_eq!((image.width(), image.height()), (96, 48));
    }
}

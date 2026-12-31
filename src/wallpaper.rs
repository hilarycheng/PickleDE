//! Share one immutable wallpaper texture across outputs. A worker decodes one request at a time.
use crate::ServerState;
use calloop::{LoopHandle, channel};
use memmap2::MmapMut;
use smithay::{
    backend::renderer::{
        Bind, Frame, Renderer, Texture,
        pixman::{PixmanFrame, PixmanRenderer, PixmanTexture},
    },
    reexports::{
        pixman::{FormatCode, Image, ffi},
        wayland_server::Display,
    },
    utils::{Buffer, Physical, Rectangle, Size, Transform},
};
use std::{ffi::c_void, io::Cursor};

const SIZE: (i32, i32) = (1920, 1080);
const STRIDE: usize = SIZE.0 as usize * 3;
const LENGTH: usize = STRIDE * SIZE.1 as usize;
type Loaded = (Revision, Result<PixmanTexture, String>);
type Area = Rectangle<i32, Physical>;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Placement {
    #[default]
    Fill,
    #[cfg(feature = "standalone")]
    Fit,
    #[cfg(feature = "standalone")]
    Center,
    #[cfg(feature = "standalone")]
    Stretch,
    #[cfg(feature = "standalone")]
    Span,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Revision(u64, Placement);

impl Revision {
    pub(super) fn placement(
        self,
        image: Size<i32, Buffer>,
        dst: Area,
        _screen: (i32, i32),
    ) -> (Rectangle<f64, Buffer>, Area) {
        let full = Rectangle::from_size(image.to_f64());
        match self.1 {
            Placement::Fill if image.w == dst.size.w && image.h == dst.size.h => (full, dst),
            Placement::Fill => (crop_image(image, dst.size.w, dst.size.h), dst),
            #[cfg(feature = "standalone")]
            Placement::Stretch => (full, dst),
            #[cfg(feature = "standalone")]
            Placement::Center | Placement::Fit => {
                let (src, w, h) = if self.1 == Placement::Center {
                    let w = dst.size.w.min(image.w);
                    let h = dst.size.h.min(image.h);
                    let src = Rectangle::new(
                        ((image.w - w) / 2, (image.h - h) / 2).into(),
                        (w, h).into(),
                    );
                    (src.to_f64(), w, h)
                } else {
                    let scale = (dst.size.w as f64 / image.w as f64)
                        .min(dst.size.h as f64 / image.h as f64);
                    let w = ((image.w as f64 * scale).round() as i32).max(1);
                    let h = ((image.h as f64 * scale).round() as i32).max(1);
                    (full, w, h)
                };
                let x = dst.loc.x + (dst.size.w - w) / 2;
                let y = dst.loc.y + (dst.size.h - h) / 2;
                (src, Rectangle::new((x, y).into(), (w, h).into()))
            }
            #[cfg(feature = "standalone")]
            Placement::Span => {
                let whole = crop_image(image, _screen.0, _screen.1);
                let dx = whole.size.w / _screen.0 as f64;
                let dy = whole.size.h / _screen.1 as f64;
                let left = whole.loc.x + dst.loc.x as f64 * dx;
                let top = whole.loc.y + dst.loc.y as f64 * dy;
                let size = (dst.size.w as f64 * dx, dst.size.h as f64 * dy);
                (Rectangle::new((left, top).into(), size.into()), dst)
            }
        }
    }
}

#[derive(Default)]
pub struct Background {
    placement: Placement,
    tx: Option<channel::SyncSender<Loaded>>,
    decoding: bool,
    builtin: Option<&'static str>,
    #[cfg(feature = "standalone")]
    local: Option<crate::settings::Background>,
    generation: u64,
    pub(super) current: Option<(Revision, PixmanTexture)>,
    uploaded: Option<(Revision, &'static str)>,
}

fn decode(name: &str) -> Result<MmapMut, String> {
    let png: &[u8] = match name {
        "nightfall" => include_bytes!(concat!(env!("OUT_DIR"), "/nightfall.png")),
        "daybreak" => include_bytes!(concat!(env!("OUT_DIR"), "/daybreak.png")),
        "starlight" => include_bytes!(concat!(env!("OUT_DIR"), "/starlight.png")),
        "milkyway" => include_bytes!(concat!(env!("OUT_DIR"), "/milkyway.png")),
        "aurora" => include_bytes!(concat!(env!("OUT_DIR"), "/aurora.png")),
        "moonlight" => include_bytes!(concat!(env!("OUT_DIR"), "/moonlight.png")),
        "chillhills" => include_bytes!(concat!(env!("OUT_DIR"), "/chillhills.png")),
        "oceanbreeze" => include_bytes!(concat!(env!("OUT_DIR"), "/oceanbreeze.png")),
        _ => return Err("unknown wallpaper".into()),
    };
    let mut reader = png::Decoder::new(Cursor::new(png))
        .read_info()
        .map_err(|e| e.to_string())?;
    // Release the entire image to the OS on replacement, even after many switches.
    let mut pixels = MmapMut::map_anon(LENGTH).map_err(|e| e.to_string())?;
    let frame = reader.next_frame(&mut pixels).map_err(|e| e.to_string())?;
    if (frame.width as i32, frame.height as i32) != SIZE
        || frame.color_type != png::ColorType::Rgb
        || frame.bit_depth != png::BitDepth::Eight
    {
        return Err("wrong wallpaper format".into());
    }
    Ok(pixels)
}

fn mapped_image(
    mut pixels: MmapMut,
    size: (i32, i32),
    format: FormatCode,
) -> Result<Image<'static, 'static>, String> {
    unsafe extern "C" fn release(_: *mut ffi::pixman_image_t, data: *mut c_void) {
        // SAFETY: Pixman calls this once, after the last reference to the image is dropped.
        unsafe { drop(Box::from_raw(data.cast::<MmapMut>())) }
    }
    if !(1..=8192).contains(&size.0)
        || !(1..=8192).contains(&size.1)
        || size.0 * size.1 > 3840 * 2160
    {
        return Err("wrong wallpaper dimensions".into());
    }
    let stride = match format {
        FormatCode::B8G8R8 | FormatCode::R8G8B8 => size.0 as usize * 3,
        FormatCode::X8R8G8B8 => size.0 as usize * 4,
        _ => return Err("wrong wallpaper format".into()),
    };
    if !stride.is_multiple_of(4) || pixels.len() != stride * size.1 as usize {
        return Err("wrong wallpaper length".into());
    }
    // SAFETY: The anonymous map is page-aligned and holds exactly height * stride bytes.
    // Transfer its ownership to the image before exposing the texture. No Rust aliases remain.
    unsafe {
        let image = Image::from_raw_mut(
            format,
            size.0 as usize,
            size.1 as usize,
            pixels.as_mut_ptr().cast(),
            stride,
            false,
        )
        .map_err(|e| e.to_string())?;
        ffi::pixman_image_set_destroy_function(
            image.as_ptr(),
            Some(release),
            Box::into_raw(Box::new(pixels)).cast(),
        );
        Ok(image)
    }
}

fn texture(pixels: MmapMut) -> Result<PixmanTexture, String> {
    let format = if cfg!(target_endian = "little") {
        FormatCode::B8G8R8
    } else {
        FormatCode::R8G8B8
    };
    Ok(mapped_image(pixels, SIZE, format)?.into())
}

// All outputs use the same immutable mode. Resize once on the worker only when the
// native-format result is smaller than the packed source. Drop the source before delivery.
fn prepare(name: &str, size: (i32, i32)) -> Result<PixmanTexture, String> {
    let source = texture(decode(name)?)?;
    if !(1..=SIZE.0).contains(&size.0) || !(1..=SIZE.1).contains(&size.1) {
        return Ok(source);
    }
    let bytes = size.0 as usize * size.1 as usize * 4;
    if bytes >= LENGTH {
        return Ok(source);
    }
    Ok(resize(&source, size, bytes).unwrap_or_else(|error| {
        eprintln!("wallpaper resize: {error}, using original texture");
        source
    }))
}

fn resize(source: &PixmanTexture, size: (i32, i32), bytes: usize) -> Result<PixmanTexture, String> {
    let pixels = MmapMut::map_anon(bytes).map_err(|e| e.to_string())?;
    let mut resized = mapped_image(pixels, size, FormatCode::X8R8G8B8)?;
    let mut renderer = PixmanRenderer::new().map_err(|e| e.to_string())?;
    let area = Rectangle::from_size(size.into());
    {
        let mut target = renderer.bind(&mut resized).map_err(|e| e.to_string())?;
        let mut frame = renderer
            .render(&mut target, size.into(), Transform::Normal)
            .map_err(|e| e.to_string())?;
        frame
            .render_texture_from_to(
                source,
                crop(size.0, size.1),
                area,
                &[area],
                &[],
                Transform::Normal,
                1.,
            )
            .map_err(|e| e.to_string())?;
        let sync = frame.finish().map_err(|e| e.to_string())?;
        renderer.wait(&sync).map_err(|e| e.to_string())?;
    }
    Ok(resized.into())
}

#[cfg(feature = "standalone")]
impl Placement {
    fn from_mode(mode: &str) -> Self {
        match mode {
            "fit" => Self::Fit,
            "center" => Self::Center,
            "stretch" | "tile" => Self::Stretch,
            "span" => Self::Span,
            _ => Self::Fill,
        }
    }
}

// Only decode static local raster images. Bound both the input and the decoded
// dimensions, even when the path changes between the settings check and open.
#[cfg(feature = "standalone")]
fn load_file(
    local: &crate::settings::Background,
    output: (i32, i32),
) -> Result<gdk_pixbuf::Pixbuf, Box<dyn std::error::Error>> {
    use gdk_pixbuf::{PixbufLoader, prelude::*};
    use smithay::reexports::rustix::fs::{Mode, OFlags, open};
    use std::{cell::Cell, fs::File, io::Read, rc::Rc};

    const MAX_FILE: u64 = 32 << 20;
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY;
    let mut file = File::from(open(local.path.as_str(), flags, Mode::empty())?);
    let metadata = file.metadata()?;
    if !metadata.is_file() || !(12..=MAX_FILE).contains(&metadata.len()) {
        return Err("wallpaper must be a local image of at most 32 MiB".into());
    }
    let mut header = [0; 12];
    file.read_exact(&mut header)?;
    let kind = if header.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if header.starts_with(&[0xff, 0xd8, 0xff]) {
        "jpeg"
    } else if header.starts_with(b"RIFF") && &header[8..] == b"WEBP" {
        "webp"
    } else {
        return Err("unsupported wallpaper format".into());
    };
    let loader = PixbufLoader::with_type(kind)?;
    let rejected = Rc::new(Cell::new(false));
    let invalid = rejected.clone();
    let mode = local.mode.clone();
    loader.connect_size_prepared(move |loader, w, h| {
        if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) || w * h > 16_777_216 {
            invalid.set(true);
            loader.set_size(1, 1);
            return;
        }
        let (sx, sy) = (output.0 as f64 / w as f64, output.1 as f64 / h as f64);
        let scale = match mode.as_str() {
            "fit" => sx.min(sy),
            "center" | "tile" => return,
            "span" => 1.,
            _ => sx.max(sy),
        };
        // One texture, capped at 4K worth of pixels, even when spanning four outputs.
        let scale = scale
            .min(1.)
            .min(4096. / w.max(h) as f64)
            .min((3840. * 2160. / (w * h) as f64).sqrt());
        if scale < 1. {
            let dim = |n| ((n as f64 * scale).floor() as i32).max(1);
            loader.set_size(dim(w), dim(h));
        }
    });
    let decode = || -> Result<(), Box<dyn std::error::Error>> {
        loader.write(&header)?;
        let mut remaining = file.take(metadata.len() - header.len() as u64);
        let mut buf = [0; 32768];
        while !rejected.get() {
            let n = remaining.read(&mut buf)?;
            if n == 0 {
                break;
            }
            loader.write(&buf[..n])?;
        }
        Ok(())
    };
    let result = decode();
    let closed = loader.close();
    result?;
    closed?;
    if rejected.get() {
        return Err("wallpaper dimensions exceed the limit".into());
    }
    let image = loader.pixbuf().ok_or("missing wallpaper pixels")?;
    if !(1..=8192).contains(&image.width())
        || !(1..=8192).contains(&image.height())
        || image.width() * image.height() > 16_777_216
        || !matches!(image.n_channels(), 3 | 4)
        || image.bits_per_sample() != 8
    {
        return Err("invalid wallpaper pixels".into());
    }
    Ok(image.apply_embedded_orientation().unwrap_or(image))
}

#[cfg(feature = "standalone")]
fn local_image(
    local: &crate::settings::Background,
    output: (i32, i32),
) -> Result<PixmanTexture, String> {
    let image = load_file(local, output).map_err(|e| e.to_string())?;
    let source = (image.width(), image.height());
    let (width, height) = match local.mode.as_str() {
        "tile" => output,
        "center" => (source.0.min(output.0), source.1.min(output.1)),
        _ => source,
    };
    if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) || width * height > 3840 * 2160
    {
        return Err("invalid wallpaper texture size".into());
    }
    let (x, y) = if local.mode == "center" {
        ((source.0 - width) / 2, (source.1 - height) / 2)
    } else {
        (0, 0)
    };
    let stride = width as usize * 4;
    let mut pixels = MmapMut::map_anon(stride * height as usize).map_err(|e| e.to_string())?;
    let data = image.read_pixel_bytes();
    let channels = image.n_channels() as usize;
    let count = source.0.min(width) as usize;
    for row in 0..source.1.min(height) as usize {
        let offset = (y as usize + row) * image.rowstride() as usize + x as usize * channels;
        let input = &data[offset..offset + count * channels];
        let line = &mut pixels[row * stride..(row + 1) * stride];
        for (dst, src) in line.chunks_exact_mut(4).zip(input.chunks_exact(channels)) {
            let alpha = src.get(3).copied().unwrap_or(255) as u16;
            let channel = |i: usize| ((src[i] as u16 * alpha + 127) / 255) as u8;
            let argb = u32::from_be_bytes([255, channel(0), channel(1), channel(2)]);
            dst.copy_from_slice(&argb.to_ne_bytes());
        }
        // Materialize a tile once, never issue a draw call per repeated pixel.
        repeat(line, count * 4);
    }
    repeat(&mut pixels, source.1.min(height) as usize * stride);
    Ok(mapped_image(pixels, (width, height), FormatCode::X8R8G8B8)?.into())
}

#[cfg(feature = "standalone")]
fn repeat(data: &mut [u8], mut filled: usize) {
    while filled < data.len() {
        let n = filled.min(data.len() - filled);
        data.copy_within(..n, filled);
        filled += n;
    }
}

impl Background {
    #[cfg(feature = "standalone")]
    pub fn set_placement(&mut self, mode: &str) {
        self.placement = Placement::from_mode(mode);
    }
    pub fn request(&mut self, desired: Option<&'static str>) {
        if self.builtin == desired && desired.is_some() && self.ready() {
            return;
        }
        self.builtin = desired;
        self.generation = self.generation.wrapping_add(1);
        self.schedule();
    }

    #[cfg(feature = "standalone")]
    pub fn set_local(&mut self, local: Option<&crate::settings::Background>) {
        if self.local.as_ref() == local {
            return;
        }
        self.local = local.cloned();
        if self.builtin.is_none() {
            self.generation = self.generation.wrapping_add(1);
            self.schedule();
        }
    }

    fn schedule(&mut self) {
        #[cfg(feature = "standalone")]
        let local = self.local.clone().filter(|_| self.builtin.is_none());
        #[cfg(feature = "standalone")]
        let has_local = local.is_some();
        #[cfg(not(feature = "standalone"))]
        let has_local = false;
        let builtin = self.builtin.filter(|name| *name != "solid");
        if builtin.is_none() && !has_local {
            self.current = None;
            self.uploaded = None;
            return;
        }
        if self.decoding {
            return;
        }
        let Some(tx) = self.tx.clone() else { return };
        let generation = self.generation;
        let placement = self.placement;
        match std::thread::Builder::new()
            .name("wallpaper".into())
            .spawn(move || {
                let size = crate::output_size();
                #[cfg(feature = "standalone")]
                if let Some(local) = local {
                    let revision = Revision(generation, Placement::from_mode(&local.mode));
                    let _ = tx.send((revision, local_image(&local, size)));
                    return;
                }
                if let Some(name) = builtin {
                    let pixels = if placement == Placement::Fill {
                        prepare(name, size)
                    } else {
                        decode(name).and_then(texture)
                    };
                    let _ = tx.send((Revision(generation, placement), pixels));
                }
            }) {
            Ok(_) => self.decoding = true,
            Err(e) => eprintln!("wallpaper worker: {e}"),
        }
    }

    pub fn ready(&self) -> bool {
        self.current.is_some() || self.uploaded.is_some()
    }

    // Only embedded images can be reconstructed exactly if KMS falls back to Pixman.
    pub(super) fn uploaded(&mut self) {
        if let Some((revision, _)) = &self.current
            && revision.0 == self.generation
            && let Some(
                name @ ("daybreak" | "nightfall" | "starlight" | "milkyway" | "aurora"
                | "moonlight" | "chillhills" | "oceanbreeze"),
            ) = self.builtin
        {
            self.uploaded = Some((*revision, name));
            self.current = None;
        }
    }

    #[cfg(any(feature = "standalone", test))]
    pub(super) fn restore_cpu(&mut self) {
        if let Some((revision, name)) = self.uploaded.take() {
            let pixels = if revision.1 == Placement::Fill {
                prepare(name, crate::output_size())
            } else {
                decode(name).and_then(texture)
            };
            match pixels {
                Ok(texture) => self.current = Some((revision, texture)),
                Err(error) => eprintln!("wallpaper recovery: {error}"),
            }
        }
    }

    pub fn draw(
        &self,
        frame: &mut PixmanFrame<'_, '_>,
        dst: Rectangle<i32, Physical>,
        damage: Rectangle<i32, Physical>,
        covered: &[Rectangle<i32, Physical>],
        screen: (i32, i32),
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let Some((revision, texture)) = &self.current else {
            return Ok(());
        };
        let (source, dst) = revision.placement(texture.size(), dst, screen);
        let Some(damaged) = dst.intersection(damage) else {
            return Ok(());
        };
        let mut visible = damaged.subtract_rects(covered.iter().copied());
        if visible.is_empty() {
            return Ok(());
        }
        for region in &mut visible {
            region.loc -= dst.loc;
        }
        frame.render_texture_from_to(texture, source, dst, &visible, &[], Transform::Normal, 1.)?;
        Ok(())
    }
}

pub(super) fn crop(width: i32, height: i32) -> Rectangle<f64, Buffer> {
    crop_image(SIZE.into(), width, height)
}

fn crop_image(image: Size<i32, Buffer>, width: i32, height: i32) -> Rectangle<f64, Buffer> {
    let scale = (image.w as f64 / width as f64).min(image.h as f64 / height as f64);
    let w = width as f64 * scale;
    let h = height as f64 * scale;
    Rectangle::new(
        (((image.w as f64 - w) / 2.), ((image.h as f64 - h) / 2.)).into(),
        (w, h).into(),
    )
}

pub fn attach(
    handle: &LoopHandle<'static, (Display<ServerState>, ServerState)>,
    state: &mut ServerState,
) -> Result<(), Box<dyn std::error::Error>> {
    let (tx, rx) = channel::sync_channel::<Loaded>(1);
    state.background.tx = Some(tx);
    handle.insert_source(rx, |event, _, (display, state)| {
        let channel::Event::Msg((revision, result)) = event else {
            return;
        };
        state.background.decoding = false;
        if state.background.generation != revision.0 {
            // Intermediate requests coalesce while the previous image finishes.
            state.background.schedule();
            return;
        }
        match result {
            Ok(image) => {
                state.background.uploaded = None;
                state.background.current = Some((revision, image));
                state.frame_damage = None;
                state.repaint = true;
                if let Err(error) = state.render_if_needed() {
                    eprintln!("wallpaper repaint: {error}");
                }
                let _ = display.flush_clients();
            }
            Err(error) => eprintln!("wallpaper: {error}"),
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_wallpaper_survives_gpu_release_and_software_recovery() {
        let revision = Revision::default();
        let mut bg = Background {
            builtin: Some("daybreak"),
            current: Some((revision, prepare("daybreak", crate::output_size()).unwrap())),
            ..Default::default()
        };
        bg.uploaded();
        assert!(bg.ready() && bg.current.is_none());
        bg.request(Some("daybreak"));
        assert_eq!(bg.generation, 0);
        // A new request may still be decoding when graphics recovery starts.
        bg.request(Some("nightfall"));
        bg.restore_cpu();
        assert!(bg.current.as_ref().is_some_and(|(r, _)| *r == revision));
        bg.uploaded();
        assert!(bg.current.is_some());
        bg.builtin = None;
        bg.generation = 0;
        bg.uploaded();
        assert!(bg.current.is_some());
        bg.builtin = Some("daybreak");
        bg.uploaded();
        bg.request(Some("solid"));
        bg.restore_cpu();
        assert!(!bg.ready());
    }

    #[cfg(feature = "standalone")]
    #[test]
    fn custom_placement_is_shared_between_gpu_and_cpu() {
        let area = Area::new((800, 0).into(), (800, 600).into());
        let place = |mode, size| Revision(1, mode).placement(size, area, (1600, 600));
        let image = (400, 100).into();
        let (crop, target) = place(Placement::Fit, image);
        assert_eq!(crop, Rectangle::from_size(image.to_f64()));
        assert_eq!(target, Area::new((800, 200).into(), (800, 200).into()));
        let (_, target) = place(Placement::Center, image);
        assert_eq!(target, Area::new((1000, 250).into(), (400, 100).into()));
        let (crop, target) = place(Placement::Center, (1000, 800).into());
        assert_eq!(target, area);
        assert_eq!(crop.loc, (100., 100.).into());
        let (crop, target) = place(Placement::Stretch, image);
        assert_eq!(crop, Rectangle::from_size(image.to_f64()));
        assert_eq!(target, area);
        let (crop, target) = place(Placement::Span, (1600, 600).into());
        assert_eq!(crop.loc, (800., 0.).into());
        assert_eq!(crop.size, (800., 600.).into());
        assert_eq!(target, area);
        let (crop, _) = place(Placement::Fill, (800, 800).into());
        assert_eq!(crop.loc, (0., 100.).into());
    }

    #[cfg(feature = "standalone")]
    #[test]
    fn local_raster_and_worker_queue_are_bounded() {
        use crate::settings::Background as Image;
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("test.png");
        let file = std::fs::File::create(&path).unwrap();
        let mut encoder = png::Encoder::new(file, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[255, 0, 0, 255, 0, 255, 0, 128])
            .unwrap();
        let local = Image {
            path: path.to_str().unwrap().to_owned(),
            mode: "tile".into(),
        };
        let texture = local_image(&local, (5, 3)).unwrap();
        assert_eq!(texture.size(), (5, 3).into());
        let mut rows = [1, 2, 3, 0, 0, 0, 0, 0];
        repeat(&mut rows, 3);
        assert_eq!(rows, [1, 2, 3, 1, 2, 3, 1, 2]);
        let (tx, rx) = channel::sync_channel(1);
        let mut background = Background {
            tx: Some(tx),
            ..Default::default()
        };
        background.set_local(Some(&local));
        assert!(background.decoding);
        let generation = background.generation;
        background.set_local(Some(&local));
        assert_eq!(generation, background.generation);
        background.request(Some("solid"));
        let (stale, result) = rx.recv().unwrap();
        assert!(result.is_ok());
        assert_ne!(stale.0, background.generation);
        assert!(!background.ready());
        std::fs::write(&path, "unsupported file").unwrap();
        assert!(load_file(&local, (800, 600)).is_err());
        std::fs::File::create(&path)
            .unwrap()
            .set_len(33 << 20)
            .unwrap();
        assert!(load_file(&local, (800, 600)).is_err());
    }

    #[test]
    fn headless_workload_wallpaper() {
        use crate::{Bind, Color32F, Fourcc, Offscreen, PixmanRenderer, Renderer};
        use smithay::reexports::rustix::time::{ClockId, clock_gettime};
        use std::hash::{DefaultHasher, Hasher};

        let cpu = || std::time::Duration::try_from(clock_gettime(ClockId::ThreadCPUTime)).unwrap();
        let mut renderer = PixmanRenderer::new().unwrap();
        for name in ["daybreak", "nightfall"] {
            let original = Background {
                current: Some((Revision::default(), texture(decode(name).unwrap()).unwrap())),
                ..Default::default()
            };
            for size in [SIZE, (1280, 720), (900, 1080), (841, 713)] {
                let start = cpu();
                let ready = prepare(name, size).unwrap();
                let decode_us = (cpu() - start).as_micros();
                let bytes = if size == SIZE {
                    LENGTH
                } else {
                    assert_eq!(ready.size(), size.into());
                    size.0 as usize * size.1 as usize * 4
                };
                let background = Background {
                    current: Some((Revision::default(), ready)),
                    ..Default::default()
                };
                let mut image = renderer
                    .create_buffer(Fourcc::Argb8888, size.into())
                    .unwrap();
                let area = Rectangle::from_size(size.into());
                let draw = |renderer: &mut PixmanRenderer,
                            image: &mut Image<'static, 'static>,
                            background: &Background,
                            clear| {
                    let mut target = renderer.bind(image).unwrap();
                    let mut frame = renderer
                        .render(&mut target, size.into(), Transform::Normal)
                        .unwrap();
                    frame.clear(clear, &[area]).unwrap();
                    background.draw(&mut frame, area, area, &[], size).unwrap();
                    let sync = frame.finish().unwrap();
                    renderer.wait(&sync).unwrap();
                };
                let checksum = |image: &mut Image<'static, 'static>| {
                    let mut hash = DefaultHasher::new();
                    hash.write(ServerState::framebuffer_bytes(image, size).unwrap());
                    hash.finish()
                };
                draw(&mut renderer, &mut image, &original, Color32F::BLACK);
                let expected = checksum(&mut image);
                let frames = if cfg!(debug_assertions) { 1 } else { 12 };
                let start = cpu();
                for _ in 0..frames {
                    draw(
                        &mut renderer,
                        &mut image,
                        &background,
                        Color32F::new(1., 0., 0., 1.),
                    );
                }
                let frame_us = (cpu() - start).as_micros() / frames;
                assert_eq!(
                    checksum(&mut image),
                    expected,
                    "wallpaper left stale pixels"
                );
                println!(
                    "headless wallpaper {name} {size:?} bytes={bytes} decode_us={decode_us} frame_us={frame_us} hash={expected:016x}"
                );
            }
        }
    }

    #[test]
    fn wallpaper_does_not_show_through_blank_or_locked_frames() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let image = texture(decode("daybreak").unwrap()).unwrap();
        state.background.current = Some((Revision::default(), image));
        state.config.wallpaper = Some("solid");
        for (locked, blank) in [(true, false), (true, true), (false, true)] {
            state.shell.locked = locked;
            state.shell.blank = blank;
            state.repaint = true;
            state.render_if_needed().unwrap();
            crate::tests::assert_framebuffer(&mut state, false);
        }
        state.background.request(Some("solid"));
        assert!(!state.background.ready());
        assert!(!state.background.decoding);
    }

    #[test]
    fn wallpaper_crops_at_the_center_and_rejects_other_names() {
        assert_eq!(crop(1280, 720), Rectangle::from_size((1920., 1080.).into()));
        let portrait = crop(540, 1080);
        assert_eq!(portrait.loc.x, 690.);
        assert_eq!(portrait.size.w, 540.);
        let wide = crop(1920, 800);
        assert_eq!(wide.loc.y, 140.);
        assert_eq!(wide.size.h, 800.);
        assert!(decode("../image").is_err());
        assert!(texture(MmapMut::map_anon(4).unwrap()).is_err());
        for size in [(1920, 810), (3840, 2160), (800, 1200)] {
            assert_eq!(prepare("daybreak", size).unwrap().size(), SIZE.into());
        }
        assert!(mapped_image(MmapMut::map_anon(3).unwrap(), (1, 1), FormatCode::B8G8R8).is_err());
        assert!(mapped_image(MmapMut::map_anon(4).unwrap(), (1, 1), FormatCode::A8).is_err());
        for name in [
            "daybreak",
            "nightfall",
            "starlight",
            "milkyway",
            "aurora",
            "moonlight",
            "chillhills",
            "oceanbreeze",
        ] {
            let pixels = decode(name).unwrap();
            assert_eq!(pixels.len(), 1920 * 1080 * 3);
        }
    }
}

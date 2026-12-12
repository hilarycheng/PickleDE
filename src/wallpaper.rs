//! Keep one immutable wallpaper texture for all outputs. Decode only the two built-in images.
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
    utils::{Buffer, Physical, Rectangle, Transform},
};
use std::{ffi::c_void, io::Cursor};

const SIZE: (i32, i32) = (1920, 1080);
const STRIDE: usize = SIZE.0 as usize * 3;
const LENGTH: usize = STRIDE * SIZE.1 as usize;
type Loaded = (&'static str, Result<PixmanTexture, String>);

#[derive(Default)]
pub struct Background {
    tx: Option<channel::SyncSender<Loaded>>,
    decoding: bool,
    current: Option<(&'static str, PixmanTexture)>,
}

fn decode(name: &str) -> Result<MmapMut, String> {
    let png: &[u8] = match name {
        "nightfall" => include_bytes!(concat!(env!("OUT_DIR"), "/nightfall.png")),
        "daybreak" => include_bytes!(concat!(env!("OUT_DIR"), "/daybreak.png")),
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
    if !(1..=SIZE.0).contains(&size.0) || !(1..=SIZE.1).contains(&size.1) {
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

impl Background {
    pub fn request(&mut self, desired: Option<&'static str>) {
        let Some(name) = desired.filter(|name| *name != "solid") else {
            self.current = None;
            return;
        };
        if self.decoding
            || self
                .current
                .as_ref()
                .is_some_and(|(active, _)| *active == name)
        {
            return;
        }
        let Some(tx) = self.tx.clone() else { return };
        match std::thread::Builder::new()
            .name("wallpaper".into())
            .spawn(move || {
                let _ = tx.send((name, prepare(name, crate::output_size())));
            }) {
            Ok(_) => self.decoding = true,
            Err(e) => eprintln!("wallpaper worker: {e}"),
        }
    }

    pub fn ready(&self) -> bool {
        self.current.is_some()
    }

    pub fn draw(
        &self,
        frame: &mut PixmanFrame<'_, '_>,
        dst: Rectangle<i32, Physical>,
        damage: Rectangle<i32, Physical>,
        covered: &[Rectangle<i32, Physical>],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let Some((_, texture)) = &self.current else {
            return Ok(());
        };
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
        let image_size = texture.size();
        let source = if image_size.w == dst.size.w && image_size.h == dst.size.h {
            Rectangle::from_size(image_size.to_f64())
        } else {
            crop(dst.size.w, dst.size.h)
        };
        frame.render_texture_from_to(texture, source, dst, &visible, &[], Transform::Normal, 1.)?;
        Ok(())
    }
}

fn crop(width: i32, height: i32) -> Rectangle<f64, Buffer> {
    let scale = (SIZE.0 as f64 / width as f64).min(SIZE.1 as f64 / height as f64);
    let w = width as f64 * scale;
    let h = height as f64 * scale;
    Rectangle::new(
        (((SIZE.0 as f64 - w) / 2.), ((SIZE.1 as f64 - h) / 2.)).into(),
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
        let channel::Event::Msg((name, result)) = event else {
            return;
        };
        state.background.decoding = false;
        if state.config.wallpaper != Some(name) {
            // Intermediate requests coalesce while the previous image finishes.
            state.background.request(state.config.wallpaper);
            return;
        }
        match result {
            Ok(image) => {
                state.background.current = Some((name, image));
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
    fn headless_workload_wallpaper() {
        use crate::{Bind, Color32F, Fourcc, Offscreen, PixmanRenderer, Renderer};
        use smithay::reexports::rustix::time::{ClockId, clock_gettime};
        use std::hash::{DefaultHasher, Hasher};

        let cpu = || std::time::Duration::try_from(clock_gettime(ClockId::ThreadCPUTime)).unwrap();
        let mut renderer = PixmanRenderer::new().unwrap();
        for name in ["daybreak", "nightfall"] {
            let original = Background {
                current: Some((name, texture(decode(name).unwrap()).unwrap())),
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
                    current: Some((name, ready)),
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
                    background.draw(&mut frame, area, area, &[]).unwrap();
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
        state.background.current = Some(("daybreak", image));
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
        for name in ["daybreak", "nightfall"] {
            let pixels = decode(name).unwrap();
            assert_eq!(pixels.len(), 1920 * 1080 * 3);
        }
    }
}

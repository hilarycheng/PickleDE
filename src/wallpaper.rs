//! Keep one immutable wallpaper texture for all outputs. Decode only the two built-in images.
use crate::ServerState;
use calloop::{LoopHandle, channel};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Frame, ImportMem,
            pixman::{PixmanFrame, PixmanTexture},
        },
    },
    reexports::wayland_server::Display,
    utils::{Buffer, Physical, Rectangle, Transform},
};
use std::io::Cursor;

const SIZE: (i32, i32) = (1920, 1080);
type Loaded = (&'static str, Result<Vec<u8>, String>);

#[derive(Default)]
pub struct Background {
    tx: Option<channel::SyncSender<Loaded>>,
    decoding: bool,
    current: Option<(&'static str, PixmanTexture)>,
}

fn decode(name: &str) -> Result<Vec<u8>, String> {
    let png: &[u8] = match name {
        "nightfall" => include_bytes!(concat!(env!("OUT_DIR"), "/nightfall.png")),
        "daybreak" => include_bytes!(concat!(env!("OUT_DIR"), "/daybreak.png")),
        _ => return Err("unknown wallpaper".into()),
    };
    let mut reader = png::Decoder::new(Cursor::new(png))
        .read_info()
        .map_err(|e| e.to_string())?;
    let mut pixels = vec![0; (SIZE.0 * SIZE.1 * 4) as usize];
    let frame = reader.next_frame(&mut pixels).map_err(|e| e.to_string())?;
    if (frame.width as i32, frame.height as i32) != SIZE
        || frame.color_type != png::ColorType::Rgba
        || frame.bit_depth != png::BitDepth::Eight
    {
        return Err("wrong wallpaper format".into());
    }
    Ok(pixels)
}

impl Background {
    pub fn request(&mut self, desired: Option<&'static str>) {
        let Some(name) = desired else {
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
                let _ = tx.send((name, decode(name)));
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
        covered: &[Rectangle<i32, Physical>],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let Some((_, texture)) = &self.current else {
            return Ok(());
        };
        let mut visible = dst.subtract_rects(covered.iter().copied());
        if visible.is_empty() {
            return Ok(());
        }
        for region in &mut visible {
            region.loc -= dst.loc;
        }
        frame.render_texture_from_to(
            texture,
            crop(dst.size.w, dst.size.h),
            dst,
            &visible,
            &[],
            Transform::Normal,
            1.,
        )?;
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
        let texture = result.and_then(|pixels| {
            state
                .renderer
                .import_memory(&pixels, Fourcc::Xbgr8888, SIZE.into(), false)
                .map_err(|e| e.to_string())
        });
        match texture {
            Ok(image) => {
                state.background.current = Some((name, image));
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
    fn wallpaper_does_not_show_through_blank_or_locked_frames() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let image = state
            .renderer
            .import_memory(
                &decode("daybreak").unwrap(),
                Fourcc::Xbgr8888,
                SIZE.into(),
                false,
            )
            .unwrap();
        state.background.current = Some(("daybreak", image));
        for (locked, blank) in [(true, false), (true, true), (false, true)] {
            state.shell.locked = locked;
            state.shell.blank = blank;
            state.repaint = true;
            state.render_if_needed().unwrap();
            crate::tests::assert_framebuffer(&mut state, false);
        }
        state.background.request(None);
        assert!(!state.background.ready());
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
        for name in ["daybreak", "nightfall"] {
            let pixels = decode(name).unwrap();
            assert!(pixels.chunks_exact(4).all(|rgba| rgba[3] == 255));
        }
    }
}

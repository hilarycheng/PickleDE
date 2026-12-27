//! Composite the cursor into scanout only. Captures keep the unmodified scene.
use super::{Error, Rect};
use crate::{ServerState, damage::Damage, frames::FrameClock, host::cursor::render};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            ImportMem,
            gles::{GlesRenderer, GlesTexture},
            pixman::PixmanRenderer,
        },
    },
    input::pointer::CursorImageStatus,
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Point},
    wayland::compositor::{SurfaceAttributes, with_states},
};

pub struct Cursor {
    image: CursorImageStatus,
    dirty: bool,
    pixels: Vec<u8>,
    size: (i32, i32),
    hotspot: (i32, i32),
    pub bounds: Option<Rect>,
    pub damage: Damage,
    pub texture: Option<GlesTexture>,
}

impl Default for Cursor {
    fn default() -> Self {
        Self {
            image: CursorImageStatus::default_named(),
            dirty: true,
            pixels: Vec::new(),
            size: (0, 0),
            hotspot: (0, 0),
            bounds: None,
            damage: Damage::default(),
            texture: None,
        }
    }
}

impl Cursor {
    pub fn set(&mut self, image: CursorImageStatus) {
        self.image = image;
        self.dirty = true;
    }

    pub fn committed(&mut self, surface: &WlSurface, destroyed: bool) -> bool {
        if !matches!(&self.image, CursorImageStatus::Surface(s) if s == surface) {
            return false;
        }
        if destroyed {
            self.image = CursorImageStatus::default_named();
        }
        self.dirty = true;
        true
    }

    fn arrow(&mut self) {
        self.size = (16, 22);
        self.hotspot = (0, 0);
        self.pixels.clear();
        self.pixels.resize(16 * 22 * 4, 0);
        for y in 0..20 {
            for x in 0..=y.min(30 - y) / 2 {
                let i = (y * 16 + x) * 4;
                let color: u32 = if x == 0 || x == y.min(30 - y) / 2 || y == 19 {
                    0xff101010
                } else {
                    0xffffffff
                };
                self.pixels[i..i + 4].copy_from_slice(&color.to_ne_bytes());
            }
        }
    }

    pub fn prepare(
        &mut self,
        position: Point<f64, Logical>,
        renderer: &mut PixmanRenderer,
        hide: bool,
        frames: &mut Option<FrameClock>,
    ) {
        if self.dirty {
            self.texture = None;
            let mut ready = false;
            if let CursorImageStatus::Surface(surface) = &self.image
                && surface.is_alive()
            {
                if let Some(clock) = frames
                    && with_states(surface, |s| {
                        !s.cached_state
                            .get::<SurfaceAttributes>()
                            .current()
                            .frame_callbacks
                            .is_empty()
                    })
                {
                    clock.cursor = Some(surface.clone());
                }
                if let Some(mut bitmap) = render(renderer, surface)
                    && let Ok(data) = ServerState::framebuffer_bytes(&mut bitmap.image, bitmap.size)
                {
                    self.pixels.clear();
                    self.pixels.extend_from_slice(data);
                    self.size = bitmap.size;
                    self.hotspot = (bitmap.hotspot.x, bitmap.hotspot.y);
                    ready = true;
                }
            }
            if !ready {
                self.arrow();
            }
        }
        let pos = (
            position.x.floor() as i32 - self.hotspot.0,
            position.y.floor() as i32 - self.hotspot.1,
        );
        let new = (!hide && self.image != CursorImageStatus::Hidden)
            .then(|| Rect::new(pos.into(), self.size.into()));
        self.damage = Damage::default();
        if self.dirty || new != self.bounds {
            for rect in self.bounds.into_iter().chain(new) {
                self.damage.add(rect);
            }
            self.bounds = new;
            self.dirty = false;
        }
    }

    pub fn upload(&mut self, renderer: &mut GlesRenderer) -> Result<(), Error> {
        if self.bounds.is_some() && self.texture.is_none() {
            self.texture = Some(renderer.import_memory(
                &self.pixels,
                Fourcc::Argb8888,
                self.size.into(),
                false,
            )?);
        }
        Ok(())
    }

    pub fn draw(
        &self,
        origin: (i32, i32),
        size: (i32, i32),
        pitch: usize,
        dst: &mut [u8],
        area: Rect,
    ) {
        let Some(mut cursor) = self.bounds else {
            return;
        };
        cursor.loc -= Point::from(origin);
        if size != crate::output_size() {
            cursor = super::output::scale(cursor, crate::output_size(), size);
        }
        let Some(clip) = cursor.intersection(area) else {
            return;
        };
        for y in clip.loc.y..clip.loc.y + clip.size.h {
            for x in clip.loc.x..clip.loc.x + clip.size.w {
                let sy = (y - cursor.loc.y) * self.size.1 / cursor.size.h;
                let sx = (x - cursor.loc.x) * self.size.0 / cursor.size.w;
                let from = (sy * self.size.0 + sx) as usize * 4;
                let to = y as usize * pitch + x as usize * 4;
                debug_assert!(x < size.0);
                let alpha = 255 - u16::from(self.pixels[from + 3]);
                for c in 0..3 {
                    dst[to + c] = self.pixels[from + c]
                        .saturating_add(((u16::from(dst[to + c]) * alpha + 127) / 255) as u8);
                }
            }
        }
    }
}

#[test]
fn cursor_clips_at_output_edges_and_restores_old_bounds() {
    let mut cursor = Cursor::default();
    let mut cpu = PixmanRenderer::new().unwrap();
    cursor.prepare((19., 4.).into(), &mut cpu, false, &mut None);
    let mut bytes = vec![0xff; 6 * 24];
    let area = Rect::from_size((5, 6).into());
    cursor.draw((15, 0), crate::output_size(), 24, &mut bytes, area);
    assert_eq!(bytes[4 * 24 + 4 * 4], 0x10);
    assert!(bytes.chunks_exact(24).all(|row| row[20..] == [255; 4]));
    let prev = cursor.bounds.unwrap();
    cursor.prepare((0., 0.).into(), &mut cpu, true, &mut None);
    assert!(cursor.bounds.is_none());
    assert_eq!(cursor.damage.as_slice(), &[prev]);
}

//! Present the focused Wayland client's cursor on a separate parent surface.
use super::{Buffer, Host, ServerState, buffer};
use crate::damage::Damage;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, Color32F, Frame, Offscreen, Renderer, buffer_dimensions,
            element::{Kind, surface::WaylandSurfaceRenderElement},
            pixman::PixmanRenderer,
            utils::{draw_render_elements, with_renderer_surface_state},
        },
    },
    input::pointer::{CursorImageStatus, CursorImageSurfaceData},
    reexports::{
        pixman::Image,
        wayland_server::{Resource, protocol::wl_surface::WlSurface},
    },
    utils::{Logical, Point, Rectangle, Transform},
    wayland::compositor::{SurfaceAttributes, with_states},
};
use std::io;

pub(super) struct Cursor {
    pub(super) serial: Option<u32>,
    pub(super) dirty: bool,
    pub(super) busy: [bool; 2],
    slots: [Option<Buffer>; 2],
    image: CursorImageStatus,
}

impl Default for Cursor {
    fn default() -> Self {
        Self {
            serial: None,
            dirty: false,
            busy: [false; 2],
            slots: [None, None],
            image: CursorImageStatus::default_named(),
        }
    }
}

pub(crate) struct Bitmap {
    pub(crate) image: Image<'static, 'static>,
    pub(crate) size: (i32, i32),
    pub(crate) hotspot: Point<i32, Logical>,
}

impl Bitmap {
    fn upload<'a>(
        &mut self,
        slot: &'a mut Option<Buffer>,
        shm: &super::wl_shm::WlShm,
        queue: &super::QueueHandle<super::Events>,
        index: usize,
    ) -> io::Result<&'a Buffer> {
        if slot.as_ref().is_none_or(|b| b.size != self.size) {
            if let Some(old) = slot.take() {
                old.buffer.destroy();
            }
            *slot = Some(buffer(shm, queue, self.size, index)?);
        }
        let b = slot.as_mut().unwrap();
        b.pixels.upload(
            ServerState::framebuffer_bytes(&mut self.image, self.size)?,
            self.size,
            &Damage::full(self.size),
        )?;
        Ok(b)
    }
}

// Use the compositor renderer for transforms, scale and alpha. Never pass a client FD to the host.
pub(crate) fn render(renderer: &mut PixmanRenderer, surface: &WlSurface) -> Option<Bitmap> {
    let size = with_renderer_surface_state(surface, |state| {
        let raw = buffer_dimensions(state.buffer()?)?;
        let size = state.surface_size()?;
        if !(1..=512).contains(&raw.w)
            || !(1..=512).contains(&raw.h)
            || !(1..=256).contains(&size.w)
            || !(1..=256).contains(&size.h)
        {
            return None;
        }
        Some((size.w, size.h))
    })??;
    let (element, hotspot) = with_states(surface, |states| {
        let hotspot = states
            .data_map
            .get::<CursorImageSurfaceData>()?
            .lock()
            .ok()?
            .hotspot;
        // Keep cursor positions within a bounded distance from the pointer.
        if hotspot.x.unsigned_abs() > 256 || hotspot.y.unsigned_abs() > 256 {
            return None;
        }
        let element = WaylandSurfaceRenderElement::from_surface(
            renderer,
            surface,
            states,
            (0., 0.).into(),
            1.,
            Kind::Cursor,
        )
        .ok()??;
        Some((element, hotspot))
    })?;
    let mut image = renderer.create_buffer(Fourcc::Argb8888, size.into()).ok()?;
    {
        let mut target = renderer.bind(&mut image).ok()?;
        let mut frame = renderer
            .render(&mut target, size.into(), Transform::Normal)
            .ok()?;
        let area = [Rectangle::from_size(size.into())];
        frame.clear(Color32F::TRANSPARENT, &area).ok()?;
        draw_render_elements::<PixmanRenderer, _, _>(&mut frame, 1., &[element], &area).ok()?;
        let sync = frame.finish().ok()?;
        renderer.wait(&sync).ok()?;
    }
    Some(Bitmap {
        image,
        size,
        hotspot,
    })
}

impl Host {
    pub(crate) fn set_cursor(&mut self, image: CursorImageStatus) {
        self.events.cursor_state.image = image;
        self.events.cursor_state.dirty = true;
    }

    pub(crate) fn cursor_changed(&mut self, surface: &WlSurface, destroyed: bool) {
        if matches!(&self.events.cursor_state.image, CursorImageStatus::Surface(s) if s == surface)
        {
            if destroyed {
                self.events.cursor_state.image = CursorImageStatus::default_named();
            }
            self.events.cursor_state.dirty = true;
        }
    }

    fn present_cursor(&mut self, renderer: &mut PixmanRenderer) -> Option<WlSurface> {
        let state = &mut self.events.cursor_state;
        state.dirty = false;
        let (Some(pointer), Some(serial)) = (&self.events.pointer, state.serial) else {
            return None;
        };
        if state.image == CursorImageStatus::Hidden {
            pointer.set_cursor(serial, None, 0, 0);
            return None;
        }
        let cursor = &self.events.cursor;
        if let CursorImageStatus::Surface(surface) = &state.image
            && surface.is_alive()
        {
            // GTK also hides the pointer by detaching its cursor buffer.
            if !with_renderer_surface_state(surface, |s| s.buffer().is_some()).unwrap_or(false) {
                pointer.set_cursor(serial, None, 0, 0);
                return None;
            }
            let Some(i) = state.busy.iter().position(|busy| !busy) else {
                // Keep only the latest request until the parent releases a slot.
                state.dirty = true;
                return None;
            };
            if let Some(mut bitmap) = render(renderer, surface)
                && let Ok(b) =
                    bitmap.upload(&mut state.slots[i], &self.shm, &self.queue.handle(), 3 + i)
            {
                pointer.set_cursor(serial, Some(cursor), bitmap.hotspot.x, bitmap.hotspot.y);
                cursor.attach(Some(&b.buffer), 0, 0);
                cursor.damage(0, 0, bitmap.size.0, bitmap.size.1);
                cursor.commit();
                state.busy[i] = true;
                return Some(surface.clone());
            }
        }
        pointer.set_cursor(serial, Some(cursor), 0, 0);
        cursor.attach(Some(&self.events.arrow), 0, 0);
        cursor.damage(0, 0, 16, 22);
        cursor.commit();
        None
    }
}

impl ServerState {
    pub(crate) fn update_cursor(&mut self) -> io::Result<()> {
        let Some(host) = self.host.as_mut().filter(|h| h.events.cursor_state.dirty) else {
            return Ok(());
        };
        let surface = host.present_cursor(&mut self.renderer);
        host.queue.flush().map_err(io::Error::other)?;
        if let Some(clock) = &mut self.frames {
            clock.cursor = surface.filter(|s| {
                with_states(s, |states| {
                    !states
                        .cached_state
                        .get::<SurfaceAttributes>()
                        .current()
                        .frame_callbacks
                        .is_empty()
                })
            });
            clock.submit(self.started);
        }
        Ok(())
    }
}

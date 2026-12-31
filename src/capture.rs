use crate::{ClientState, ServerState, output_size, tree::Rect};
use memmap2::MmapMut;
use smithay::{
    backend::allocator::Fourcc,
    reexports::{
        wayland_protocols_wlr::screencopy::v1::server::{
            zwlr_screencopy_frame_v1::{self as frame, ZwlrScreencopyFrameV1 as Frame},
            zwlr_screencopy_manager_v1::{self as manager, ZwlrScreencopyManagerV1 as Manager},
        },
        wayland_server::{
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
            protocol::{wl_buffer::WlBuffer, wl_shm},
        },
    },
    wayland::shm::with_buffer_contents_mut,
};
use std::{
    io::{self, Write},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
};

const PNG_LIMIT: usize = 16 * 1024 * 1024;

// Bound the compressed stream on both ends. Reserve address space up front and
// release written pages on drop, even when a worker's heap would retain them.
pub(crate) struct PngBuffer {
    storage: MmapMut,
    len: usize,
}

impl PngBuffer {
    pub fn new() -> io::Result<Self> {
        Ok(Self {
            storage: MmapMut::map_anon(PNG_LIMIT)?,
            len: 0,
        })
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.storage[..self.len]
    }
}

impl Write for PngBuffer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > self.storage.len() - self.len {
            return Err(io::Error::other("screenshot exceeds 16 MiB"));
        }
        let end = self.len + data.len();
        self.storage[self.len..end].copy_from_slice(data);
        self.len = end;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct Image {
    pub size: (u32, u32),
    bytes: MmapMut,
    permission: Arc<AtomicBool>,
}

pub struct EncodedImage {
    bytes: PngBuffer,
    permission: Arc<AtomicBool>,
}

impl EncodedImage {
    pub fn clipboard_data(&self) -> (Arc<AtomicBool>, Vec<u8>) {
        (self.permission.clone(), self.bytes.as_slice().to_vec())
    }

    pub fn write_to(self, mut writer: impl Write) -> std::io::Result<()> {
        let mut rest = self.bytes.as_slice();
        while !rest.is_empty() {
            if !self.permission.load(Ordering::Acquire) {
                return Err(std::io::Error::other("capture revoked"));
            }
            match writer.write(rest) {
                Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
                Ok(n) => rest = &rest[n..],
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

impl Image {
    pub fn encode(self) -> Result<EncodedImage, String> {
        let mut bytes = PngBuffer::new().map_err(|e| e.to_string())?;
        self.png(&mut bytes)?;
        // Drop the raw mapping before socket I/O. Keep the capture slot until delivery ends.
        Ok(EncodedImage {
            bytes,
            permission: self.permission,
        })
    }

    pub fn png(&self, out: impl Write) -> Result<(), String> {
        if !self.permission.load(Ordering::Acquire) {
            return Err("capture revoked".into());
        }
        let mut encoder = png::Encoder::new(out, self.size.0, self.size.1);
        encoder.set_color(png::ColorType::Rgb);
        let mut png = encoder.write_header().map_err(|e| e.to_string())?;
        // Convert a single row at a time. Keep encoding off the compositor thread.
        let width = self.size.0 as usize;
        let mut rgb = Vec::with_capacity(width * 3);
        let mut stream = png
            .stream_writer_with_size(32768)
            .map_err(|e| e.to_string())?;
        for row in self.bytes.chunks_exact(width * 4) {
            if !self.permission.load(Ordering::Acquire) {
                return Err("capture revoked".into());
            }
            rgb.clear();
            for p in row.chunks_exact(4) {
                let [_, r, g, b] = u32::from_ne_bytes(p.try_into().unwrap()).to_be_bytes();
                rgb.extend_from_slice(&[r, g, b]);
            }
            stream.write_all(&rgb).map_err(|e| e.to_string())?;
        }
        stream.finish().map_err(|e| e.to_string())?;
        png.finish().map_err(|e| e.to_string())?;
        // The IPC worker holds the entire PNG until this final permission check succeeds.
        if !self.permission.load(Ordering::Acquire) {
            return Err("capture revoked".into());
        }
        Ok(())
    }
}

impl ServerState {
    fn copy_screencast(&mut self, rect: Rect, buffer: &WlBuffer) -> bool {
        if self.validate_capture(rect).is_err() {
            return false;
        }
        let length = rect.size.w as usize * rect.size.h as usize * 4;
        with_buffer_contents_mut(buffer, |ptr, len, b| {
            if b.format != wl_shm::Format::Xrgb8888
                || b.offset < 0
                || b.width != rect.size.w
                || b.height != rect.size.h
                || b.stride != b.width * 4
                || (b.offset as usize).saturating_add(length) > len
            {
                return false;
            }
            // SAFETY: The checked pool range holds every packed row. Smithay maps it
            // synchronously and the compositor's own framebuffer cannot alias this pool.
            self.capture_rows(rect, |index, row| {
                let start = b.offset as usize + index * b.stride as usize;
                unsafe { std::ptr::copy_nonoverlapping(row.as_ptr(), ptr.add(start), row.len()) }
            })
            .is_ok()
        })
        .unwrap_or(false)
    }
}

pub struct Access {
    pub enabled: bool,
    pub(crate) sessions: crate::sharing::Sessions,
    epoch: Arc<AtomicBool>,
}
impl Default for Access {
    fn default() -> Self {
        Self {
            enabled: false,
            sessions: Default::default(),
            epoch: Arc::new(AtomicBool::new(true)),
        }
    }
}
impl Access {
    pub fn stop(&mut self) {
        self.epoch.store(false, Ordering::Release);
        *self = Self::default();
    }
}
impl ServerState {
    pub fn screenshot(&mut self, cmd: &str) -> Result<Image, String> {
        let args = cmd.split_whitespace().collect::<Vec<_>>();
        let rect = match args.as_slice() {
            ["screenshot"] => Rect::from_size(self.desktop.size().into()),
            ["screenshot", "active"] => {
                self.validate_capture(Rect::from_size((1, 1).into()))?;
                let id = self.desktop.spaces[self.desktop.active]
                    .focus
                    .ok_or("no active window")?;
                let visible = self
                    .windows
                    .iter()
                    .find(|(i, _)| *i == id)
                    .map(|(_, top)| top)
                    .and_then(|top| {
                        self.tiles
                            .iter()
                            .find(|t| &t.toplevel == top)
                            .map(|t| t.rect)
                    })
                    .or_else(|| {
                        self.x11
                            .views
                            .iter()
                            .find(|(i, _)| *i == id)
                            .map(|(_, v)| v.rect)
                    })
                    .ok_or("window is not visible")?;
                visible
                    .intersection(Rect::from_size(self.desktop.size().into()))
                    .ok_or("window outside desktop")?
            }
            ["screenshot", x, y, w, h] => {
                let num = |s: &str| s.parse::<i32>().map_err(|_| "invalid capture coordinates");
                let (w, h) = (num(w)?, num(h)?);
                if w <= 0 || h <= 0 {
                    return Err("expected positive capture dimensions".into());
                }
                Rect::new((num(x)?, num(y)?).into(), (w, h).into())
            }
            _ => return Err("expected screenshot [x y width height]".into()),
        };
        self.capture(rect)
    }
    pub(crate) fn screenshot_permission(&self) -> Result<Arc<AtomicBool>, String> {
        self.validate_capture(Rect::from_size((1, 1).into()))?;
        Ok(self.access.epoch.clone())
    }

    fn validate_capture(&self, rect: Rect) -> Result<(), String> {
        let (w, h) = self.desktop.size();
        if self.shell.locked || self.shell.blank {
            return Err("session locked".into());
        }
        if rect.size.w <= 0
            || rect.size.h <= 0
            || rect.loc.x < 0
            || rect.loc.y < 0
            || rect.loc.x.saturating_add(rect.size.w) > w
            || rect.loc.y.saturating_add(rect.size.h) > h
        {
            return Err("capture outside desktop".into());
        }
        // Only the active session and allocated images hold strong references.
        if Arc::strong_count(&self.access.epoch) > 4 {
            return Err("capture busy".into());
        }
        Ok(())
    }

    // Validate before allocating or mapping a destination. Copy only the selected rectangle.
    fn capture_rows(
        &mut self,
        rect: Rect,
        mut write: impl FnMut(usize, &[u8]),
    ) -> Result<(), String> {
        let (w, h) = self.desktop.size();
        if let Some(gpu) = &mut self.gpu {
            return gpu.snapshot(rect, (w, h), write).map_err(|e| e.to_string());
        }
        let src =
            Self::framebuffer_bytes(&mut self.framebuffer, (w, h)).map_err(|e| e.to_string())?;
        let stride = w as usize * 4;
        let row_bytes = rect.size.w as usize * 4;
        let offset = rect.loc.y as usize * stride + rect.loc.x as usize * 4;
        for (index, row) in src[offset..]
            .chunks(stride)
            .take(rect.size.h as usize)
            .enumerate()
        {
            write(index, &row[..row_bytes]);
        }
        Ok(())
    }

    fn capture(&mut self, rect: Rect) -> Result<Image, String> {
        // Only the asynchronous PNG worker needs its own snapshot.
        self.validate_capture(rect)?;
        let row_bytes = rect.size.w as usize * 4;
        let mut bytes =
            MmapMut::map_anon(row_bytes * rect.size.h as usize).map_err(|e| e.to_string())?;
        self.capture_rows(rect, |index, source| {
            bytes[index * row_bytes..(index + 1) * row_bytes].copy_from_slice(source);
        })?;
        Ok(Image {
            size: (rect.size.w as u32, rect.size.h as u32),
            bytes,
            permission: self.access.epoch.clone(),
        })
    }
}

pub struct Request {
    area: Option<Rect>,
    used: AtomicBool,
    epoch: Weak<AtomicBool>,
}
impl GlobalDispatch<Manager, ()> for ServerState {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        id: New<Manager>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(id, ());
    }
    fn can_view(client: Client, _: &()) -> bool {
        client
            .get_data::<ClientState>()
            .is_some_and(|data| data.portal.load(Ordering::Acquire))
    }
}
impl Dispatch<Manager, ()> for ServerState {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &Manager,
        request: manager::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let (id, output, local) = match request {
            manager::Request::CaptureOutput { frame, output, .. } => {
                (frame, output, Rect::from_size(output_size().into()))
            }
            manager::Request::CaptureOutputRegion {
                frame,
                output,
                x,
                y,
                width,
                height,
                ..
            } => (
                frame,
                output,
                Rect::new((x, y).into(), (width.max(0), height.max(0)).into()),
            ),
            _ => return,
        };
        let area = state
            .bound_outputs
            .iter()
            .find(|(_, o)| o == &output)
            .and_then(|(i, _)| {
                if !state.access.enabled || state.shell.locked || local.is_empty() {
                    return None;
                }
                let x = local.loc.x.max(0);
                let y = local.loc.y.max(0);
                let (width, height) = output_size();
                let right = local.loc.x.saturating_add(local.size.w).min(width);
                let bottom = local.loc.y.saturating_add(local.size.h).min(height);
                if right <= x || bottom <= y {
                    return None;
                }
                let (ox, oy) = state.desktop.origin(*i);
                Some(Rect::new(
                    (ox + x, oy + y).into(),
                    (right - x, bottom - y).into(),
                ))
            });
        let frame = init.init(
            id,
            Request {
                area,
                used: AtomicBool::new(false),
                epoch: Arc::downgrade(&state.access.epoch),
            },
        );
        let Some(rect) = area else {
            frame.failed();
            return;
        };
        frame.buffer(
            wl_shm::Format::Xrgb8888,
            rect.size.w as u32,
            rect.size.h as u32,
            rect.size.w as u32 * 4,
        );
        if frame.version() >= 3 {
            // xdpw 0.7.1 checks both format IDs even on SHM-only displays.
            // Without a linux-dmabuf global the backend still allocates SHM.
            frame.linux_dmabuf(
                Fourcc::Xrgb8888 as u32,
                rect.size.w as u32,
                rect.size.h as u32,
            );
            frame.buffer_done()
        }
    }
}
impl Dispatch<Frame, Request> for ServerState {
    fn request(
        state: &mut Self,
        _: &Client,
        frame: &Frame,
        request: frame::Request,
        data: &Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let (buffer, damage) = match request {
            frame::Request::Copy { buffer } => (buffer, false),
            frame::Request::CopyWithDamage { buffer } => (buffer, true),
            _ => return,
        };
        let Some(rect) = data.area else { return };
        if data.used.swap(true, Ordering::Relaxed) {
            frame.post_error(frame::Error::AlreadyUsed, "frame already copied");
            return;
        }
        if !data.epoch.ptr_eq(&Arc::downgrade(&state.access.epoch))
            || !state.access.enabled
            || !state.copy_screencast(rect, &buffer)
        {
            frame.failed();
            return;
        }
        frame.flags(frame::Flags::empty());
        if damage {
            frame.damage(0, 0, rect.size.w as u32, rect.size.h as u32)
        }
        let now = state.started.elapsed();
        frame.ready(
            (now.as_secs() >> 32) as u32,
            now.as_secs() as u32,
            now.subsec_nanos(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_limit_includes_the_final_chunk_without_overallocating() {
        let image = Image {
            size: (1, 1),
            bytes: MmapMut::map_anon(4).unwrap(),
            permission: Access::default().epoch,
        };
        let mut png = Vec::new();
        image.png(&mut png).unwrap();
        let mut bytes = PngBuffer::new().unwrap();
        assert!(bytes.as_slice().is_empty());
        // Start near the boundary without touching all 16 MiB in the test.
        bytes.len = PNG_LIMIT - png.len();
        image.png(&mut bytes).unwrap();
        assert_eq!(bytes.as_slice().len(), PNG_LIMIT);
        assert!(bytes.as_slice().ends_with(&png));
        assert!(bytes.write_all(&[0]).is_err());

        bytes.len = PNG_LIMIT - png.len() + 1;
        let error = image.png(&mut bytes).unwrap_err();
        assert_eq!(error, "screenshot exceeds 16 MiB");
        assert!(bytes.as_slice().len() <= PNG_LIMIT);
        assert_eq!(bytes.storage.len(), PNG_LIMIT);
    }

    #[test]
    fn partial_png_writes_stop_after_revocation() {
        struct SlowWriter {
            access: Access,
            accepted: usize,
        }
        impl Write for SlowWriter {
            fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                let count = data.len().min(8);
                self.accepted += count;
                self.access.stop();
                Ok(count)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut writer = SlowWriter {
            access: Access::default(),
            accepted: 0,
        };
        let image = Image {
            size: (1, 1),
            bytes: MmapMut::map_anon(4).unwrap(),
            permission: writer.access.epoch.clone(),
        }
        .encode()
        .unwrap();
        assert!(image.write_to(&mut writer).is_err());
        assert_eq!(writer.accepted, 8);
    }

    #[test]
    fn revocation_during_png_encoding_discards_the_pending_reply() {
        struct StagingBuffer {
            bytes: Vec<u8>,
            access: Access,
        }
        impl Write for StagingBuffer {
            fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                self.bytes.extend_from_slice(data);
                if self.access.enabled && self.bytes.windows(4).any(|part| part == b"IDAT") {
                    self.access.stop();
                }
                Ok(data.len())
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let mut staging = StagingBuffer {
            bytes: Vec::new(),
            access: Access {
                enabled: true,
                ..Default::default()
            },
        };
        let mut bytes = MmapMut::map_anon(4).unwrap();
        bytes.copy_from_slice(&[0x55, 0x66, 0x77, 0xff]);
        let mut image = Image {
            size: (1, 1),
            bytes,
            permission: staging.access.epoch.clone(),
        };
        let result = image.png(&mut staging);
        assert!(!staging.access.enabled);
        assert_eq!(result, Err("capture revoked".into()));
        staging.access.enabled = true;
        assert!(image.png(Vec::new()).is_err());
        image.permission = staging.access.epoch.clone();
        image.png(Vec::new()).unwrap();
    }
}

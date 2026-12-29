//! Own two scanout buffers per connector. Flip completion, never a busy loop, releases the front buffer.
use super::{Error, Rect, Source, cursor::Cursor};
use crate::gpu_trace::{Op, record};
use crate::{damage::Damage, desktop::MAX_OUTPUTS, gpu::Gpu, output_size};
use smithay::{
    backend::{
        allocator::{
            Fourcc,
            dmabuf::{AsDmabuf, Dmabuf},
            gbm::{GbmBuffer, GbmBufferFlags, GbmDevice},
        },
        drm::{
            DrmDeviceFd,
            gbm::{GbmFramebuffer, framebuffer_from_bo},
        },
        renderer::{Bind, Frame, Renderer, Texture},
    },
    reexports::drm::{
        buffer::Buffer,
        control::{
            Device, Mode, ModeFlags, ModeTypeFlags, PageFlipFlags, connector, crtc,
            dumbbuffer::DumbBuffer, framebuffer,
        },
    },
    utils::{Rectangle, Transform},
};
use std::{io, time::Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Route {
    pub name: String,
    pub port: connector::Handle,
    pub crtc: crtc::Handle,
    pub mode: Mode,
}

impl Route {
    pub fn size(&self) -> (i32, i32) {
        let (w, h) = self.mode.size();
        (i32::from(w), i32::from(h))
    }
    pub fn refresh(&self) -> i32 {
        let total = u64::from(self.mode.hsync().2) * u64::from(self.mode.vsync().2);
        let mhz = (u64::from(self.mode.clock()) * 1_000_000)
            .checked_div(total)
            .unwrap_or(u64::from(self.mode.vrefresh()) * 1000);
        i32::try_from(mhz)
            .ok()
            .filter(|v| (10000..=500000).contains(v))
            .unwrap_or(60000)
    }
}

fn score(
    size: (u16, u16),
    requested: Option<(i32, i32)>,
    preferred: bool,
    hz: u32,
) -> (bool, bool, u32, u32) {
    (
        requested == Some((size.0.into(), size.1.into())),
        preferred,
        u32::from(size.0) * u32::from(size.1),
        hz,
    )
}

pub fn routes(card: &DrmDeviceFd, desired: Option<(i32, i32)>) -> io::Result<Vec<Route>> {
    let resources = card.resource_handles()?;
    let mut routes: Vec<Route> = Vec::new();
    let mut requests = Vec::new();
    for &port in resources.connectors() {
        let Ok(info) = card.get_connector(port, true) else {
            continue;
        };
        if info.state() != connector::State::Connected {
            continue;
        }
        let mode = info
            .modes()
            .iter()
            .filter(|m| {
                let (w, h) = m.size();
                (1..=7680).contains(&w)
                    && (1..=4320).contains(&h)
                    && !m
                        .flags()
                        .intersects(ModeFlags::INTERLACE | ModeFlags::DBLSCAN)
            })
            .max_by_key(|m| {
                score(
                    m.size(),
                    desired,
                    m.mode_type().contains(ModeTypeFlags::PREFERRED),
                    m.vrefresh(),
                )
            })
            .copied();
        let Some(mode) = mode else { continue };
        let mut possible = Vec::new();
        if let Some(active) = info
            .current_encoder()
            .and_then(|e| card.get_encoder(e).ok())
            .and_then(|e| e.crtc())
        {
            possible.push(active);
        }
        for enc in info.encoders() {
            if let Ok(enc) = card.get_encoder(*enc) {
                for crtc in resources.filter_crtcs(enc.possible_crtcs()) {
                    if !possible.contains(&crtc) {
                        possible.push(crtc);
                    }
                }
            }
        }
        requests.push((port, info.to_string(), mode, possible));
    }
    // Allocate constrained connectors first. Preserve the kernel's display order for users.
    requests.sort_by_key(|r| r.3.len());
    for (port, name, mode, possible) in requests {
        if let Some(crtc) = possible
            .into_iter()
            .find(|c| !routes.iter().any(|r| r.crtc == *c))
        {
            routes.push(Route {
                name,
                port,
                crtc,
                mode,
            });
        }
        if routes.len() == MAX_OUTPUTS {
            break;
        }
    }
    routes.sort_by_key(|r| resources.connectors().iter().position(|p| *p == r.port));
    Ok(routes)
}

enum Storage {
    Gpu {
        fb: GbmFramebuffer,
        dma: Dmabuf,
        _bo: GbmBuffer,
    },
    Cpu {
        fb: framebuffer::Handle,
        bo: Option<DumbBuffer>,
        card: DrmDeviceFd,
    },
}
impl Storage {
    fn framebuffer(&self) -> framebuffer::Handle {
        match self {
            Self::Gpu { fb, .. } => *fb.as_ref(),
            Self::Cpu { fb, .. } => *fb,
        }
    }
}
impl Drop for Storage {
    fn drop(&mut self) {
        if let Self::Cpu { fb, bo, card } = self {
            let _ = card.destroy_framebuffer(*fb);
            if let Some(bo) = bo.take() {
                let _ = card.destroy_dumb_buffer(bo);
            }
        }
    }
}

struct Slot {
    storage: Storage,
    stale: Damage,
}

impl Slot {
    fn cpu(card: &DrmDeviceFd, size: (i32, i32)) -> Result<Self, Error> {
        let bo = card.create_dumb_buffer((size.0 as u32, size.1 as u32), Fourcc::Xrgb8888, 32)?;
        let fb = match card.add_framebuffer(&bo, 24, 32) {
            Ok(fb) => fb,
            Err(e) => {
                let _ = card.destroy_dumb_buffer(bo);
                return Err(e.into());
            }
        };
        Ok(Self {
            storage: Storage::Cpu {
                fb,
                bo: Some(bo),
                card: card.clone(),
            },
            stale: Damage::full(size),
        })
    }
    fn gpu(
        card: &DrmDeviceFd,
        size: (i32, i32),
        gbm: &GbmDevice<DrmDeviceFd>,
        gpu: &mut Gpu,
    ) -> Result<Self, Error> {
        let flags = GbmBufferFlags::SCANOUT | GbmBufferFlags::RENDERING;
        let mut reason = String::new();
        for flags in [flags, flags | GbmBufferFlags::LINEAR] {
            let mut build = || -> Result<Storage, Error> {
                let handle = gbm.create_buffer_object::<()>(
                    size.0 as u32,
                    size.1 as u32,
                    Fourcc::Xrgb8888,
                    flags,
                )?;
                let bo = GbmBuffer::from_bo(handle, true);
                let fb = framebuffer_from_bo(card, &bo, true)?;
                let mut dma = bo.export()?;
                gpu.renderer.bind(&mut dma)?;
                Ok(Storage::Gpu { fb, dma, _bo: bo })
            };
            match (build)() {
                Ok(storage) => {
                    return Ok(Self {
                        storage,
                        stale: Damage::full(size),
                    });
                }
                Err(e) => reason = e.to_string(),
            }
        }
        Err(format!("GBM scanout import: {reason}").into())
    }
}

pub struct Head {
    pub route: Route,
    slots: [Slot; 2],
    front: Option<usize>,
    modeset: bool,
    pub pending: Option<Instant>,
    pending_lock: bool,
    locked: bool,
    pub blocked: bool,
    pub queued: bool,
}

impl Head {
    fn new(route: &Route, slots: [Slot; 2]) -> Self {
        Self {
            route: route.clone(),
            slots,
            front: None,
            modeset: true,
            pending: None,
            pending_lock: false,
            locked: false,
            blocked: false,
            queued: true,
        }
    }
    pub fn cpu(card: &DrmDeviceFd, route: &Route) -> Result<Self, Error> {
        Ok(Self::new(
            route,
            [
                Slot::cpu(card, route.size())?,
                Slot::cpu(card, route.size())?,
            ],
        ))
    }
    pub fn gpu(
        card: &DrmDeviceFd,
        route: &Route,
        gbm: &GbmDevice<DrmDeviceFd>,
        gpu: &mut Gpu,
    ) -> Result<Self, Error> {
        Ok(Self::new(
            route,
            [
                Slot::gpu(card, route.size(), gbm, gpu)?,
                Slot::gpu(card, route.size(), gbm, gpu)?,
            ],
        ))
    }
    pub fn complete(&mut self, card: &DrmDeviceFd) {
        let Some(next) = self.front.filter(|_| self.pending.is_some()).map(|i| 1 - i) else {
            return;
        };
        // A delayed flip from before a VT switch must never confirm a new lock.
        if self.pending_lock
            && !self.locked
            && card
                .get_crtc(self.route.crtc)
                .ok()
                .and_then(|c| c.framebuffer())
                != Some(self.slots[next].storage.framebuffer())
        {
            return;
        }
        record(Op::Complete, self.route.crtc.into(), next as u8);
        record(Op::Reusable, self.route.crtc.into(), (1 - next) as u8);
        self.pending = None;
        self.front = Some(next);
        self.locked = self.pending_lock;
    }
    pub fn lock_visible(&self) -> bool {
        self.locked && !self.blocked && (self.pending.is_none() || self.pending_lock)
    }
    pub fn begin_lock(&mut self) {
        // Retain ownership of any in-flight buffer until the kernel releases it.
        self.locked = false;
        self.pending_lock = false;
        self.queued = true;
        for slot in &mut self.slots {
            slot.stale = Damage::full(self.route.size());
        }
    }
    pub fn invalidate(&mut self, card: &DrmDeviceFd) {
        record(Op::Invalidated, self.route.crtc.into(), 0);
        self.pending = None;
        let active = card
            .get_crtc(self.route.crtc)
            .ok()
            .and_then(|c| c.framebuffer());
        self.front = self
            .slots
            .iter()
            .position(|s| Some(s.storage.framebuffer()) == active);
        self.modeset = true;
        self.blocked = false;
        self.begin_lock();
    }
    pub fn disable(&mut self, card: &DrmDeviceFd) -> io::Result<()> {
        if self.front.is_some() || self.modeset {
            card.set_crtc(self.route.crtc, None, (0, 0), &[], None)?;
        }
        self.front = None;
        self.pending = None;
        self.modeset = false;
        self.blocked = false;
        self.begin_lock();
        Ok(())
    }

    pub fn damage(&mut self, origin: (i32, i32), changed: &[Rect]) {
        let bounds = Rect::new(origin.into(), output_size().into());
        for dirty in changed {
            let Some(mut region) = dirty.intersection(bounds) else {
                continue;
            };
            region.loc -= bounds.loc;
            // A scaled output must update every destination pixel covered by the filter.
            if self.route.size() != output_size() {
                region = scaled_damage(region, output_size(), self.route.size());
            }
            self.queued = true;
            for slot in &mut self.slots {
                slot.stale.add(region);
            }
        }
    }

    pub fn show(
        &mut self,
        card: &DrmDeviceFd,
        source: &mut Source<'_>,
        origin: (i32, i32),
        desktop_size: (i32, i32),
        cursor: &Cursor,
        lock: bool,
    ) -> Result<(), Error> {
        if self.blocked || !self.queued || self.pending.is_some() {
            return Ok(());
        }
        let next = self.front.map_or(0, |i| 1 - i);
        let size = self.route.size();
        let slot = &mut self.slots[next];
        let dirty = slot.stale.as_slice();
        record(Op::ScanoutBegin, self.route.crtc.into(), next as u8);
        let fb = match (&mut slot.storage, source) {
            (Storage::Gpu { fb, dma, .. }, Source::Gpu(gpu)) => {
                let mut target = gpu.renderer.bind(dma)?;
                let mut frame = gpu
                    .renderer
                    .render(&mut target, size.into(), Transform::Normal)?;
                let logical = output_size();
                // Smithay stores scene row zero in scanout row zero. Keep the same
                // top-left coordinates for the output crop, damage and cursor.
                let src = Rectangle::<i32, _>::new(origin.into(), logical.into()).to_f64();
                Frame::render_texture_from_to(
                    &mut frame,
                    &gpu.screen,
                    src,
                    Rect::from_size(size.into()),
                    dirty,
                    dirty,
                    Transform::Normal,
                    1.,
                )?;
                if let (Some(mut bounds), Some(texture)) = (cursor.bounds, cursor.texture.as_ref())
                {
                    bounds.loc -= smithay::utils::Point::from(origin);
                    if logical != size {
                        bounds = scale(bounds, logical, size);
                    }
                    let mut relative = Damage::default();
                    for area in dirty {
                        if let Some(mut hit) = bounds.intersection(*area) {
                            hit.loc -= bounds.loc;
                            relative.add(hit);
                        }
                    }
                    if !relative.as_slice().is_empty() {
                        Frame::render_texture_from_to(
                            &mut frame,
                            texture,
                            Rectangle::from_size(texture.size()).to_f64(),
                            bounds,
                            relative.as_slice(),
                            &[],
                            Transform::Normal,
                            1.,
                        )?;
                    }
                }
                let _sync = frame.finish()?;
                *fb.as_ref()
            }
            (
                Storage::Cpu {
                    fb, bo: Some(bo), ..
                },
                Source::Cpu(pixels),
            ) => {
                let pitch = bo.pitch() as usize;
                let mut dst = card.map_dumb_buffer(bo)?;
                let stride = desktop_size.0 as usize * 4;
                if pitch < size.0 as usize * 4 || dst.len() < pitch * size.1 as usize {
                    return Err("short KMS buffer".into());
                }
                let (w, h) = output_size();
                for &area in dirty {
                    for y in area.loc.y..area.loc.y + area.size.h {
                        let row =
                            (origin.1 + y * h / size.1) as usize * stride + origin.0 as usize * 4;
                        let x = area.loc.x as usize * 4;
                        let offset = y as usize * pitch + x;
                        let span = &mut dst[offset..offset + area.size.w as usize * 4];
                        if w == size.0 {
                            span.copy_from_slice(&pixels[row + x..row + x + span.len()]);
                        } else {
                            for (i, out) in span.chunks_exact_mut(4).enumerate() {
                                let x = row + ((area.loc.x + i as i32) * w / size.0) as usize * 4;
                                out.copy_from_slice(&pixels[x..x + 4]);
                            }
                        }
                    }
                    cursor.draw(origin, size, pitch, &mut dst, area);
                }
                *fb
            }
            _ => return Err("KMS renderer and scanout mismatch".into()),
        };
        let crtc = self.route.crtc;
        record(Op::ScanoutReady, crtc.into(), next as u8);
        if self.front.is_none() || self.modeset {
            record(Op::SetCrtc, crtc.into(), next as u8);
            card.set_crtc(
                crtc,
                Some(fb),
                (0, 0),
                &[self.route.port],
                Some(self.route.mode),
            )?;
            record(Op::ModeReady, crtc.into(), next as u8);
            self.front = Some(next);
            self.modeset = false;
            self.locked = lock;
        } else {
            record(Op::PageFlip, crtc.into(), next as u8);
            card.page_flip(crtc, fb, PageFlipFlags::EVENT, None)?;
            record(Op::Queued, crtc.into(), next as u8);
            self.pending = Some(Instant::now());
            self.pending_lock = lock;
        }
        self.queued = false;
        slot.stale = Damage::default();
        Ok(())
    }
}

// Project dirty pixel edges outwards. Include the neighbouring source texel for bilinear sampling.
fn scaled_damage(rect: Rect, from: (i32, i32), to: (i32, i32)) -> Rect {
    let edges = |start: i32, len: i32, src: i32, dst: i32| {
        let lo = (start - 1).max(0) * dst / src;
        let hi = ((start + len + 1).min(src) * dst + src - 1) / src;
        (lo, hi - lo)
    };
    let (x, w) = edges(rect.loc.x, rect.size.w, from.0, to.0);
    let (y, h) = edges(rect.loc.y, rect.size.h, from.1, to.1);
    Rect::new((x, y).into(), (w, h).into())
}

pub(super) fn scale(rect: Rect, from: (i32, i32), to: (i32, i32)) -> Rect {
    let x = |v: i32| (v as i64 * to.0 as i64 / from.0 as i64) as i32;
    let y = |v: i32| (v as i64 * to.1 as i64 / from.1 as i64) as i32;
    Rect::new(
        (x(rect.loc.x), y(rect.loc.y)).into(),
        (x(rect.size.w).max(1), y(rect.size.h).max(1)).into(),
    )
}

#[test]
fn mode_prioritizes_explicit_then_edid_then_pixels_and_refresh() {
    let native = score((1920, 1080), None, true, 60);
    assert!(native > score((2560, 1440), None, false, 120));
    assert!(score((1920, 1080), None, true, 100) > native);
    assert!(score((1280, 720), Some((1280, 720)), false, 60) > native);
}

#[test]
fn scaled_cursor_damage_covers_samples_but_stays_local() {
    for (from, to) in [((1920, 1080), (1366, 768)), ((1024, 768), (3840, 2160))] {
        let bounds = Rect::from_size(to.into());
        for (x, y) in [(0, 0), (178, 513), (from.0 - 16, from.1 - 22)] {
            let area = scaled_damage(Rect::new((x, y).into(), (16, 22).into()), from, to);
            assert_eq!(bounds.intersection(area), Some(area));
            assert!(area.size.w * area.size.h < 10_000);
            for px in 0..to.0 {
                if (x..x + 16).contains(&(px * from.0 / to.0)) {
                    assert!((area.loc.x..area.loc.x + area.size.w).contains(&px));
                }
            }
            for py in 0..to.1 {
                if (y..y + 22).contains(&(py * from.1 / to.1)) {
                    assert!((area.loc.y..area.loc.y + area.size.h).contains(&py));
                }
            }
        }
    }
}

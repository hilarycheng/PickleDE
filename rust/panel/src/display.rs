//! Native Wayland objects and bounded, damage-aware SHM double buffering.
mod calendar;
use crate::{
    config::{Config, Item},
    model::{Chip, Model, Target},
    paint::{self, Kind, Scene, Text, calendar::Calendar},
};
use cairo::{Context, Format, ImageSurface};
use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create};
use std::{collections::HashMap, fs::File, io, os::fd::AsFd, rc::Rc};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_compositor, wl_output, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm,
        wl_shm_pool, wl_surface,
    },
};
use wayland_protocols::xdg::shell::client::{xdg_popup, xdg_positioner, xdg_surface, xdg_wm_base};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};
type Error = Box<dyn std::error::Error>;
type Output = wl_output::WlOutput;
type Surface = wl_surface::WlSurface;

struct Buffer {
    buffer: wl_buffer::WlBuffer,
    pixels: ImageSurface,
    previous: Option<Rc<Scene>>,
    busy: bool,
}

impl Buffer {
    fn new(wire: &Wire, w: i32, h: i32, scale: i32) -> Result<Self, Error> {
        let (width, height) = (w * scale, h * scale);
        let length = i64::from(width) * i64::from(height) * 4;
        if length <= 0 || length > 64 * 1024 * 1024 {
            return Err("invalid SHM allocation".into());
        }
        let file = File::from(memfd_create(
            c"picklede-panel",
            MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
        )?);
        file.set_len(length as u64)?;
        fcntl_add_seals(&file, SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL)?;
        // SAFETY: The memfd has a sealed length. Only the panel writes it, and
        // only while Wayland has released this buffer. Cairo owns the mapping.
        let mapping = unsafe { memmap2::MmapMut::map_mut(&file)? };
        let pixels =
            ImageSurface::create_for_data(mapping, Format::ARgb32, width, height, width * 4)?;
        pixels.set_device_scale(scale as f64, scale as f64);
        let pool = wire
            .shm
            .create_pool(file.as_fd(), length as i32, &wire.queue, ());
        let buffer = pool.create_buffer(
            0,
            width,
            height,
            width * 4,
            wl_shm::Format::Argb8888,
            &wire.queue,
            (),
        );
        pool.destroy();
        Ok(Self {
            buffer,
            pixels,
            busy: false,
            previous: None,
        })
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

struct Wire {
    compositor: wl_compositor::WlCompositor,
    shell: ZwlrLayerShellV1,
    desktop: xdg_wm_base::XdgWmBase,
    seat: wl_seat::WlSeat,
    shm: wl_shm::WlShm,
    queue: QueueHandle<Screen>,
}

enum Role {
    Layer(ZwlrLayerSurfaceV1),
    Grabbed {
        shell: xdg_surface::XdgSurface,
        popup: xdg_popup::XdgPopup,
        month: Option<Calendar>,
        // When opened from overflow, keep the surface that received the press alive.
        _owner: Option<Box<Strip>>,
    },
}

struct Strip {
    surface: Surface,
    role: Role,
    buffers: Vec<Buffer>,
    size: Option<(i32, i32)>,
    scale: i32,
    scene: Option<Rc<Scene>>,
    deferred: bool,
}

impl Drop for Strip {
    fn drop(&mut self) {
        match &self.role {
            Role::Layer(role) => role.destroy(),
            Role::Grabbed { shell, popup, .. } => {
                popup.destroy();
                shell.destroy();
            }
        }
        self.surface.destroy();
    }
}

impl Strip {
    fn layer(&self) -> Option<&ZwlrLayerSurfaceV1> {
        match &self.role {
            Role::Layer(role) => Some(role),
            Role::Grabbed { .. } => None,
        }
    }

    fn new(wire: &Wire, head: &Output, kind: Kind, w: i32, h: i32, x: i32, y: i32) -> Self {
        let surface = wire.compositor.create_surface(&wire.queue, ());
        let (layer, anchor, name) = match kind {
            Kind::Bar => (
                Layer::Top,
                Anchor::Top | Anchor::Left | Anchor::Right,
                "picklede-panel",
            ),
            Kind::Dock => (Layer::Bottom, Anchor::Bottom, "picklede-shortcuts"),
            Kind::Menu => (Layer::Overlay, Anchor::Top | Anchor::Left, "picklede-menu"),
            Kind::Tip => (
                Layer::Overlay,
                Anchor::Top | Anchor::Left,
                "picklede-tooltip",
            ),
            Kind::Calendar => unreachable!("the calendar uses a grabbed xdg_popup"),
        };
        let role =
            wire.shell
                .get_layer_surface(&surface, Some(head), layer, name.into(), &wire.queue, ());
        role.set_anchor(anchor);
        role.set_size(w as u32, h as u32);
        role.set_margin(y, 0, if kind == Kind::Dock { 18 } else { 0 }, x);
        role.set_exclusive_zone(if kind == Kind::Bar { h } else { -1 });
        role.set_keyboard_interactivity(KeyboardInteractivity::None);
        if kind == Kind::Tip {
            let region = wire.compositor.create_region(&wire.queue, ());
            surface.set_input_region(Some(&region));
            region.destroy();
        }
        surface.commit();
        Self::empty(surface, Role::Layer(role))
    }

    fn empty(surface: Surface, role: Role) -> Self {
        Self {
            surface,
            role,
            buffers: Vec::with_capacity(2),
            size: None,
            scene: None,
            scale: 1,
            deferred: false,
        }
    }

    fn resize(&mut self, width: u32, height: u32) {
        let size = (width.clamp(1, 32768) as i32, height.clamp(1, 16384) as i32);
        if self.size != Some(size) {
            self.invalidate();
            self.size = Some(size);
        }
    }
    fn invalidate(&mut self) {
        self.scene = None;
        self.buffers.clear();
    }
    fn present(
        &mut self,
        wire: &Wire,
        scale: i32,
        paint: &Text,
        cfg: &Config,
        scene: Scene,
        icons: &HashMap<u32, ImageSurface>,
    ) -> Result<(), Error> {
        let Some((w, h)) = self.size else {
            return Ok(());
        };
        if scale != self.scale {
            self.invalidate();
            self.scale = scale;
            self.surface.set_buffer_scale(scale);
        }
        let Some((lo, hi)) = scene.damage(self.scene.as_deref()) else {
            // Hidden readings and tooltip data can change without changing a visible pixel.
            self.scene = Some(Rc::new(scene));
            self.deferred = false;
            return Ok(());
        };
        if self.buffers.len() < 2 && self.buffers.iter().all(|b| b.busy) {
            self.buffers.push(Buffer::new(wire, w, h, scale)?);
        }
        let Some(slot) = self.buffers.iter_mut().find(|b| !b.busy) else {
            self.deferred = true;
            return Ok(());
        };
        // Keep one immutable scene for this submitted frame and the matching SHM slot.
        let scene = Rc::new(scene);
        if let Some(dirty) = scene.damage(slot.previous.as_deref()) {
            let ctx = Context::new(&slot.pixels)?;
            paint.draw(&ctx, &scene, cfg, dirty, icons)?;
            slot.pixels.flush();
            slot.previous = Some(Rc::clone(&scene));
        }
        self.surface.attach(Some(&slot.buffer), 0, 0);
        self.surface.damage(lo, 0, hi - lo, h);
        slot.busy = true;
        self.surface.commit();
        self.scene = Some(scene);
        self.deferred = false;
        Ok(())
    }
}

struct Head {
    output: Output,
    scale: i32,
    height: i32,
    origin: (i32, i32),
    bar: Strip,
    dock: Option<Strip>,
}
impl Drop for Head {
    fn drop(&mut self) {
        if self.output.version() >= 3 {
            self.output.release();
        }
    }
}
struct Popup {
    head: u32,
    strip: Strip,
    scene: Scene,
    offset: usize,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Point {
    pub head: u32,
    pub kind: Kind,
    pub x: f64,
    pub y: f64,
}
pub enum Input {
    Move(Option<Point>),
    Button(u32, u32),
    Scroll(i32),
    Draw,
}

pub struct Screen {
    pub connection: Connection,
    wire: Wire,
    heads: HashMap<u32, Head>,
    pointer: Option<wl_pointer::WlPointer>,
    wheel: f64,
    popup: Option<Popup>,
    pub events: Vec<Input>,
    text: Text,
    pub pointer_at: Option<Point>,
    height: i32,
    dock_size: Option<(i32, i32)>,
}
fn dock_size(cfg: &Config) -> Option<(i32, i32)> {
    let size = (cfg.icon + 24).min(48);
    cfg.dock.map(|_| ((size + 16) * 5 + 16, size + 24))
}

impl Screen {
    pub fn open(cfg: &Config) -> Result<(Self, EventQueue<Self>), Error> {
        let connection = Connection::connect_to_env()?;
        let (globals, queue) = registry_queue_init::<Self>(&connection)?;
        let q = queue.handle();
        let compositor = globals.bind(&q, 3..=4, ())?;
        let shell = globals.bind(&q, 1..=4, ())?;
        let shm = globals.bind(&q, 1..=1, ())?;
        let seat = globals.bind(&q, 1..=5, ())?;
        let desktop = globals.bind(&q, 1..=1, ())?;
        let wire = Wire {
            compositor,
            shell,
            desktop,
            seat,
            shm,
            queue: q,
        };
        let mut screen = Self {
            connection,
            wire,
            heads: HashMap::new(),
            pointer: None,
            wheel: 0.,
            popup: None,
            events: vec![],
            text: Text::new()?,
            pointer_at: None,
            height: cfg.height,
            dock_size: dock_size(cfg),
        };
        for g in globals.contents().clone_list() {
            if g.interface == "wl_output" {
                screen.add_output(globals.registry(), g.name, g.version);
            }
        }
        screen.connection.flush()?;
        Ok((screen, queue))
    }
    fn add_output(&mut self, registry: &wl_registry::WlRegistry, name: u32, version: u32) {
        let output = registry.bind(name, version.min(4), &self.wire.queue, name);
        let bar = Strip::new(&self.wire, &output, Kind::Bar, 0, self.height, 0, 0);
        let dock = self
            .dock_size
            .map(|(w, h)| Strip::new(&self.wire, &output, Kind::Dock, w, h, 0, 0));
        self.heads.insert(
            name,
            Head {
                output,
                bar,
                dock,
                height: 720,
                scale: 1,
                origin: (0, 0),
            },
        );
    }
    pub fn reconfigure(&mut self, cfg: &Config) {
        self.popup = None;
        let dock = dock_size(cfg);
        for h in self.heads.values_mut() {
            h.bar.invalidate();
            if cfg.height != self.height
                && let Some(role) = h.bar.layer()
            {
                role.set_size(0, cfg.height as u32);
                role.set_exclusive_zone(cfg.height);
                h.bar.surface.commit();
            }
            if dock != self.dock_size {
                h.dock =
                    dock.map(|(w, y)| Strip::new(&self.wire, &h.output, Kind::Dock, w, y, 0, 0));
            } else if let Some(strip) = &mut h.dock {
                strip.invalidate();
            }
        }
        self.dock_size = dock;
        self.height = cfg.height;
    }

    // Reuse the panel geometry. A moving title only damages the radio column.
    pub fn scroll_radio(
        &mut self,
        offset: u32,
        cfg: &Config,
        icons: &HashMap<u32, ImageSurface>,
    ) -> Result<(), Error> {
        for head in self.heads.values_mut() {
            let Some(scene) = head.bar.scene.as_ref() else {
                continue;
            };
            let Some(i) = scene.nodes.iter().position(|n| n.scroll.is_some()) else {
                continue;
            };
            if head.bar.deferred {
                continue;
            }
            let mut next = (**scene).clone();
            next.nodes[i].scroll = Some(offset);
            head.bar
                .present(&self.wire, head.scale, &self.text, cfg, next, icons)?;
        }
        Ok(())
    }

    pub fn render(
        &mut self,
        model: &Model,
        icons: &HashMap<u32, ImageSurface>,
        radio_offset: u32,
    ) -> Result<bool, Error> {
        let mut scrolling = false;
        for (&id, h) in &mut self.heads {
            for (kind, strip) in std::iter::once((Kind::Bar, &mut h.bar))
                .chain(h.dock.iter_mut().map(|s| (Kind::Dock, s)))
            {
                if let Some((width, height)) = strip.size {
                    let mut scene = match kind {
                        Kind::Bar => self.text.bar(model, width, height),
                        Kind::Dock => paint::dock(model, width, height),
                        _ => unreachable!(),
                    };
                    if let Some(node) = scene.nodes.iter_mut().find(|n| n.scroll.is_some()) {
                        node.scroll = Some(radio_offset);
                        scrolling = true;
                    }
                    if let Some(p) = self.pointer_at
                        && p.head == id
                        && p.kind == kind
                    {
                        scene.highlight(scene.hit(p.x, p.y).map(|c| c.target));
                    }
                    strip.present(&self.wire, h.scale, &self.text, &model.cfg, scene, icons)?;
                }
            }
        }
        if let Some(popup) = &mut self.popup
            && let Some(head) = self.heads.get(&popup.head)
            && popup.strip.size.is_some()
        {
            let scene = &mut popup.scene;
            let hot = self
                .pointer_at
                .filter(|p| p.kind == scene.kind && p.head == popup.head)
                .and_then(|p| scene.hit(p.x, p.y).map(|c| c.target));
            scene.highlight(hot);
            // Clock ticks and resource samples do not change the open calendar.
            if scene.kind == Kind::Calendar
                && popup.strip.scale == head.scale
                && popup.strip.scene.as_deref() == Some(scene)
            {
                popup.strip.deferred = false;
                return Ok(scrolling);
            }
            popup.strip.present(
                &self.wire,
                head.scale,
                &self.text,
                &model.cfg,
                scene.clone(),
                icons,
            )?;
        }
        Ok(scrolling)
    }

    pub fn chip(&self, p: Point) -> Option<&Chip> {
        let head = self.heads.get(&p.head)?;
        let layer = match p.kind {
            Kind::Dock => head.dock.as_ref()?,
            Kind::Bar => &head.bar,
            _ => {
                &self
                    .popup
                    .as_ref()
                    .filter(|popup| popup.head == p.head && popup.scene.kind == p.kind)?
                    .strip
            }
        };
        layer.scene.as_ref()?.hit(p.x, p.y)
    }
    #[cfg(test)]
    pub fn point_for(&self, target: crate::model::Target) -> Option<Point> {
        self.heads.iter().find_map(|(&id, head)| {
            let node = head
                .bar
                .scene
                .as_ref()?
                .nodes
                .iter()
                .find(|n| n.chip.target == target)?;
            Some(Point {
                head: id,
                kind: Kind::Bar,
                x: f64::from(node.x + node.w / 2),
                y: f64::from(node.h / 2),
            })
        })
    }
    pub fn overflow(&self, p: Point) -> Vec<Chip> {
        self.heads
            .get(&p.head)
            .and_then(|h| h.bar.scene.as_ref())
            .map(|s| s.overflow.clone())
            .unwrap_or_default()
    }
    pub fn coordinates(&self, p: Point) -> (i32, i32) {
        let origin = self
            .heads
            .get(&p.head)
            .map(|h| h.origin)
            .unwrap_or_default();
        (origin.0 + p.x as i32, origin.1 + p.y as i32)
    }
    pub fn popup(&self) -> Option<Kind> {
        self.popup.as_ref().map(|p| p.scene.kind)
    }
    pub fn tip_text(&self) -> Option<&str> {
        let scene = &self.popup.as_ref()?.scene;
        if scene.kind != Kind::Tip {
            return None;
        }
        Some(&scene.nodes.first()?.chip.text)
    }
    pub fn dismiss(&mut self) {
        self.popup = None;
        if self
            .pointer_at
            .is_some_and(|p| matches!(p.kind, Kind::Menu | Kind::Calendar))
        {
            self.pointer_at = None;
        }
    }
    pub fn show(&mut self, p: Point, cfg: &Config, tip: Option<&str>, items: Vec<Chip>) {
        let Some(head) = self.heads.get(&p.head) else {
            return;
        };
        let width = head.bar.size.map_or(640, |s| s.0);
        let mut scene = if let Some(text) = tip {
            self.text.tip(cfg, text, width)
        } else {
            self.text.menu(cfg, items, width)
        };
        scene.constrain_menu(head.height / head.scale - cfg.height - 10);
        if tip.is_some()
            && let Some(existing) = &mut self.popup
            && existing.head == p.head
            && existing.scene.kind == Kind::Tip
            && (existing.scene.w, existing.scene.h) == (scene.w, scene.h)
        {
            existing.scene = scene;
            return;
        }
        let mid = if p.kind == Kind::Dock {
            p.x as i32 + (width - head.dock.as_ref().and_then(|d| d.size).map_or(0, |s| s.0)) / 2
        } else {
            p.x as i32
        };
        let x = (mid - scene.w / 2).clamp(0, (width - scene.w).max(0));
        let y = if p.kind == Kind::Dock {
            (head.height / self.heads[&p.head].scale
                - 22
                - self.dock_size.unwrap_or_default().1
                - scene.h)
                .max(0)
        } else {
            cfg.height + if tip.is_some() { 5 } else { 0 }
        };
        let layer = Strip::new(&self.wire, &head.output, scene.kind, scene.w, scene.h, x, y);
        self.popup = Some(Popup {
            head: p.head,
            strip: layer,
            scene,
            offset: 0,
        });
    }
    pub fn radio_open(&self) -> bool {
        self.popup
            .as_ref()
            .is_some_and(|menu| matches!(menu.strip.role, Role::Grabbed { month: None, .. }))
    }

    pub fn radio_volume_step(&self, p: Point) -> Option<i32> {
        let width = f64::from(self.popup.as_ref()?.scene.w);
        if p.x <= 50. {
            Some(-1)
        } else if p.x >= width - 50. {
            Some(1)
        } else {
            None
        }
    }

    pub fn update_radio(&mut self, radio: &crate::radio::State) {
        if let Some(menu) = &mut self.popup {
            for chip in menu
                .scene
                .nodes
                .iter_mut()
                .map(|n| &mut n.chip)
                .chain(&mut menu.scene.overflow)
            {
                match chip.target {
                    Target::Station(i) => *chip = radio.station(i),
                    Target::RadioVolume => *chip = radio.volume_chip(),
                    Target::StopRadio if radio.active().is_none() => {
                        chip.text = "Playback ended · Close".into();
                        chip.tone = crate::model::Tone::Muted;
                    }
                    _ => {}
                }
            }
        }
    }

    pub fn scroll_menu(&mut self, direction: i32, page: bool) -> bool {
        let Some(menu) = &mut self.popup else {
            return false;
        };
        if menu.scene.kind != Kind::Menu || menu.scene.overflow.is_empty() {
            return false;
        }
        let rows = menu.scene.nodes.len() - 2;
        let step = if page { rows } else { 1 };
        let start = if direction > 0 {
            (menu.offset + step).min(menu.scene.overflow.len() - rows)
        } else {
            menu.offset.saturating_sub(step)
        };
        menu.offset = start;
        menu.scene.paginate(start);
        true
    }

    fn layer_for(&self, surface: &Surface) -> Option<(u32, Kind)> {
        if let Some(p) = &self.popup
            && &p.strip.surface == surface
        {
            return Some((p.head, p.scene.kind));
        }
        self.heads.iter().find_map(|(&id, h)| {
            if &h.bar.surface == surface {
                Some((id, Kind::Bar))
            } else if h.dock.as_ref().is_some_and(|d| &d.surface == surface) {
                Some((id, Kind::Dock))
            } else {
                None
            }
        })
    }
    fn layers(&mut self) -> impl Iterator<Item = &mut Strip> {
        self.heads
            .values_mut()
            .flat_map(|h| std::iter::once(&mut h.bar).chain(h.dock.iter_mut()))
            .chain(self.popup.iter_mut().map(|p| &mut p.strip))
    }
    pub fn read(&mut self, queue: &mut EventQueue<Self>) -> Result<Vec<Input>, Error> {
        let initial_point = self.pointer_at;
        if let Some(guard) = queue.prepare_read() {
            match guard.read() {
                Err(wayland_client::backend::WaylandError::Io(e))
                    if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.into()),
                Ok(_) => {}
            }
        }
        queue.dispatch_pending(self)?;
        // Replay pointer changes in event order, including clicks followed by a leave.
        self.pointer_at = initial_point;
        Ok(std::mem::take(&mut self.events))
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Screen {
    fn event(
        s: &mut Self,
        registry: &wl_registry::WlRegistry,
        e: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == "wl_output" => s.add_output(registry, name, version),
            wl_registry::Event::GlobalRemove { name } => {
                if s.popup.as_ref().is_some_and(|p| p.head == name) {
                    s.dismiss();
                }
                if s.heads.remove(&name).is_some() {
                    s.events.push(Input::Move(None));
                }
            }
            _ => {}
        }
    }
}
impl Dispatch<Output, u32> for Screen {
    fn event(
        s: &mut Self,
        _: &Output,
        e: wl_output::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(head) = s.heads.get_mut(id) else {
            return;
        };
        match e {
            wl_output::Event::Scale { factor } => {
                head.scale = factor.clamp(1, 4);
                s.events.push(Input::Draw);
            }
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                height,
                ..
            } if flags.contains(wl_output::Mode::Current) => head.height = height,
            wl_output::Event::Geometry { x, y, .. } => head.origin = (x, y),
            _ => {}
        }
    }
}
impl Dispatch<ZwlrLayerSurfaceV1, ()> for Screen {
    fn event(
        s: &mut Self,
        role: &ZwlrLayerSurfaceV1,
        e: zwlr_layer_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                role.ack_configure(serial);
                if let Some(strip) = s.layers().find(|p| p.layer() == Some(role)) {
                    strip.resize(width, height);
                }
                s.events.push(Input::Draw);
            }
            zwlr_layer_surface_v1::Event::Closed => {
                if s.popup
                    .as_ref()
                    .is_some_and(|p| p.strip.layer() == Some(role))
                {
                    s.dismiss();
                }
                s.heads.retain(|_, h| h.bar.layer() != Some(role));
                s.events.push(Input::Draw);
            }
            _ => {}
        }
    }
}
impl Dispatch<wl_buffer::WlBuffer, ()> for Screen {
    fn event(
        s: &mut Self,
        b: &wl_buffer::WlBuffer,
        e: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(e, wl_buffer::Event::Release) {
            let mut draw = false;
            for strip in s.layers() {
                if let Some(slot) = strip.buffers.iter_mut().find(|x| x.buffer == *b) {
                    slot.busy = false;
                    draw = strip.deferred;
                    break;
                }
            }
            if draw {
                s.events.push(Input::Draw);
            }
        }
    }
}
impl Dispatch<wl_seat::WlSeat, ()> for Screen {
    fn event(
        s: &mut Self,
        seat: &wl_seat::WlSeat,
        e: wl_seat::Event,
        _: &(),
        _: &Connection,
        q: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = e
        {
            if caps.contains(wl_seat::Capability::Pointer) {
                if s.pointer.is_none() {
                    s.pointer = Some(seat.get_pointer(q, ()));
                }
            } else if let Some(ptr) = s.pointer.take() {
                if ptr.version() >= 3 {
                    ptr.release();
                }
                s.events.push(Input::Move(None));
            }
        }
    }
}
impl Dispatch<wl_pointer::WlPointer, ()> for Screen {
    fn event(
        s: &mut Self,
        _: &wl_pointer::WlPointer,
        e: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_pointer::Event::*;
        match e {
            Enter {
                surface,
                surface_x: x,
                surface_y: y,
                ..
            } => {
                s.wheel = 0.;
                if let Some((head, kind)) = s.layer_for(&surface) {
                    let p = Point { head, kind, x, y };
                    s.pointer_at = Some(p);
                    s.events.push(Input::Move(Some(p)));
                }
            }
            Motion {
                surface_x: x,
                surface_y: y,
                ..
            } => {
                if let Some(mut p) = s.pointer_at {
                    p.x = x;
                    p.y = y;
                    s.pointer_at = Some(p);
                    s.events.push(Input::Move(Some(p)));
                }
            }
            Leave { .. } => {
                s.pointer_at = None;
                s.events.push(Input::Move(None));
            }
            Button {
                button,
                serial,
                state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                ..
            } => s.events.push(Input::Button(button, serial)),
            Axis { value, .. } if value.is_finite() => {
                s.wheel += value;
                if s.wheel.abs() >= 7.5 {
                    s.events.push(Input::Scroll(s.wheel.signum() as i32));
                    s.wheel = 0.;
                }
            }
            AxisStop { .. } => s.wheel = 0.,
            _ => {}
        }
    }
}

delegate_noop!(Screen:ignore wl_compositor::WlCompositor);
delegate_noop!(Screen:ignore wl_region::WlRegion);
delegate_noop!(Screen:ignore wl_shm::WlShm);
delegate_noop!(Screen:ignore wl_shm_pool::WlShmPool);
delegate_noop!(Screen:ignore Surface);
delegate_noop!(Screen:ignore ZwlrLayerShellV1);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        App,
        config::Item,
        model::{Glyph, Target, Tone},
    };
    use serde_json::json;
    use std::{
        env,
        time::{Duration, Instant},
    };

    #[test]
    #[ignore = "requires an isolated PickleDE --serve and a private temporary HOME"]
    fn headless() {
        let home = env::var("HOME").unwrap();
        assert!(
            home.starts_with("/tmp/") && env::var("WAYLAND_DISPLAY").as_deref() == Ok("picklede-0")
        );
        for key in ["PICKLEDE_PREVIEW_DIR", "XDG_RUNTIME_DIR"] {
            assert_eq!(env::var(key).unwrap(), home);
        }
        let mut cfg = Config::parse(
            &json!({"panel":{"workspace_only":true,"style":"studio","monitors":
            ["tibo","codex","network","disk","gpu","cpu","temperature","memory","ping","volume","weather"]}}),
        );
        cfg.delay = 5;
        let (screen, mut queue) = Screen::open(&cfg).unwrap();
        let app = App::new(cfg.clone(), screen, glib::MainLoop::new(None, false), None);
        app.borrow_mut().configure();
        let mut step = || {
            let main = glib::MainContext::default();
            while main.pending() {
                main.iteration(false);
            }
            let mut a = app.borrow_mut();
            let simulated_pointer = a.screen.pointer_at;
            queue.roundtrip(&mut a.screen).unwrap();
            // This test drives the pointer directly. Ignore the compositor's physical seat position.
            a.screen.pointer_at = simulated_pointer;
            a.screen.events.clear();
            a.paint();
        };
        for _ in 0..3 {
            step();
        }
        let (id, x, settings) = {
            let mut a = app.borrow_mut();
            let (&id, head) = a.screen.heads.iter().next().unwrap();
            let scene = head.bar.scene.as_ref().expect("panel was configured");
            assert_eq!(scene.w, 1920);
            assert_eq!(scene.nodes[0].chip.target, Target::Workspace(1));
            assert!(scene.overflow.is_empty());
            let x = scene.nodes[0].x + 6;
            let node = scene
                .nodes
                .iter()
                .find(|n| n.chip.target == Target::Widget(Item::Settings))
                .unwrap();
            let settings = node.x + 7;
            assert!(
                scene
                    .nodes
                    .iter()
                    .filter(|n| !n.chip.chart.is_empty())
                    .count()
                    >= 2
            );
            let mut text = Text::new().unwrap();
            for width in [320, 480, 640, 800, 1024, 1280, 1440, 1920, 2560] {
                let s = text.bar(&a.model, width, 30);
                assert!(s.nodes.iter().all(|n| n.x >= 0 && n.x + n.w <= width));
                assert!(
                    s.nodes
                        .windows(2)
                        .all(|pair| pair[0].x + pair[0].w <= pair[1].x)
                );
                assert!(
                    s.nodes
                        .iter()
                        .any(|n| n.chip.target == Target::Widget(Item::Power))
                );
            }
            let menu = (0..64)
                .map(|i| {
                    Chip::new(
                        Target::Option(i),
                        format!("Option {i}"),
                        "",
                        Glyph::None,
                        Tone::Normal,
                    )
                })
                .collect();
            let mut menu = a.screen.text.menu(&cfg, menu, 900);
            menu.constrain_menu(460);
            assert!(menu.h <= 460);
            menu.paginate(5);
            assert_eq!(menu.nodes[1].chip.target, Target::Option(5));
            (id, x, settings)
        };
        let point = |x| {
            Some(Point {
                head: id,
                kind: Kind::Bar,
                x: f64::from(x),
                y: 10.,
            })
        };
        for x in [x, settings, x, settings] {
            app.borrow_mut().motion(point(x));
            let deadline = Instant::now() + Duration::from_secs(2);
            while app.borrow().screen.popup.is_none() {
                assert!(Instant::now() < deadline, "tooltip timer stopped at {x}");
                std::thread::sleep(Duration::from_millis(8));
                step();
            }
            step();
            let a = app.borrow();
            let popup = a.screen.popup.as_ref().expect("hover opens a tooltip");
            assert_eq!(popup.scene.kind, Kind::Tip);
            let chip = a.screen.chip(point(x).unwrap()).unwrap();
            assert_eq!(popup.scene.nodes[0].chip.text, chip.tip);
        }
        app.borrow_mut().motion(None);
        step();
        assert!(app.borrow().screen.popup.is_none());
        app.borrow_mut().motion(point(x));
        app.borrow_mut().click(0, -1, 0);
        let timeout = Instant::now() + Duration::from_secs(3);
        while app.borrow().model.state.active != 10 {
            assert!(Instant::now() < timeout, "workspace IPC watch stopped");
            step();
            std::thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(app.borrow().model.row(0)[0].text, "0");
        app.borrow_mut().clear_popup();
    }
}

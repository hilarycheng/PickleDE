//! One non-activating Wayland layer per visible notification.
//! PickleDE animates these layers, so an idle or hidden card never runs a frame timer.
use crate::{
    Error,
    card::{Canvas, Card, Target},
    config::{Align, Config},
    queue::{Queue, VISIBLE},
};
use cairo::{Context, Format, ImageSurface};
use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create};
use std::{collections::HashMap, fs::File, io, os::fd::AsFd, time::Instant};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_registry, wl_seat, wl_shm,
        wl_shm_pool, wl_surface,
    },
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

struct Buffer {
    object: wl_buffer::WlBuffer,
    image: ImageSurface,
    busy: bool,
}
impl Buffer {
    fn new(wire: &Wire, card: &Card, scale: i32) -> Result<Self, Error> {
        let (w, h) = (card.width * scale, card.banner_height() * scale);
        let len = i64::from(w) * i64::from(h) * 4;
        if len <= 0 || len > 32 * 1024 * 1024 {
            return Err("unexpected notification size".into());
        }
        let file = File::from(memfd_create(
            c"picklede-notification",
            MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
        )?);
        file.set_len(len as u64)?;
        fcntl_add_seals(&file, SealFlags::SEAL | SealFlags::SHRINK | SealFlags::GROW)?;
        // SAFETY: The sealed memfd cannot change size. The owner draws only into released buffers.
        let mapping = unsafe { memmap2::MmapMut::map_mut(&file)? };
        let image = ImageSurface::create_for_data(mapping, Format::ARgb32, w, h, w * 4)?;
        image.set_device_scale(scale as f64, scale as f64);
        let pool = wire
            .shm
            .create_pool(file.as_fd(), len as i32, &wire.queue, ());
        let object = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, &wire.queue, ());
        pool.destroy();
        Ok(Self {
            object,
            image,
            busy: false,
        })
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        self.object.destroy();
    }
}

struct Wire {
    compositor: wl_compositor::WlCompositor,
    shell: ZwlrLayerShellV1,
    shm: wl_shm::WlShm,
    queue: QueueHandle<Screen>,
}
struct Head {
    object: wl_output::WlOutput,
    width: i32,
    height: i32,
    scale: i32,
}
impl Drop for Head {
    fn drop(&mut self) {
        if self.object.version() >= 3 {
            self.object.release();
        }
    }
}

struct Window {
    surface: wl_surface::WlSurface,
    role: ZwlrLayerSurfaceV1,
    card: Card,
    offset: i32,
    dirty: bool,
    scale: i32,
    configured: bool,
    buffers: Vec<Buffer>,
}
impl Drop for Window {
    fn drop(&mut self) {
        self.role.destroy();
        self.surface.destroy();
    }
}
impl Window {
    fn create(wire: &Wire, id: u32, card: Card, cfg: &Config, offset: i32, scale: i32) -> Self {
        let surface = wire.compositor.create_surface(&wire.queue, ());
        let role = wire.shell.get_layer_surface(
            &surface,
            None,
            Layer::Overlay,
            "picklede-notifications".into(),
            &wire.queue,
            id,
        );
        role.set_keyboard_interactivity(KeyboardInteractivity::None);
        role.set_exclusive_zone(-1);
        let window = Self {
            surface,
            role,
            card,
            offset,
            configured: false,
            dirty: true,
            scale,
            buffers: Vec::with_capacity(2),
        };
        window.place(cfg);
        window
    }
    fn place(&self, cfg: &Config) {
        let vertical = if cfg.bottom {
            Anchor::Bottom
        } else {
            Anchor::Top
        };
        let horizontal = match cfg.align {
            Align::Left => Anchor::Left,
            Align::Right => Anchor::Right,
            Align::Center => Anchor::empty(),
        };
        self.role.set_anchor(vertical | horizontal);
        self.role
            .set_size(self.card.width as u32, self.card.banner_height() as u32);
        let (left, right) = match cfg.align {
            Align::Left => (10, 0),
            Align::Right => (0, 10),
            Align::Center => (0, 0),
        };
        let (top, bottom) = if cfg.bottom {
            (0, self.offset)
        } else {
            (self.offset, 0)
        };
        self.role.set_margin(top, right, bottom, left);
        self.surface.commit();
    }
    fn update(&mut self, card: Card, cfg: &Config, offset: i32, scale: i32, changed: bool) {
        let resize = (self.card.width, self.card.banner_height(), self.scale)
            != (card.width, card.banner_height(), scale);
        self.dirty |= changed
            || resize
            || self.card.revision != card.revision
            || self.card.has_preview() != card.has_preview()
            || self.card.image != card.image;
        if resize {
            self.buffers.clear();
        }
        self.card = card;
        self.scale = scale;
        if changed || resize || self.offset != offset {
            self.offset = offset;
            self.place(cfg);
        }
    }
    fn paint(
        &mut self,
        wire: &Wire,
        draw: impl FnOnce(&Context, &Card) -> cairo::Result<()>,
    ) -> Result<(), Error> {
        if !self.dirty || !self.configured {
            return Ok(());
        }
        if self.buffers.len() < 2 && self.buffers.iter().all(|b| b.busy) {
            self.buffers
                .push(Buffer::new(wire, &self.card, self.scale)?);
        }
        let Some(buffer) = self.buffers.iter_mut().find(|b| !b.busy) else {
            return Ok(());
        };
        let context = Context::new(&buffer.image)?;
        draw(&context, &self.card)?;
        buffer.image.flush();
        self.surface.set_buffer_scale(self.scale);
        self.surface.attach(Some(&buffer.object), 0, 0);
        self.surface
            .damage(0, 0, self.card.width, self.card.banner_height());
        self.surface.commit();
        buffer.busy = true;
        self.dirty = false;
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub enum Event {
    Draw,
    Closed(u32),
    Click(u32, Target),
}
pub struct Screen {
    pub connection: Connection,
    wire: Wire,
    canvas: Option<Canvas>,
    windows: HashMap<u32, Window>,
    heads: HashMap<u32, Head>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    coords: (f64, f64),
    focus: Option<u32>,
    hover: Option<(u32, Target)>,
    events: Vec<Event>,
    layout_changed: bool,
}
impl Screen {
    pub fn open() -> Result<(Self, EventQueue<Self>), Error> {
        let connection = Connection::connect_to_env()?;
        let (globals, events) = registry_queue_init::<Self>(&connection)?;
        let queue = events.handle();
        let _seat: wl_seat::WlSeat = globals.bind(&queue, 1..=5, ())?;
        let wire = Wire {
            compositor: globals.bind(&queue, 3..=4, ())?,
            shell: globals.bind(&queue, 1..=4, ())?,
            shm: globals.bind(&queue, 1..=1, ())?,
            queue,
        };
        let mut screen = Self {
            connection,
            wire,
            canvas: None,
            windows: HashMap::new(),
            heads: HashMap::new(),
            keyboard: None,
            pointer: None,
            coords: (0., 0.),
            focus: None,
            hover: None,
            events: vec![],
            layout_changed: true,
        };
        for entry in globals.contents().clone_list() {
            if entry.interface == "wl_output" {
                screen.add_head(globals.registry(), entry.name, entry.version);
            }
        }
        screen.connection.flush()?;
        Ok((screen, events))
    }
    fn add_head(&mut self, registry: &wl_registry::WlRegistry, name: u32, version: u32) {
        let object = registry.bind(name, version.min(4), &self.wire.queue, name);
        self.heads.insert(
            name,
            Head {
                object,
                width: 1920,
                height: 1080,
                scale: 1,
            },
        );
    }
    pub fn invalidate(&mut self) {
        self.layout_changed = true;
    }
    pub fn layout(&mut self, queue: &mut Queue, cfg: &Config) -> Result<(), Error> {
        if queue.is_empty() {
            self.windows.clear();
            self.focus = None;
            self.hover = None;
            self.canvas = None;
            return Ok(());
        }
        if self.canvas.is_none() {
            self.canvas = Some(Canvas::new()?);
        }
        let canvas = self.canvas.as_ref().expect("canvas ready");
        let scale = self
            .heads
            .values()
            .map(|head| head.scale)
            .max()
            .unwrap_or(1);
        let width = self
            .heads
            .values()
            .map(|head| head.width / head.scale)
            .min()
            .unwrap_or(1920);
        let height = self
            .heads
            .values()
            .map(|head| head.height / head.scale)
            .min()
            .unwrap_or(1080);
        let width = cfg.width.min((width - 20).max(128));
        let mut offset = if cfg.bottom { 10 } else { cfg.top };
        let limit = height - if cfg.bottom { cfg.top } else { 10 };
        let now = Instant::now();
        let mut full = false;
        for (idx, notice) in queue.iter_mut().enumerate() {
            if idx >= VISIBLE || full {
                notice.hide();
                continue;
            }
            let card = self
                .windows
                .get(&notice.id)
                .filter(|w| {
                    !self.layout_changed
                        && w.card.revision == notice.revision
                        && w.card.width == width
                        && w.card.image == notice.image.is_some()
                        && w.card.has_preview() == notice.preview.is_some()
                })
                .map(|w| w.card.clone())
                .unwrap_or_else(|| canvas.measure(notice, cfg, width));
            if idx > 0 && offset + card.banner_height() > limit {
                full = true;
                notice.hide();
                continue;
            }
            notice.show(cfg.timeout, now);
            let h = card.banner_height();
            if let Some(window) = self.windows.get_mut(&notice.id) {
                if self.focus == Some(notice.id) {
                    // The pointer can stay still while an image moves a button or another card.
                    let dy = if cfg.bottom {
                        offset + h - window.offset - window.card.banner_height()
                    } else {
                        window.offset - offset
                    };
                    self.coords.1 += f64::from(dy);
                    let hit = card
                        .hit(self.coords.0, self.coords.1)
                        .map(|t| (notice.id, t));
                    window.dirty |= self.hover != hit;
                    self.hover = hit;
                }
                window.update(card, cfg, offset, scale, self.layout_changed);
            } else {
                let window = Window::create(&self.wire, notice.id, card, cfg, offset, scale);
                self.windows.insert(notice.id, window);
            }
            notice.hover(self.hover.is_some_and(|(id, _)| id == notice.id), now);
            offset += h + 9;
        }
        self.windows
            .retain(|&id, _| queue.get(id).is_some_and(|n| n.visible));
        if self.focus.is_some_and(|id| !self.windows.contains_key(&id)) {
            self.focus = None;
            self.hover = None;
        }
        self.layout_changed = false;
        Ok(())
    }
    pub fn draw(&mut self, queue: &Queue, cfg: &Config) -> Result<(), Error> {
        let Some(canvas) = &self.canvas else {
            return Ok(());
        };
        for (&id, window) in &mut self.windows {
            let Some(notice) = queue.get(id) else {
                continue;
            };
            let hover = self.hover.filter(|(i, _)| *i == id).map(|(_, t)| t);
            window.paint(&self.wire, |context, card| {
                canvas.draw(context, card, notice, cfg, hover)
            })?;
        }
        Ok(())
    }
    fn point(&mut self, focus: Option<u32>, x: f64, y: f64) {
        self.focus = focus;
        self.coords = (x, y);
        let target = focus.and_then(|id| self.windows.get(&id)?.card.hit(x, y).map(|t| (id, t)));
        if self.hover != target {
            for (id, _) in [self.hover, target].into_iter().flatten() {
                if let Some(window) = self.windows.get_mut(&id) {
                    window.dirty = true;
                }
            }
            self.hover = target;
            self.events.push(Event::Draw);
        }
    }
    fn press(&mut self, button: u32) {
        if let Some((id, target)) = self.hover {
            match button {
                0x110 => self.events.push(Event::Click(id, target)),
                0x111 => self.events.push(Event::Click(id, Target::Close)),
                _ => {}
            }
        }
    }
    pub fn read(&mut self, queue: &mut EventQueue<Self>) -> Result<Vec<Event>, Error> {
        if let Some(guard) = queue.prepare_read() {
            match guard.read() {
                Err(wayland_client::backend::WaylandError::Io(e))
                    if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.into()),
                Ok(_) => {}
            }
        }
        queue.dispatch_pending(self)?;
        Ok(std::mem::take(&mut self.events))
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Screen {
    fn event(
        s: &mut Self,
        r: &wl_registry::WlRegistry,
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
            } if interface == "wl_output" => s.add_head(r, name, version),
            wl_registry::Event::GlobalRemove { name } if s.heads.remove(&name).is_some() => {
                s.events.push(Event::Draw);
            }
            _ => {}
        }
    }
}
impl Dispatch<wl_output::WlOutput, u32> for Screen {
    fn event(
        s: &mut Self,
        _: &wl_output::WlOutput,
        e: wl_output::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(head) = s.heads.get_mut(id) else {
            return;
        };
        match e {
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                width,
                height,
                ..
            } if flags.contains(wl_output::Mode::Current) => {
                head.height = height;
                head.width = width;
            }
            wl_output::Event::Scale { factor } => head.scale = factor.clamp(1, 4),
            _ => return,
        }
        s.events.push(Event::Draw);
    }
}
impl Dispatch<ZwlrLayerSurfaceV1, u32> for Screen {
    fn event(
        s: &mut Self,
        role: &ZwlrLayerSurfaceV1,
        e: zwlr_layer_surface_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(window) = s.windows.get_mut(id).filter(|w| w.role == *role) else {
            return;
        };
        match e {
            zwlr_layer_surface_v1::Event::Configure { serial, .. } => {
                role.ack_configure(serial);
                window.configured = true;
                s.events.push(Event::Draw);
            }
            zwlr_layer_surface_v1::Event::Closed => s.events.push(Event::Closed(*id)),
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
        if let wl_buffer::Event::Release = e {
            for window in s.windows.values_mut() {
                if let Some(buffer) = window.buffers.iter_mut().find(|buf| buf.object == *b) {
                    buffer.busy = false;
                    if window.dirty {
                        s.events.push(Event::Draw);
                    }
                    break;
                }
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
            if caps.contains(wl_seat::Capability::Keyboard) && s.keyboard.is_none() {
                s.keyboard = Some(seat.get_keyboard(q, ()));
            }
            if caps.contains(wl_seat::Capability::Pointer) {
                if s.pointer.is_none() {
                    s.pointer = Some(seat.get_pointer(q, ()));
                }
            } else if let Some(pointer) = s.pointer.take() {
                if pointer.version() >= 3 {
                    pointer.release();
                }
                s.point(None, 0., 0.);
            }
        }
    }
}
impl Dispatch<wl_keyboard::WlKeyboard, ()> for Screen {
    fn event(
        s: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        e: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_keyboard::Event::Key {
            key,
            state: WEnum::Value(wl_keyboard::KeyState::Pressed),
            ..
        } = e
        {
            match key {
                1 => {
                    if let Some(id) = s.focus {
                        s.events.push(Event::Click(id, Target::Close));
                    }
                }
                28 | 96 => s.press(0x110),
                _ => (),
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
                let focus = s
                    .windows
                    .iter()
                    .find_map(|(&id, w)| (w.surface == surface).then_some(id));
                s.point(focus, x, y);
            }
            Motion {
                surface_x: x,
                surface_y: y,
                ..
            } => s.point(s.focus, x, y),
            Leave { surface, .. }
                if s.focus
                    .is_some_and(|id| s.windows.get(&id).is_some_and(|w| w.surface == surface)) =>
            {
                s.point(None, 0., 0.)
            }
            Button {
                button,
                state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                ..
            } => s.press(button),
            _ => {}
        }
    }
}
delegate_noop!(Screen:ignore wayland_client::protocol::wl_region::WlRegion);
delegate_noop!(Screen:ignore wl_surface::WlSurface);
delegate_noop!(Screen:ignore wl_compositor::WlCompositor);
delegate_noop!(Screen:ignore wl_shm::WlShm);
delegate_noop!(Screen:ignore wl_shm_pool::WlShmPool);
delegate_noop!(Screen:ignore ZwlrLayerShellV1);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{App, NAME, PATH, queue::Data};
    use glib::{MainLoop, Variant, variant::ToVariant};
    use std::{cell::RefCell, env, rc::Rc, time::Duration};

    #[test]
    #[ignore = "requires a private session bus and isolated PickleDE --serve"]
    fn headless() {
        let home = env::var("HOME").unwrap();
        assert!(
            home.starts_with("/tmp/") && env::var("WAYLAND_DISPLAY").as_deref() == Ok("picklede-0")
        );
        for key in ["XDG_RUNTIME_DIR", "PICKLEDE_PREVIEW_DIR"] {
            assert_eq!(env::var(key).unwrap(), home);
        }
        assert!(
            env::var("DBUS_SESSION_BUS_ADDRESS")
                .unwrap()
                .starts_with("unix:path=/tmp/")
        );
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).unwrap();
        let messages = Rc::new(RefCell::new(Vec::new()));
        let sink = messages.clone();
        let _signals = bus.subscribe_to_signal(
            bus.unique_name().as_deref(),
            Some(NAME),
            None,
            Some(PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                sink.borrow_mut()
                    .push((signal.signal_name.to_string(), signal.parameters.clone()));
            },
        );
        let (screen, mut queue) = Screen::open().unwrap();
        let app = App::new(
            screen,
            Config::parse(&serde_json::Value::Null),
            MainLoop::new(None, false),
            bus,
        );
        let mut step = || {
            let main = glib::MainContext::default();
            while main.pending() {
                main.iteration(false);
            }
            let mut state = app.borrow_mut();
            queue.roundtrip(&mut state.screen).unwrap();
            for event in std::mem::take(&mut state.screen.events) {
                if let Event::Click(id, target) = event {
                    state.click(id, target);
                }
            }
            state.paint();
        };
        for id in 1..=4 {
            let args = (
                "Example",
                0u32,
                "",
                "Actions",
                "Body",
                vec!["default", "Open", "reply", "Reply"],
                HashMap::<String, Variant>::new(),
                0i32,
            )
                .to_variant();
            assert_eq!(app.borrow_mut().notify(0, Data::read(&args).unwrap().1), id);
        }
        for _ in 0..3 {
            step();
        }
        assert_eq!(app.borrow().screen.windows.len(), 4);
        let click = |id, x, y, button| {
            let mut state = app.borrow_mut();
            state.screen.point(Some(id), x, y);
            state.screen.press(button);
        };
        click(2, 346., 18., 0x110);
        step();
        assert!(app.borrow().queue.get(2).is_none());
        assert!(app.borrow().queue.get(1).is_some());
        click(1, 90., 28., 0x110);
        step();
        let y = app.borrow().screen.windows[&3].card.height - 22;
        click(3, 56., f64::from(y), 0x110);
        step();
        click(4, 100., 38., 0x111);
        step();
        let timeout = Instant::now() + Duration::from_secs(3);
        while messages.borrow().len() < 6 {
            assert!(Instant::now() < timeout);
            step();
            std::thread::sleep(Duration::from_millis(10));
        }
        let events = messages.borrow();
        let actions = events
            .iter()
            .filter(|(name, _)| name == "ActionInvoked")
            .map(|(_, params)| params.get::<(u32, String)>().unwrap())
            .collect::<Vec<_>>();
        let closed = events
            .iter()
            .filter(|(name, _)| name == "NotificationClosed")
            .map(|(_, params)| params.get::<(u32, u32)>().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            actions,
            [(1, "default".to_string()), (3, "reply".to_string())]
        );
        assert_eq!(closed, [(2, 2), (1, 2), (3, 2), (4, 2)]);
        assert!(app.borrow().screen.windows.is_empty());
        drop(events);

        // Hover over a button before the asynchronous preview moves it.
        let raw = (128, 64, 512, true, 8, 4, vec![255u8; 128 * 64 * 4]).to_variant();
        let args = (
            "Example",
            0u32,
            "",
            "Image",
            "Body",
            vec!["reply", "Reply"],
            HashMap::from([
                ("image-data", raw),
                ("x-picklede-screenshot", true.to_variant()),
            ]),
            0,
        )
            .to_variant();
        let id = app.borrow_mut().notify(0, Data::read(&args).unwrap().1);
        let (height, deadline) = {
            let mut state = app.borrow_mut();
            state.paint();
            let height = state.screen.windows[&id].card.height;
            state.screen.point(Some(id), 100., f64::from(height - 22));
            assert_eq!(state.screen.hover, Some((id, Target::Action(0))));
            (height, state.queue.get(id).unwrap().deadline)
        };
        let timeout = Instant::now() + Duration::from_secs(3);
        while !app.borrow().screen.windows[&id].card.has_preview() {
            assert!(Instant::now() < timeout);
            step();
            std::thread::sleep(Duration::from_millis(5));
        }
        let new_height = app.borrow().screen.windows[&id].card.height;
        assert_eq!(new_height, height + 74);
        assert_eq!(app.borrow().screen.hover, Some((id, Target::Body)));
        assert_eq!(app.borrow().queue.get(id).unwrap().deadline, deadline);
        click(id, 100., f64::from(new_height - 22), 0x110);
        step();
        assert!(app.borrow().queue.get(id).is_none());
        let timeout = Instant::now() + Duration::from_secs(3);
        while messages.borrow().len() < 8 {
            assert!(Instant::now() < timeout);
            step();
            std::thread::sleep(Duration::from_millis(5));
        }
        let events = messages.borrow();
        assert_eq!(events[6].0, "ActionInvoked");
        assert_eq!(
            events[6].1.get::<(u32, String)>().unwrap(),
            (id, "reply".into())
        );
        assert_eq!(events[7].0, "NotificationClosed");
        drop(events);
        assert!(app.borrow().reclaim_timer.is_none());

        // A new notification interrupts reclamation even if the image was withdrawn
        // before the first paint. Only the final quiet period should run the timer.
        let image = (512, 512, 2048, true, 8, 4, vec![0u8; 1 << 20]).to_variant();
        let large = (
            "Example",
            0u32,
            "",
            "Large image",
            "",
            Vec::<String>::new(),
            HashMap::from([("image-data", image)]),
            0,
        )
            .to_variant();
        let id = app.borrow_mut().notify(0, Data::read(&large).unwrap().1);
        app.borrow_mut().close(id, crate::WITHDRAWN);
        step();
        assert!(app.borrow().reclaim_timer.is_some());
        let id = app.borrow_mut().notify(0, Data::read(&args).unwrap().1);
        assert!(app.borrow().reclaim_timer.is_none());
        assert!(app.borrow().reclaim);
        app.borrow_mut().close(id, crate::WITHDRAWN);
        step();
        let timeout = Instant::now() + Duration::from_secs(5);
        while app.borrow().reclaim {
            assert!(Instant::now() < timeout);
            step();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.borrow().reclaim_timer.is_none());
    }
}

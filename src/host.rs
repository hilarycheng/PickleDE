//! Nested Wayland presentation for development and previews.
pub(crate) mod cursor;
use crate::{ServerState, damage::Damage, output_size};
use calloop::{Interest, LoopHandle, LoopSignal, Mode, PostAction, generic::Generic};
use smithay::{
    backend::input::{Axis, AxisRelativeDirection, AxisSource, ButtonState, KeyState},
    input::{keyboard::Keycode, pointer::AxisFrame},
    reexports::wayland_server::Display,
    utils::{Physical, Rectangle},
};
use std::{
    fs::File,
    io,
    os::{fd::AsFd, unix::fs::FileExt},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
    backend::WaylandError,
    delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_pointer, wl_registry, wl_seat,
        wl_shm, wl_shm_pool, wl_surface,
    },
};
use wayland_protocols::{
    wp::viewporter::client::{wp_viewport, wp_viewporter},
    xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
};

// Discover the parent directly through Wayland for a nested development window.
pub(crate) fn login_mode() -> Option<(i32, i32)> {
    use wayland_client::protocol::wl_output::{Event, Mode, WlOutput};
    #[derive(Default)]
    struct Probe(Vec<serde_json::Value>);
    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Probe {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    impl Dispatch<WlOutput, usize> for Probe {
        fn event(
            s: &mut Self,
            _: &WlOutput,
            event: Event,
            index: &usize,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            let info = &mut s.0[*index];
            match event {
                Event::Geometry {
                    x, y, transform, ..
                } => {
                    info["rect"]["x"] = x.into();
                    info["rect"]["y"] = y.into();
                    info["rotate"] = (u32::from(transform) % 2 != 0).into();
                }
                Event::Scale { factor } => info["scale"] = factor.max(1).into(),
                Event::Mode {
                    width,
                    height,
                    flags: WEnum::Value(flags),
                    ..
                } if flags.contains(Mode::Current) => {
                    info["active"] = true.into();
                    info["rect"]["width"] = width.into();
                    info["rect"]["height"] = height.into();
                }
                _ => (),
            }
        }
    }
    let conn = Connection::connect_to_env().ok()?;
    let (globals, mut queue) = registry_queue_init::<Probe>(&conn).ok()?;
    let mut state = Probe::default();
    for item in globals
        .contents()
        .clone_list()
        .iter()
        .filter(|g| g.interface == "wl_output")
        .take(16)
    {
        let index = state.0.len();
        state
            .0
            .push(serde_json::json!({"active":false,"scale":1.0,"rect":{"x":0,"y":0}}));
        let _: WlOutput =
            globals
                .registry()
                .bind(item.name, item.version.min(3), &queue.handle(), index);
    }
    queue.roundtrip(&mut state).ok()?;
    for info in &mut state.0 {
        if info["active"] != true {
            continue;
        }
        let mut w = info["rect"]["width"].as_i64()?;
        let mut h = info["rect"]["height"].as_i64()?;
        if info["rotate"] == true {
            std::mem::swap(&mut w, &mut h);
        }
        let scale = info["scale"].as_f64()?;
        info["rect"]["width"] = ((w as f64 / scale).round() as i64).into();
        info["rect"]["height"] = ((h as f64 / scale).round() as i64).into();
    }
    screen_extent(&serde_json::Value::Array(state.0))
}

fn screen_extent(outputs: &serde_json::Value) -> Option<(i32, i32)> {
    let mut left = i64::MAX;
    let mut top = i64::MAX;
    let mut right = i64::MIN;
    let mut bottom = i64::MIN;
    let mut scale: Option<f64> = None;
    for output in outputs.as_array()?.iter().filter(|o| o["active"] == true) {
        // The fullscreen host surface spans all active output rectangles.
        let rect = &output["rect"];
        let x = rect["x"].as_i64()?;
        let y = rect["y"].as_i64()?;
        let w = rect["width"].as_i64()?;
        let h = rect["height"].as_i64()?;
        if w <= 0 || h <= 0 {
            return None;
        }
        left = left.min(x);
        top = top.min(y);
        right = right.max(x.checked_add(w)?);
        bottom = bottom.max(y.checked_add(h)?);
        let factor = output["scale"].as_f64().unwrap_or(1.0);
        if !(0.25..=8.0).contains(&factor) {
            return None;
        }
        scale = Some(if scale.is_none_or(|s| s == factor) {
            factor
        } else {
            1.0
        });
    }
    let scale = scale?;
    let width = (right.checked_sub(left)? as f64 * scale).round();
    let height = (bottom.checked_sub(top)? as f64 * scale).round();
    // Preserve the aspect ratio if a large desktop exceeds the framebuffer budget.
    let ratio = (3840.0 / width).min(2160.0 / height).min(1.0);
    let w = (width * ratio).round() as i32;
    let h = (height * ratio).round() as i32;
    ((1..=3840).contains(&w) && (1..=2160).contains(&h)).then_some((w, h))
}

#[test]
fn login_uses_active_output_pixels_and_global_bounds() {
    use serde_json::json;
    let mut outputs = json!([{"active":false}, {"active":true, "scale":1,
        "rect":{"x":0, "y":0, "width":1920, "height":1080}}]);
    assert_eq!(screen_extent(&outputs), Some((1920, 1080)));
    outputs[1]["scale"] = json!(2);
    assert_eq!(screen_extent(&outputs), Some((3840, 2160)));
    outputs[1]["scale"] = json!(1);
    outputs[0] = json!({"active":true,"rect":{"x":-1920,"y":0,"width":1920,"height":1080}});
    assert_eq!(screen_extent(&outputs), Some((3840, 1080)));
    assert_eq!(screen_extent(&json!([])), None);
    assert_eq!(screen_extent(&json!([{"active":true}])), None);
    outputs[1]["rect"]["width"] = json!(0);
    assert_eq!(screen_extent(&outputs), None);
}

enum Input {
    Key(u32, KeyState, u32),
    Leave,
    PointerLeave,
    Motion(f64, f64, u32),
    Button(u32, ButtonState, u32),
    Scroll(AxisFrame),
}

// The parent may split a single scroll frame across socket reads.
fn scroll_event(
    pending: &mut Option<AxisFrame>,
    event: wl_pointer::Event,
    version: u32,
) -> Option<AxisFrame> {
    use wl_pointer::Event;
    let axis = |value| match value {
        WEnum::Value(wl_pointer::Axis::VerticalScroll) => Some(Axis::Vertical),
        WEnum::Value(wl_pointer::Axis::HorizontalScroll) => Some(Axis::Horizontal),
        _ => None,
    };
    let mut frame = pending.unwrap_or_else(|| AxisFrame::new(0));
    // Older recipients accumulate up to 119 units before converting wheel steps.
    const MAX_WHEEL: i32 = i32::MAX - 120;
    match event {
        Event::Axis {
            axis: a,
            value,
            time,
        } => {
            frame.time = time;
            frame = frame.value(axis(a)?, value);
        }
        Event::AxisStop { axis: a, time } => {
            frame.time = time;
            frame = frame.stop(axis(a)?);
        }
        Event::AxisSource {
            axis_source: WEnum::Value(source),
        } => {
            frame = frame.source(match source {
                wl_pointer::AxisSource::Wheel => AxisSource::Wheel,
                wl_pointer::AxisSource::Finger => AxisSource::Finger,
                wl_pointer::AxisSource::Continuous => AxisSource::Continuous,
                wl_pointer::AxisSource::WheelTilt => AxisSource::WheelTilt,
                _ => return None,
            });
        }
        Event::AxisDiscrete { axis: a, discrete } => {
            frame = frame.v120(
                axis(a)?,
                discrete.saturating_mul(120).clamp(-MAX_WHEEL, MAX_WHEEL),
            );
        }
        Event::AxisValue120 { axis: a, value120 } => {
            frame = frame.v120(axis(a)?, value120.clamp(-MAX_WHEEL, MAX_WHEEL));
        }
        Event::AxisRelativeDirection {
            axis: a,
            direction: WEnum::Value(direction),
        } => {
            frame = frame.relative_direction(
                axis(a)?,
                match direction {
                    wl_pointer::AxisRelativeDirection::Identical => {
                        AxisRelativeDirection::Identical
                    }
                    wl_pointer::AxisRelativeDirection::Inverted => AxisRelativeDirection::Inverted,
                    _ => return None,
                },
            );
        }
        Event::Frame => {
            return pending
                .take()
                .filter(|f| f.axis != (0., 0.) || f.stop != (false, false));
        }
        _ => return None,
    }
    if version < 5 {
        return Some(frame);
    }
    *pending = Some(frame);
    None
}

#[derive(PartialEq)]
enum LockFrame {
    Idle,
    Waiting,
    Done,
}

struct Events {
    lock_frame: LockFrame,
    configured: bool,
    resized: bool,
    closed: bool,
    size: (i32, i32),
    busy: [bool; 2],
    input: Vec<Input>,
    scroll: Option<AxisFrame>,
    cursor_state: cursor::Cursor,
    cursor: wl_surface::WlSurface,
    arrow: wl_buffer::WlBuffer,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
}

impl Events {
    fn push(&mut self, event: Input) {
        if matches!(event, Input::PointerLeave) {
            self.scroll = None;
            self.cursor_state.serial = None;
        }
        if self.input.len() == 1024 {
            // Stop on an overflowing parent stream. Dropping releases could leave keys held.
            self.closed = true;
        } else {
            self.input.push(event);
        }
    }
}

struct Buffer {
    pixels: HostPixels,
    buffer: wl_buffer::WlBuffer,
    size: (i32, i32),
    stale: Damage,
}

struct HostPixels {
    file: File,
    map: Option<memmap2::MmapRaw>,
}

impl HostPixels {
    fn new(length: usize) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        if let Ok(pixels) = Self::shared(length) {
            return Ok(pixels);
        }
        // Keep the row writer for systems without sealed shared memory.
        let file = tempfile::tempfile()?;
        file.set_len(length as u64)?;
        Ok(Self { file, map: None })
    }

    #[cfg(target_os = "linux")]
    fn shared(length: usize) -> io::Result<Self> {
        use smithay::reexports::rustix::fs::{
            MemfdFlags, SealFlags, fcntl_add_seals, memfd_create,
        };
        let file = File::from(memfd_create(
            c"picklede-frame",
            MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
        )?);
        file.set_len(length as u64)?;
        fcntl_add_seals(&file, SealFlags::SEAL | SealFlags::GROW | SealFlags::SHRINK)?;
        let map = Some(memmap2::MmapRaw::map_raw(&file)?);
        Ok(Self { file, map })
    }

    fn remember(&self, stale: &mut Damage, size: (i32, i32), changed: &[Rectangle<i32, Physical>]) {
        if self.map.is_some() {
            for &area in changed {
                stale.add(area);
            }
        } else {
            remember_rows(stale, size, changed);
        }
    }

    fn upload(&mut self, bytes: &[u8], size: (i32, i32), stale: &Damage) -> io::Result<()> {
        let Some(map) = &mut self.map else {
            return write_damage(&self.file, bytes, size, stale);
        };
        let stride = size.0 as usize * 4;
        if map.len() != bytes.len() || bytes.len() != stride * size.1 as usize {
            return Err(io::Error::other("wrong nested framebuffer size"));
        }
        let copy = |offset: usize, len: usize| {
            let source = &bytes[offset..offset + len];
            // SAFETY: The size-sealed mapping and source have identical bounds. The source
            // belongs to Pixman. This slot is new or released by the parent before writing.
            // No Rust references to shared pixels survive the transfer to the parent.
            unsafe {
                std::ptr::copy_nonoverlapping(source.as_ptr(), map.as_mut_ptr().add(offset), len);
            }
        };
        let full = Rectangle::from_size(size.into());
        for area in stale.as_slice().iter().filter_map(|r| r.intersection(full)) {
            let offset = area.loc.y as usize * stride + area.loc.x as usize * 4;
            let width = area.size.w as usize * 4;
            let height = area.size.h as usize;
            if width == stride {
                copy(offset, height * stride);
            } else {
                for row in 0..height {
                    copy(offset + row * stride, width);
                }
            }
        }
        Ok(())
    }
}

pub struct Host {
    pub(super) connection: Connection,
    queue: EventQueue<Events>,
    events: Events,
    pointer_position: Option<(f64, f64)>,
    pub(super) surface: wl_surface::WlSurface,
    viewport: wp_viewport::WpViewport,
    shm: wl_shm::WlShm,
    buffers: [Option<Buffer>; 2],
    pub deferred: bool,
    pub configure_timed_out: bool,
}

fn buffer(
    shm: &wl_shm::WlShm,
    q: &QueueHandle<Events>,
    size: (i32, i32),
    index: usize,
) -> io::Result<Buffer> {
    let (w, h) = size;
    let pixels = HostPixels::new((w * h * 4) as usize)?;
    let pool = shm.create_pool(pixels.file.as_fd(), w * h * 4, q, ());
    let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, q, index);
    pool.destroy();
    Ok(Buffer {
        pixels,
        buffer,
        size,
        stale: Damage::full(size),
    })
}

// Merge overlapping scanlines even when two changes are horizontally far apart.
fn remember_rows(stale: &mut Damage, size: (i32, i32), changed: &[Rectangle<i32, Physical>]) {
    for area in changed {
        stale.add(Rectangle::new(
            (0, area.loc.y).into(),
            (size.0, area.size.h).into(),
        ));
    }
}

// Write once per contiguous run of rows, skipping unchanged gaps.
fn write_damage(file: &File, bytes: &[u8], size: (i32, i32), stale: &Damage) -> io::Result<()> {
    let stride = size.0 as usize * 4;
    for area in stale
        .as_slice()
        .iter()
        .filter_map(|dirty| dirty.intersection(Rectangle::from_size(size.into())))
    {
        let offset = area.loc.y as usize * stride;
        let end = offset + area.size.h as usize * stride;
        let rows = bytes
            .get(offset..end)
            .ok_or_else(|| std::io::Error::other("short framebuffer"))?;
        file.write_all_at(rows, offset as u64)?;
    }
    Ok(())
}

impl Host {
    pub fn discard_scroll(&mut self) {
        self.events.scroll = None;
    }

    // Keep the host coordinates intact across changes to either side of the viewport.
    pub fn pointer_on(&self, (dw, dh): (i32, i32)) -> Option<(f64, f64)> {
        let (x, y) = self.pointer_position?;
        let (w, h) = self.events.size;
        Some((x * dw as f64 / w as f64, y * dh as f64 / h as f64))
    }

    pub(super) fn prepare_gpu(&mut self, locking: bool) -> bool {
        self.deferred = !self.events.configured;
        if self.deferred {
            return false;
        }
        let (w, h) = self.events.size;
        self.viewport.set_destination(w, h);
        if locking && self.events.lock_frame == LockFrame::Idle {
            self.surface.frame(&self.queue.handle(), true);
            self.events.lock_frame = LockFrame::Waiting;
        }
        true
    }

    pub(super) fn flush_gpu(&self, startup: bool) -> io::Result<()> {
        // EGL can read our configure or input into libwayland's queue before calloop
        // sees a readable FD. Wake the normal dispatcher without blocking for a reply.
        if startup || self.queue.prepare_read().is_none() {
            self.connection.display().sync(&self.queue.handle(), false);
        }
        self.queue.flush().map_err(io::Error::other)
    }

    pub fn ready(&self) -> bool {
        self.events.configured && self.events.busy.contains(&false)
    }

    pub fn present(
        &mut self,
        size: (i32, i32),
        bytes: &[u8],
        locking: bool,
        damage: &[Rectangle<i32, Physical>],
    ) -> io::Result<()> {
        let i = self.events.busy.iter().position(|busy| !busy).unwrap();
        let whole = [Rectangle::from_size(size.into())];
        let changed = if self.deferred || locking {
            &whole[..]
        } else {
            damage
        };
        // The other slot can still be on screen. Accumulate damage until its release.
        if let Some(other) = &mut self.buffers[1 - i] {
            if other.size == size {
                other.pixels.remember(&mut other.stale, size, changed);
            } else {
                other.stale = Damage::full(other.size);
            }
        }
        let slot = &mut self.buffers[i];
        if slot.as_ref().is_none_or(|b| b.size != size) {
            if let Some(old) = slot.take() {
                old.buffer.destroy();
            }
            *slot = Some(buffer(&self.shm, &self.queue.handle(), size, i)?);
        }
        let b = slot.as_mut().unwrap();
        b.pixels.remember(&mut b.stale, size, changed);
        b.pixels.upload(bytes, size, &b.stale)?;
        b.stale = Damage::default();
        let (w, h) = self.events.size;
        self.viewport.set_destination(w, h);
        self.surface.attach(Some(&b.buffer), 0, 0);
        if self.surface.version() >= 4 {
            for changed in changed {
                self.surface.damage_buffer(
                    changed.loc.x,
                    changed.loc.y,
                    changed.size.w,
                    changed.size.h,
                );
            }
        } else {
            self.surface.damage(0, 0, w, h);
        }
        if locking && self.events.lock_frame == LockFrame::Idle {
            self.surface.frame(&self.queue.handle(), true);
            self.events.lock_frame = LockFrame::Waiting;
        }
        self.surface.commit();
        crate::gpu_trace::record(crate::gpu_trace::Op::HostSubmit, 0, i as u8);
        self.events.busy[i] = true;
        self.deferred = false;
        self.queue.flush().map_err(io::Error::other)
    }
}

pub fn attach(
    handle: &LoopHandle<'static, (Display<ServerState>, ServerState)>,
    stop: LoopSignal,
) -> Result<Host, Box<dyn std::error::Error>> {
    let connection = if std::env::var("WAYLAND_SOCKET").is_ok() {
        // Let the Wayland library consume the already connected descriptor.
        Connection::connect_to_env()?
    } else {
        let display = std::env::var_os("WAYLAND_DISPLAY")
            .map(std::path::PathBuf::from)
            .ok_or(wayland_client::ConnectError::NoCompositor)?;
        let path = if display.is_absolute() {
            display
        } else {
            std::env::var_os("XDG_RUNTIME_DIR")
                .map(std::path::PathBuf::from)
                .filter(|dir| dir.is_absolute())
                .ok_or(wayland_client::ConnectError::NoCompositor)?
                .join(display)
        };
        let stream = crate::ipc::connect(path, "Wayland parent")?;
        stream.set_write_timeout(None)?;
        Connection::from_socket(stream)?
    };
    let (globals, queue) = crate::seat_timeout::request(
        &connection,
        "parent registry",
        std::time::Duration::from_secs(8),
        || registry_queue_init::<Events>(&connection),
    )?;
    let q = queue.handle();
    let compositor: wl_compositor::WlCompositor = globals.bind(&q, 1..=4, ())?;
    let shm: wl_shm::WlShm = globals.bind(&q, 1..=1, ())?;
    let wm: xdg_wm_base::XdgWmBase = globals.bind(&q, 1..=3, ())?;
    let _: wl_seat::WlSeat = globals.bind(&q, 3..=9, ())?;
    let viewporter: wp_viewporter::WpViewporter = globals.bind(&q, 1..=1, ())?;
    let surface = compositor.create_surface(&q, ());
    let viewport = viewporter.get_viewport(&surface, &q, ());
    let shell = wm.get_xdg_surface(&surface, &q, ());
    let role = shell.get_toplevel(&q, ());
    let preview = std::env::var_os("PICKLEDE_PREVIEW_DIR").is_some()
        && std::env::var("PICKLEDE_SESSION").as_deref() == Ok("0");
    if preview {
        role.set_title("PickleDE Preview".into());
        role.set_app_id("org.picklede.Preview".into());
    } else {
        role.set_title("PickleDE".into());
        role.set_app_id("org.picklede.Session".into());
    }
    if !preview || std::env::var("PICKLEDE_PREVIEW_FULLSCREEN").as_deref() == Ok("1") {
        role.set_fullscreen(None);
    }
    surface.commit();
    let cursor = compositor.create_surface(&q, ());
    let arrow = buffer(&shm, &q, (16, 22), 2)?;
    let mut pixels = [0u8; 16 * 22 * 4];
    for y in 0..20 {
        for x in 0..=y.min(30 - y) / 2 {
            let i = (y * 16 + x) * 4;
            let color: u32 = if x == 0 || x == y.min(30 - y) / 2 || y == 19 {
                0xff101010
            } else {
                0xffffffff
            };
            pixels[i..i + 4].copy_from_slice(&color.to_ne_bytes());
        }
    }
    arrow.pixels.file.write_all_at(&pixels, 0)?;
    queue.flush()?;
    let events = Events {
        lock_frame: LockFrame::Idle,
        configured: false,
        resized: false,
        closed: false,
        size: output_size(),
        busy: [false; 2],
        input: vec![],
        scroll: None,
        cursor_state: Default::default(),
        cursor,
        arrow: arrow.buffer,
        pointer: None,
        keyboard: None,
    };
    // A parent can answer the registry round trip but never configure the window.
    // Keep dispatching input, close requests and signals during this initial wait.
    let startup = stop.clone();
    handle.insert_source(
        calloop::timer::Timer::from_duration(std::time::Duration::from_secs(8)),
        move |_, _, (_, state)| {
            let host = state.host.as_mut().unwrap();
            if !host.events.configured && !host.events.closed {
                host.configure_timed_out = true;
                startup.stop();
            }
            calloop::timer::TimeoutAction::Drop
        },
    )?;
    handle.insert_source(
        Generic::new(
            queue.as_fd().try_clone_to_owned()?,
            Interest::READ,
            Mode::Level,
        ),
        move |_, _, (display, state)| {
            let host = state.host.as_mut().unwrap();
            let old_size = host.events.size;
            if let Some(guard) = host.queue.prepare_read() {
                // A lone wl_display.delete_id is consumed without a queued event.
                match guard.read() {
                    Ok(_) => (),
                    Err(WaylandError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock => (),
                    Err(error) => return Err(io::Error::other(error)),
                }
            }
            host.queue
                .dispatch_pending(&mut host.events)
                .map_err(io::Error::other)?;
            host.queue.flush().map_err(io::Error::other)?;
            if host.events.closed {
                stop.stop();
                return Ok(PostAction::Remove);
            }
            state.repaint |= host.events.resized || (host.deferred && host.ready());
            host.deferred |= host.events.resized;
            host.events.resized = false;
            let input = std::mem::take(&mut host.events.input);
            let resized_pointer = if old_size != host.events.size
                && !input.iter().any(|e| matches!(e, Input::PointerLeave))
            {
                host.pointer_on(state.desktop.size())
            } else {
                None
            };
            if host.events.lock_frame == LockFrame::Done {
                host.events.lock_frame = LockFrame::Idle;
                state.confirm_lock();
                state.publish();
            }
            if let Some(position) = resized_pointer {
                state.pointer_motion(position.into(), state.started.elapsed().as_millis() as u32);
            }
            for event in input {
                state.activity();
                match event {
                    Input::Key(key, s, t) => state.keyboard_key(Keycode::from(key + 8), s, t),
                    Input::Leave => {
                        state.resize_mode = false;
                        let t = state.started.elapsed().as_millis() as u32;
                        for key in state.keyboard.pressed_keys() {
                            state.keyboard_key(key, KeyState::Released, t)
                        }
                        for button in state.pressed_buttons.clone() {
                            state.pointer_button(button, ButtonState::Released, t)
                        }
                    }
                    Input::PointerLeave => {
                        state.host.as_mut().unwrap().pointer_position = None;
                        state.pointer_leave();
                    }
                    Input::Motion(x, y, t) => {
                        state.pointer_outside = false;
                        let host = state.host.as_mut().unwrap();
                        host.pointer_position = Some((x, y));
                        let position = host.pointer_on(state.desktop.size()).unwrap();
                        state.pointer_motion(position.into(), t)
                    }
                    Input::Button(b, s, t) => state.pointer_button(b, s, t),
                    Input::Scroll(frame) => {
                        let pointer = state.pointer.clone();
                        pointer.axis(state, frame);
                        pointer.frame(state);
                    }
                }
            }
            state.render_if_needed().map_err(io::Error::other)?;
            display.flush_clients()?;
            Ok(PostAction::Continue)
        },
    )?;
    Ok(Host {
        connection,
        queue,
        events,
        pointer_position: None,
        surface,
        viewport,
        shm,
        buffers: [None, None],
        deferred: true,
        configure_timed_out: false,
    })
}

impl Dispatch<wl_callback::WlCallback, bool> for Events {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        locking: &bool,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if *locking {
            state.lock_frame = LockFrame::Done;
        }
    }
}

delegate_noop!(Events: ignore wl_compositor::WlCompositor);
delegate_noop!(Events: ignore wl_shm::WlShm);
delegate_noop!(Events: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Events: ignore wl_surface::WlSurface);
delegate_noop!(Events: ignore wp_viewporter::WpViewporter);
delegate_noop!(Events: ignore wp_viewport::WpViewport);

#[cfg(test)]
#[test]
fn silent_parent_cannot_block_registry_discovery() {
    use std::{io::Read, os::unix::net::UnixStream, time::Duration};

    let (client, mut peer) = UnixStream::pair().unwrap();
    let connection = Connection::from_socket(client).unwrap();
    // Drain requests without answering them. Bound even a failed test.
    peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let reader = std::thread::spawn(move || peer.read_to_end(&mut Vec::new()));
    let result = crate::seat_timeout::request(
        &connection,
        "parent registry",
        Duration::from_millis(100),
        || registry_queue_init::<Events>(&connection),
    );
    let error = result.expect_err("silent parent answered a request");
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert!(error.to_string().contains("parent registry"));
    assert!(reader.join().unwrap().unwrap() > 0);
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Events {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<wl_buffer::WlBuffer, usize> for Events {
    fn event(
        s: &mut Self,
        _: &wl_buffer::WlBuffer,
        _: wl_buffer::Event,
        i: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if *i < 2 {
            crate::gpu_trace::record(crate::gpu_trace::Op::HostRelease, 0, *i as u8);
            s.busy[*i] = false
        } else if (3..=4).contains(i) {
            s.cursor_state.busy[*i - 3] = false;
        }
    }
}
impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Events {
    fn event(
        _: &mut Self,
        wm: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial)
        }
    }
}
impl Dispatch<xdg_surface::XdgSurface, ()> for Events {
    fn event(
        s: &mut Self,
        surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            s.configured = true;
            s.resized = true;
        }
    }
}
impl Dispatch<xdg_toplevel::XdgToplevel, ()> for Events {
    fn event(
        s: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } if width > 0 && height > 0 => {
                s.size = (width, height)
            }
            xdg_toplevel::Event::Close => s.closed = true,
            _ => (),
        }
    }
}
impl Dispatch<wl_seat::WlSeat, ()> for Events {
    fn event(
        s: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        q: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        else {
            return;
        };
        if caps.contains(wl_seat::Capability::Keyboard) {
            s.keyboard.get_or_insert_with(|| seat.get_keyboard(q, ()));
        } else if let Some(k) = s.keyboard.take() {
            k.release();
            s.push(Input::Leave)
        }
        if caps.contains(wl_seat::Capability::Pointer) {
            s.pointer.get_or_insert_with(|| seat.get_pointer(q, ()));
        } else if let Some(p) = s.pointer.take() {
            p.release();
            s.push(Input::PointerLeave);
            s.push(Input::Leave)
        }
    }
}
impl Dispatch<wl_keyboard::WlKeyboard, ()> for Events {
    fn event(
        s: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(k),
                time,
                ..
            } if key <= 767 => s.push(Input::Key(
                key,
                if k == wl_keyboard::KeyState::Pressed {
                    KeyState::Pressed
                } else {
                    KeyState::Released
                },
                time,
            )),
            wl_keyboard::Event::Leave { .. } => s.push(Input::Leave),
            _ => (),
        }
    }
}
impl Dispatch<wl_pointer::WlPointer, ()> for Events {
    fn event(
        s: &mut Self,
        p: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_pointer::Event;
        match event {
            Event::Enter {
                serial,
                surface_x,
                surface_y,
                ..
            } => {
                s.cursor_state.serial = Some(serial);
                s.cursor_state.dirty = true;
                s.push(Input::Motion(surface_x, surface_y, 0))
            }
            Event::Motion {
                surface_x,
                surface_y,
                time,
            } => s.push(Input::Motion(surface_x, surface_y, time)),
            Event::Leave { .. } => s.push(Input::PointerLeave),
            Event::Button {
                button,
                state: WEnum::Value(b),
                time,
                ..
            } => s.push(Input::Button(
                button,
                if b == wl_pointer::ButtonState::Pressed {
                    ButtonState::Pressed
                } else {
                    ButtonState::Released
                },
                time,
            )),
            other => {
                if let Some(frame) = scroll_event(&mut s.scroll, other, p.version()) {
                    s.push(Input::Scroll(frame));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_frames_keep_both_axes_and_end_at_the_parent_frame() {
        use wl_pointer::{Axis as Direction, Event};
        let x = WEnum::Value(Direction::HorizontalScroll);
        let y = WEnum::Value(Direction::VerticalScroll);
        let mut pending = None;
        for event in [
            Event::AxisValue120 {
                axis: y,
                value120: 30,
            },
            Event::AxisSource {
                axis_source: WEnum::Value(wl_pointer::AxisSource::Wheel),
            },
            Event::AxisRelativeDirection {
                axis: x,
                direction: WEnum::Value(wl_pointer::AxisRelativeDirection::Inverted),
            },
            Event::Axis {
                axis: x,
                value: -2.5,
                time: 8,
            },
            Event::Axis {
                axis: y,
                value: 3.75,
                time: 8,
            },
        ] {
            assert!(scroll_event(&mut pending, event, 9).is_none());
        }
        let frame = scroll_event(&mut pending, Event::Frame, 9).unwrap();
        assert_eq!(frame.time, 8);
        assert_eq!(frame.source, Some(AxisSource::Wheel));
        assert_eq!(frame.axis, (-2.5, 3.75));
        assert_eq!(frame.v120, Some((0, 30)));
        assert_eq!(frame.relative_direction.0, AxisRelativeDirection::Inverted);
        assert!(scroll_event(&mut pending, Event::Frame, 9).is_none());
        assert!(scroll_event(&mut pending, Event::AxisStop { axis: x, time: 9 }, 9).is_none());
        let stop = scroll_event(&mut pending, Event::Frame, 9).unwrap();
        assert_eq!(stop.stop, (true, false));
        assert_eq!(stop.time, 9);
        assert!(stop.v120.is_none() && stop.source.is_none());
    }

    #[test]
    fn legacy_scroll_does_not_wait_for_unavailable_frame_events() {
        use wl_pointer::Event;
        let mut pending = None;
        let axis = WEnum::Value(wl_pointer::Axis::VerticalScroll);
        let value = || Event::Axis {
            axis,
            time: 2,
            value: -12.,
        };
        assert_eq!(
            scroll_event(&mut pending, value(), 4).unwrap().axis,
            (0., -12.)
        );
        assert!(pending.is_none());
        for discrete in [-1, i32::MIN] {
            assert!(
                scroll_event(&mut pending, Event::AxisDiscrete { axis, discrete }, 5).is_none()
            );
            assert!(scroll_event(&mut pending, value(), 5).is_none());
            let frame = scroll_event(&mut pending, Event::Frame, 5).unwrap();
            let steps = frame.v120.unwrap().1;
            if discrete == -1 {
                assert_eq!(steps, -120);
            } else {
                assert!(steps < 0 && steps > i32::MIN + 119);
            }
        }
    }

    #[test]
    fn headless_workload_nested_uploads() {
        use smithay::reexports::rustix::time::{ClockId, clock_gettime};
        let cpu = || std::time::Duration::try_from(clock_gettime(ClockId::ThreadCPUTime)).unwrap();
        let size = (1920, 1080);
        let mut source = vec![17u8; 1920 * 1080 * 4];
        let mut pixels = HostPixels::new(source.len()).unwrap();
        pixels.upload(&source, size, &Damage::full(size)).unwrap();
        let rect = |x, y, w, h| Rectangle::new((x, y).into(), (w, h).into());
        let cases: [(&str, &[_], usize); 5] = [
            ("caret", &[rect(84, 912, 8, 18)], 512),
            (
                "paired",
                &[rect(16, 16, 8, 18), rect(1896, 1046, 8, 18)],
                256,
            ),
            ("panel", &[rect(0, 0, 1920, 40)], 128),
            ("window", &[rect(300, 120, 980, 680)], 24),
            ("full", &[rect(0, 0, 1920, 1080)], 16),
        ];
        for (name, changed, iterations) in cases {
            let mut stale = Damage::default();
            pixels.remember(&mut stale, size, changed);
            let total: i32 = stale
                .as_slice()
                .iter()
                .map(|r| r.size.w * r.size.h * 4)
                .sum();
            for r in changed {
                for y in r.loc.y..r.loc.y + r.size.h {
                    let offset = (y * size.0 + r.loc.x) as usize * 4;
                    source[offset..offset + r.size.w as usize * 4].fill(name.as_bytes()[0]);
                }
            }
            let count = if cfg!(debug_assertions) {
                2
            } else {
                iterations
            };
            let start = cpu();
            for _ in 0..count {
                std::hint::black_box(&mut pixels)
                    .upload(std::hint::black_box(&source), size, &stale)
                    .unwrap();
            }
            let elapsed = (cpu() - start).as_nanos() / count as u128;
            let mut actual = vec![0; source.len()];
            pixels.file.read_exact_at(&mut actual, 0).unwrap();
            assert!(actual == source, "nested buffer mismatch for {name}");
            println!("headless upload {name} bytes={total} thread_ns={elapsed}");
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn sealed_upload_preserves_neighbors_and_clips_accumulated_damage() {
        let mut pixels = HostPixels::shared(256).unwrap();
        assert!(pixels.file.set_len(0).is_err());
        assert!(pixels.file.set_len(512).is_err());
        let size = (8, 8);
        let mut expected = [1; 256];
        pixels.upload(&expected, size, &Damage::full(size)).unwrap();
        let mut stale = Damage::default();
        for (x, y) in [(-1, 3), (7, 3), (2, 7), (15, 15)] {
            pixels.remember(
                &mut stale,
                size,
                &[Rectangle::new((x, y).into(), (2, 2).into())],
            );
        }
        assert!(pixels.upload(&[7; 255], size, &stale).is_err());
        assert!(pixels.upload(&[7; 257], size, &stale).is_err());
        let mut actual = [0; 256];
        pixels.file.read_exact_at(&mut actual, 0).unwrap();
        assert_eq!(actual, expected);
        pixels.upload(&[9; 256], size, &stale).unwrap();
        for row in [3, 4] {
            expected[row * 32..row * 32 + 4].fill(9);
            expected[row * 32 + 28..row * 32 + 32].fill(9);
        }
        expected[232..240].fill(9);
        pixels.file.read_exact_at(&mut actual, 0).unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn nested_buffer_updates_include_rows_missed_while_busy() {
        let size = (8, 8);
        let file = tempfile::tempfile().unwrap();
        let mut bytes = [1; 256];
        let mut rows = Damage::full(size);
        let small = |y| Rectangle::new((1, y).into(), (2, 1).into());
        remember_rows(&mut rows, size, &[small(5)]);
        write_damage(&file, &bytes, size, &rows).unwrap();
        let mut actual = [0; 256];
        file.read_exact_at(&mut actual, 0).unwrap();
        assert_eq!(bytes, actual);
        bytes[36..44].fill(2);
        bytes[196..204].fill(3);
        let mut rows = Damage::default();
        remember_rows(&mut rows, size, &[small(1)]);
        remember_rows(
            &mut rows,
            size,
            &[small(6), Rectangle::new((5, 1).into(), (2, 1).into())],
        );
        assert_eq!(rows.as_slice().len(), 2);
        // Deliberately poison the source gap. Copying the bounding box would corrupt row 3.
        let mut source = bytes;
        source[96..128].fill(9);
        write_damage(&file, &source, size, &rows).unwrap();
        file.read_exact_at(&mut actual, 0).unwrap();
        assert_eq!(bytes, actual);
        let mut rows = Damage::default();
        remember_rows(&mut rows, size, &[small(3)]);
        write_damage(&file, &[4; 256], size, &rows).unwrap();
        file.read_exact_at(&mut actual, 0).unwrap();
        bytes[96..128].fill(4);
        assert_eq!(bytes, actual);
        assert!(write_damage(&file, &[0; 32], size, &rows).is_err());
    }

    #[test]
    fn distant_1080p_updates_skip_the_middle_rows_of_both_buffers() {
        let size = (1920, 1080);
        let mut stale = Damage::default();
        let top = Rectangle::new((16, 16).into(), (8, 18).into());
        let bottom = Rectangle::new((1896, 1046).into(), (8, 18).into());
        remember_rows(&mut stale, size, &[top, bottom]);
        // Repeating the frame on the other buffer must not double the writes.
        remember_rows(&mut stale, size, &[top, bottom]);
        let bytes: i32 = stale
            .as_slice()
            .iter()
            .map(|r| r.size.w * r.size.h * 4)
            .sum();
        assert_eq!(bytes, 276480);
        assert_eq!(stale.bounds().unwrap().size.h * size.0 * 4, 8048640);
    }
}

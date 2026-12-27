//! A bounded selection overlay. One immutable pixel per color, stretched by the compositor.
use anyhow::{Result, ensure};
use std::{io::Write, os::fd::AsFd};
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_region, wl_registry,
        wl_seat, wl_shm, wl_shm_pool, wl_subcompositor, wl_subsurface, wl_surface,
    },
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

type Point = (i32, i32);
type Rect = [i32; 4];
type Surface = wl_surface::WlSurface;
type Buffer = wl_buffer::WlBuffer;
type Queue = QueueHandle<Selector>;

fn bounds(a: Point, b: Point) -> Rect {
    [
        a.0.min(b.0),
        a.1.min(b.1),
        (a.0 - b.0).abs(),
        (a.1 - b.1).abs(),
    ]
}
fn cutout((ox, oy): Point, (w, h): Point, [left, top, width, height]: Rect) -> [Rect; 8] {
    let x = (left - ox).clamp(0, w);
    let y = (top - oy).clamp(0, h);
    let r = (left + width - ox).clamp(0, w);
    let b = (top + height - oy).clamp(0, h);
    if x == r || y == b {
        let mut dark = [[0; 4]; 8];
        dark[0] = [0, 0, w, h];
        return dark;
    }
    let dx = (r - x).min(2);
    let dy = (b - y).min(2);
    [
        [0, 0, w, y],
        [0, b, w, h - b],
        [0, y, x, b - y],
        [r, y, w - r, b - y],
        [x, y, r - x, dy],
        [x, b - dy, r - x, dy],
        [x, y, dx, b - y],
        [r - dx, y, dx, b - y],
    ]
}

struct Piece {
    surface: Surface,
    sub: wl_subsurface::WlSubsurface,
    port: wp_viewport::WpViewport,
    last: Rect,
}

struct Overlay {
    name: u32,
    origin: Point,
    size: Point,
    surface: Surface,
    layer: ZwlrLayerSurfaceV1,
    port: wp_viewport::WpViewport,
    pieces: Vec<Piece>,
}

struct Selector {
    overlays: Vec<Overlay>,
    colors: [Buffer; 3],
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    at: Option<usize>,
    start: Option<Point>,
    end: Point,
    done: bool,
    answer: Option<Rect>,
}

impl Selector {
    fn update(&mut self) {
        let area = bounds(self.start.unwrap_or(self.end), self.end);
        for o in &mut self.overlays {
            let (w, h) = o.size;
            if w < 1 || h < 1 {
                continue;
            }
            let mut changed = false;
            for (i, (p, rect)) in o
                .pieces
                .iter_mut()
                .zip(cutout(o.origin, o.size, area))
                .enumerate()
            {
                if rect == p.last {
                    continue;
                }
                changed = true;
                p.last = rect;
                let [x, y, width, height] = rect;
                if width > 0 && height > 0 {
                    p.sub.set_position(x, y);
                    p.port.set_destination(width, height);
                    p.surface
                        .attach(Some(&self.colors[if i < 4 { 1 } else { 2 }]), 0, 0);
                    p.surface.damage(0, 0, width, height);
                } else {
                    p.surface.attach(None, 0, 0);
                }
                p.surface.commit();
            }
            if changed {
                o.surface.commit();
            }
        }
    }
    fn motion(&mut self, x: f64, y: f64) {
        if let Some(index) = self.at {
            let (ox, oy) = self.overlays[index].origin;
            self.end = (
                (ox + x.floor() as i32).max(0),
                (oy + y.floor() as i32).max(0),
            );
            if self.start.is_some() {
                self.update();
            }
        }
    }
}
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Selector {
    fn event(
        s: &mut Self,
        _: &wl_registry::WlRegistry,
        e: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &Queue,
    ) {
        if let wl_registry::Event::GlobalRemove { name } = e
            && s.overlays.iter().any(|o| o.name == name)
        {
            s.done = true;
            s.answer = None;
        }
    }
}
impl Dispatch<wl_output::WlOutput, usize> for Selector {
    fn event(
        s: &mut Self,
        _: &wl_output::WlOutput,
        e: wl_output::Event,
        i: &usize,
        _: &Connection,
        _: &Queue,
    ) {
        if let wl_output::Event::Geometry { x, y, .. } = e {
            s.overlays[*i].origin = (x, y);
        }
    }
}
impl Dispatch<ZwlrLayerSurfaceV1, usize> for Selector {
    fn event(
        s: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        e: zwlr_layer_surface_v1::Event,
        i: &usize,
        _: &Connection,
        _: &Queue,
    ) {
        match e {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                layer.ack_configure(serial);
                if width == 0 || height == 0 || width > 32768 || height > 32768 {
                    s.done = true;
                    return;
                }
                let o = &mut s.overlays[*i];
                o.size = (width as i32, height as i32);
                o.port.set_destination(o.size.0, o.size.1);
                o.surface.attach(Some(&s.colors[0]), 0, 0);
                o.surface.damage(0, 0, o.size.0, o.size.1);
                o.surface.commit();
                s.update();
            }
            zwlr_layer_surface_v1::Event::Closed => s.done = true,
            _ => (),
        }
    }
}
impl Dispatch<wl_seat::WlSeat, ()> for Selector {
    fn event(
        s: &mut Self,
        seat: &wl_seat::WlSeat,
        e: wl_seat::Event,
        _: &(),
        _: &Connection,
        q: &Queue,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(c),
        } = e
        {
            if c.contains(wl_seat::Capability::Pointer) && s.pointer.is_none() {
                s.pointer = Some(seat.get_pointer(q, ()));
            }
            if c.contains(wl_seat::Capability::Keyboard) && s.keyboard.is_none() {
                s.keyboard = Some(seat.get_keyboard(q, ()));
            }
        }
    }
}
impl Dispatch<wl_keyboard::WlKeyboard, ()> for Selector {
    fn event(
        s: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        e: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &Queue,
    ) {
        if matches!(
            e,
            wl_keyboard::Event::Key {
                key: 1,
                state: WEnum::Value(wl_keyboard::KeyState::Pressed),
                ..
            }
        ) {
            s.done = true;
            s.answer = None;
        }
    }
}
impl Dispatch<wl_pointer::WlPointer, ()> for Selector {
    fn event(
        s: &mut Self,
        _: &wl_pointer::WlPointer,
        e: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &Queue,
    ) {
        use wl_pointer::{ButtonState, Event};
        if s.done {
            return;
        }
        match e {
            Event::Enter {
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                s.at = s.overlays.iter().position(|o| o.surface == surface);
                s.motion(surface_x, surface_y);
            }
            Event::Leave { .. } if s.start.is_none() => s.at = None,
            Event::Motion {
                surface_x,
                surface_y,
                ..
            } => s.motion(surface_x, surface_y),
            Event::Button {
                button: 0x110,
                state: WEnum::Value(ButtonState::Pressed),
                ..
            } if s.at.is_some() => s.start = Some(s.end),
            Event::Button {
                button: 0x110,
                state: WEnum::Value(ButtonState::Released),
                ..
            } => {
                if let Some(start) = s.start.take() {
                    let mut rect = bounds(start, s.end);
                    let right = s
                        .overlays
                        .iter()
                        .map(|o| o.origin.0 + o.size.0)
                        .max()
                        .unwrap_or(0);
                    let bottom = s
                        .overlays
                        .iter()
                        .map(|o| o.origin.1 + o.size.1)
                        .max()
                        .unwrap_or(0);
                    rect[2] = rect[2].min(right - rect[0]);
                    rect[3] = rect[3].min(bottom - rect[1]);
                    s.answer = (rect[2] > 0 && rect[3] > 0).then_some(rect);
                    s.done = true;
                }
            }
            Event::Button { button: 0x111, .. } => s.done = true,
            _ => (),
        }
    }
}

delegate_noop!(Selector: ignore wl_compositor::WlCompositor);
delegate_noop!(Selector: ignore wl_subcompositor::WlSubcompositor);
delegate_noop!(Selector: ignore wl_subsurface::WlSubsurface);
delegate_noop!(Selector: ignore wl_shm::WlShm);
delegate_noop!(Selector: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Selector: ignore wl_buffer::WlBuffer);
delegate_noop!(Selector: ignore wl_surface::WlSurface);
delegate_noop!(Selector: ignore wl_region::WlRegion);
delegate_noop!(Selector: ignore ZwlrLayerShellV1);
delegate_noop!(Selector: ignore wp_viewporter::WpViewporter);
delegate_noop!(Selector: ignore wp_viewport::WpViewport);

pub fn select() -> Result<Option<Rect>> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Selector>(&conn)?;
    let q = &queue.handle();
    let compositor: wl_compositor::WlCompositor = globals.bind(q, 1..=4, ())?;
    let subs: wl_subcompositor::WlSubcompositor = globals.bind(q, 1..=1, ())?;
    let viewporter: wp_viewporter::WpViewporter = globals.bind(q, 1..=1, ())?;
    let layers: ZwlrLayerShellV1 = globals.bind(q, 1..=4, ())?;
    let shm: wl_shm::WlShm = globals.bind(q, 1..=1, ())?;
    let _seat: wl_seat::WlSeat = globals.bind(q, 1..=5, ())?;
    let mut file = tempfile::tempfile()?;
    for color in [0u32, 0x7009141a, 0xffffbf79] {
        file.write_all(&color.to_ne_bytes())?;
    }
    let pool = shm.create_pool(file.as_fd(), 12, q, ());
    let colors = std::array::from_fn(|i| {
        pool.create_buffer(i as i32 * 4, 1, 1, 4, wl_shm::Format::Argb8888, q, ())
    });
    pool.destroy();
    let mut s = Selector {
        overlays: vec![],
        colors,
        pointer: None,
        keyboard: None,
        at: None,
        start: None,
        end: (0, 0),
        done: false,
        answer: None,
    };
    let empty = compositor.create_region(q, ());
    for (i, g) in globals
        .contents()
        .clone_list()
        .iter()
        .filter(|g| g.interface == "wl_output")
        .take(4)
        .enumerate()
    {
        let output: wl_output::WlOutput = globals.registry().bind(g.name, g.version.min(4), q, i);
        let surface = compositor.create_surface(q, ());
        let port = viewporter.get_viewport(&surface, q, ());
        let layer = layers.get_layer_surface(
            &surface,
            Some(&output),
            Layer::Overlay,
            "picklede-selection".into(),
            q,
            i,
        );
        layer.set_size(0, 0);
        layer.set_anchor(Anchor::Left | Anchor::Right | Anchor::Top | Anchor::Bottom);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        let mut pieces = Vec::new();
        for _ in 0..8 {
            let part = compositor.create_surface(q, ());
            let sub = subs.get_subsurface(&part, &surface, q, ());
            part.set_input_region(Some(&empty));
            let port = viewporter.get_viewport(&part, q, ());
            pieces.push(Piece {
                surface: part,
                sub,
                port,
                last: [0; 4],
            });
        }
        surface.commit();
        s.overlays.push(Overlay {
            name: g.name,
            origin: (0, 0),
            size: (0, 0),
            surface,
            layer,
            port,
            pieces,
        });
    }
    ensure!(!s.overlays.is_empty(), "No active display");
    empty.destroy();
    while !s.done {
        queue.blocking_dispatch(&mut s)?;
    }
    for o in s.overlays.drain(..) {
        for p in o.pieces {
            p.sub.destroy();
            p.port.destroy();
            p.surface.destroy();
        }
        o.layer.destroy();
        o.port.destroy();
        o.surface.destroy();
    }
    // Wait for the overlay to leave the scene before asking the compositor for pixels.
    conn.roundtrip()?;
    Ok(s.answer)
}

#[test]
fn reversed_drags_span_both_outputs_without_covering_the_selection() {
    let r = bounds((181, 81), (90, 10));
    assert_eq!(r, [90, 10, 91, 71]);
    assert_eq!(cutout((0, 0), (100, 90), r)[2], [0, 10, 90, 71]);
    assert_eq!(cutout((100, 0), (100, 90), r)[3], [81, 10, 19, 71]);
    assert_eq!(cutout((200, 0), (100, 90), r)[0], [0, 0, 100, 90]);
}

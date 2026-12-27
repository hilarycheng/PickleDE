mod auth;
mod entry;
mod view;

use anyhow::{Context, Result, ensure};
use calloop::{EventLoop, channel};
use calloop_wayland_source::WaylandSource;
use entry::Entry;
use std::{collections::BTreeMap, env, os::fd::AsFd};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, delegate_noop,
    protocol::{
        wl_buffer, wl_compositor, wl_keyboard, wl_output, wl_registry, wl_seat, wl_shm,
        wl_shm_pool, wl_surface,
    },
};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1 as manager, ext_session_lock_surface_v1 as role,
    ext_session_lock_v1 as lock,
};

struct Output {
    output: wl_output::WlOutput,
    layer: Option<Layer>,
}

struct Layer {
    surface: wl_surface::WlSurface,
    role: role::ExtSessionLockSurfaceV1,
    size: Option<(i32, i32)>,
    current: Option<wl_buffer::WlBuffer>,
    painted: Option<view::Status>,
}

impl Drop for Layer {
    fn drop(&mut self) {
        self.role.destroy();
        self.surface.destroy();
        if let Some(buffer) = self.current.take() {
            buffer.destroy();
        }
    }
}

impl Layer {
    fn update(
        &mut self,
        queue: &QueueHandle<Locker>,
        shm: &wl_shm::WlShm,
        color: [u8; 3],
        status: view::Status,
    ) -> Result<()> {
        let Some((width, height)) = self.size else {
            return Ok(());
        };
        if self.painted == Some(status) {
            return Ok(());
        }
        let frame = view::render(width, height, color, status)?;
        let pool = shm.create_pool(frame.file.as_fd(), frame.bytes, queue, ());
        let buffer = pool.create_buffer(
            0,
            width,
            height,
            frame.stride,
            wl_shm::Format::Xrgb8888,
            queue,
            (),
        );
        pool.destroy();
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage(0, 0, width, height);
        self.surface.commit();
        if let Some(previous) = self.current.replace(buffer) {
            previous.destroy();
        }
        self.painted = Some(status);
        Ok(())
    }
}

#[derive(Default)]
struct Locker {
    manager: Option<manager::ExtSessionLockManagerV1>,
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    seat: Option<(u32, wl_seat::WlSeat)>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    outputs: BTreeMap<u32, Output>,
    confirmed: bool,
    finished: bool,
    entry: Entry,
    results: Option<channel::Sender<Option<auth::Verified>>>,
    verified: Option<auth::Verified>,
}

impl Locker {
    fn release_keyboard(&mut self) {
        self.entry.clear();
        if let Some(keyboard) = self.keyboard.take()
            && keyboard.version() >= 3
        {
            keyboard.release();
        }
    }

    fn render(
        &mut self,
        q: &QueueHandle<Self>,
        lock: &lock::ExtSessionLockV1,
        color: [u8; 3],
    ) -> Result<()> {
        let compositor = self.compositor.as_ref().context("missing compositor")?;
        let shm = self.shm.as_ref().context("missing shared memory")?;
        for (&name, out) in &mut self.outputs {
            let layer = out.layer.get_or_insert_with(|| {
                let surface = compositor.create_surface(q, ());
                let role = lock.get_lock_surface(&surface, &out.output, q, name);
                Layer {
                    role,
                    surface,
                    size: None,
                    current: None,
                    painted: None,
                }
            });
            layer.update(q, shm, color, self.entry.status)?;
        }
        Ok(())
    }
}

delegate_noop!(Locker: ignore wl_output::WlOutput);
delegate_noop!(Locker: ignore wl_compositor::WlCompositor);
delegate_noop!(Locker: ignore wl_surface::WlSurface);
delegate_noop!(Locker: ignore wl_shm::WlShm);
delegate_noop!(Locker: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Locker: ignore wl_buffer::WlBuffer);
delegate_noop!(Locker: ignore manager::ExtSessionLockManagerV1);

impl Dispatch<wl_registry::WlRegistry, ()> for Locker {
    fn event(
        s: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        q: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => match interface.as_str() {
                "wl_compositor" => s.compositor = Some(registry.bind(name, version.min(5), q, ())),
                "wl_shm" => s.shm = Some(registry.bind(name, 1, q, ())),
                "wl_output" => {
                    s.outputs.insert(
                        name,
                        Output {
                            output: registry.bind(name, version.min(4), q, ()),
                            layer: None,
                        },
                    );
                }
                "wl_seat" if s.seat.is_none() => {
                    s.seat = Some((name, registry.bind(name, version.min(7), q, ())))
                }
                "ext_session_lock_manager_v1" => s.manager = Some(registry.bind(name, 1, q, ())),
                _ => (),
            },
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(output) = s.outputs.remove(&name) {
                    drop(output.layer);
                    if output.output.version() >= 3 {
                        output.output.release();
                    }
                }
                if s.seat.as_ref().is_some_and(|(n, _)| *n == name) {
                    s.release_keyboard();
                    if let Some((_, seat)) = s.seat.take()
                        && seat.version() >= 5
                    {
                        seat.release();
                    }
                }
            }
            _ => (),
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for Locker {
    fn event(
        s: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        q: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities { capabilities } = event {
            if capabilities
                .into_result()
                .is_ok_and(|caps| caps.contains(wl_seat::Capability::Keyboard))
            {
                s.keyboard.get_or_insert_with(|| seat.get_keyboard(q, ()));
            } else {
                s.release_keyboard();
            }
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Locker {
    fn event(
        s: &mut Self,
        keyboard: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if s.keyboard.as_ref() != Some(keyboard) {
            return;
        }
        if let Some(input) = s.entry.event(event, s.confirmed)
            && let Some(tx) = s.results.clone()
        {
            // PAM can block for a policy delay. Ignore keystrokes during that attempt,
            // but continue servicing Wayland, including output changes.
            let worker = std::thread::Builder::new().spawn(move || {
                let _ = tx.send(auth::authenticate(input));
            });
            if worker.is_err() {
                s.entry.failed();
            }
        }
    }
}

impl Dispatch<lock::ExtSessionLockV1, ()> for Locker {
    fn event(
        s: &mut Self,
        _: &lock::ExtSessionLockV1,
        event: lock::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            lock::Event::Locked => s.confirmed = true,
            lock::Event::Finished => s.finished = true,
            _ => (),
        }
    }
}

impl Dispatch<role::ExtSessionLockSurfaceV1, u32> for Locker {
    fn event(
        s: &mut Self,
        surface: &role::ExtSessionLockSurfaceV1,
        event: role::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let role::Event::Configure {
            serial,
            width,
            height,
        } = event
            && let Some(layer) = s.outputs.get_mut(name).and_then(|out| out.layer.as_mut())
        {
            surface.ack_configure(serial);
            layer.size = Some((width as i32, height as i32));
            layer.painted = None;
        }
    }
}

fn color(args: &[String]) -> Result<[u8; 3]> {
    let value = match args {
        [] => return Ok([28, 26, 25]),
        [flag, value] if matches!(flag.as_str(), "-c" | "--color") => value,
        [arg] if arg.starts_with("--color=") => &arg[8..],
        _ => anyhow::bail!("usage: picklede-lock [-c rrggbb]"),
    };
    let value = value.strip_prefix('#').unwrap_or(value);
    ensure!(
        value.len() == 6 && value.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid RGB color"
    );
    let [_, r, g, b] = u32::from_str_radix(value, 16)?.to_be_bytes();
    Ok([r, g, b])
}

fn main() -> Result<()> {
    // Disable keycode tracing before constructing the Wayland connection or starting threads.
    unsafe {
        env::remove_var("WAYLAND_DEBUG");
    }
    let color = color(&env::args().skip(1).collect::<Vec<_>>())?;
    let connection = Connection::connect_to_env()?;
    let mut queue = connection.new_event_queue::<Locker>();
    let q = queue.handle();
    connection.display().get_registry(&q, ());
    let (sender, receiver) = channel::channel();
    let mut state = Locker {
        results: Some(sender),
        ..Locker::default()
    };
    queue.roundtrip(&mut state)?;
    let manager = state.manager.take().context("no session lock permission")?;
    let lock = manager.lock(&q, ());
    manager.destroy();
    connection.flush()?;
    // A failure after requesting the lock must leave the compositor locked.
    ensure!(
        unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } == 0,
        "cannot protect lock memory"
    );
    let mut events = EventLoop::<Locker>::try_new()?;
    WaylandSource::new(connection.clone(), queue).insert(events.handle())?;
    events
        .handle()
        .insert_source(receiver, |event, _, state| match event {
            channel::Event::Msg(Some(verified)) if state.confirmed && !state.finished => {
                state.verified = Some(verified)
            }
            _ => state.entry.failed(),
        })
        .map_err(|error| error.error)?;
    loop {
        ensure!(!state.finished, "session lock ended by compositor");
        if state.confirmed && state.verified.take().is_some() {
            lock.unlock_and_destroy();
            connection.roundtrip()?;
            return Ok(());
        }
        let timeout = state.entry.timeout();
        state.render(&q, &lock, color)?;
        events.dispatch(timeout, &mut state)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lock_color_is_opaque() {
        assert_eq!(color(&["-c".into(), "050a11".into()]).unwrap(), [5, 10, 17]);
        assert_eq!(color(&["--color=#F6F1E9".into()]).unwrap(), [246, 241, 233]);
        assert!(color(&["--color".into(), "00000000".into()]).is_err());
        assert!(color(&["--color".into(), "πππ".into()]).is_err());
    }
}

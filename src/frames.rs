//! Pace frame callbacks at the advertised output rate. Input and commits stay event-driven.
use crate::ServerState;
use calloop::{
    LoopHandle,
    timer::{TimeoutAction, Timer},
};
use smithay::{
    reexports::wayland_server::{Display, Resource, protocol::wl_surface::WlSurface},
    wayland::compositor::{SurfaceAttributes, with_states},
};
use std::time::{Duration, Instant};

pub const REFRESH_MHZ: i32 = 60_000;
const INTERVAL: Duration = Duration::from_nanos(1_000_000_000_000 / REFRESH_MHZ as u64);

pub struct FrameClock {
    handle: LoopHandle<'static, (Display<ServerState>, ServerState)>,
    next: Instant,
    armed: bool,
    pub visible: Vec<WlSurface>,
    pub cursor: Option<WlSurface>,
}

impl FrameClock {
    pub fn new(handle: LoopHandle<'static, (Display<ServerState>, ServerState)>) -> Self {
        Self {
            handle,
            next: Instant::now(),
            armed: false,
            visible: Vec::new(),
            cursor: None,
        }
    }

    pub fn submit(&mut self, started: Instant) {
        if self.armed || (self.visible.is_empty() && self.cursor.is_none()) {
            return;
        }
        if Instant::now() >= self.next {
            self.deliver(started);
            return;
        }
        // One timer serves all waiting clients. Idle desktops have no frame timer.
        let timer = Timer::from_deadline(self.next);
        self.armed = self
            .handle
            .insert_source(timer, |_, _, (display, state)| {
                if let Some(clock) = &mut state.frames {
                    clock.armed = false;
                    clock.deliver(state.started);
                    if let Err(e) = display.flush_clients() {
                        eprintln!("frame callbacks: {e}");
                    }
                }
                TimeoutAction::Drop
            })
            .is_ok();
        if !self.armed {
            self.deliver(started);
        }
    }

    fn deliver(&mut self, started: Instant) {
        let now = Instant::now();
        let timestamp = now.duration_since(started).as_millis() as u32;
        for surface in self
            .visible
            .drain(..)
            .chain(self.cursor.take())
            .filter(Resource::is_alive)
        {
            with_states(&surface, |states| {
                for callback in states
                    .cached_state
                    .get::<SurfaceAttributes>()
                    .current()
                    .frame_callbacks
                    .drain(..)
                {
                    callback.done(timestamp);
                }
            });
            self.next = now + INTERVAL;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientState, tests::roundtrip, xdg_client::XdgClient};
    use std::{os::unix::net::UnixStream, sync::Arc};

    #[test]
    fn pending_callbacks_follow_visibility_across_workspace_changes() {
        let mut display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let (server, connection) = UnixStream::pair().unwrap();
        display
            .handle()
            .insert_client(server, Arc::new(ClientState::default()))
            .unwrap();
        let mut client =
            XdgClient::new(wayland_client::Connection::from_socket(connection).unwrap());
        client.discover_globals();
        roundtrip(&mut client, &mut display, &mut state);
        let surface = client.create_surface();
        let (xdg, _role) = client.create_toplevel(&surface);
        surface.commit();
        roundtrip(&mut client, &mut display, &mut state);
        xdg.ack_configure(client.configure_serials()[0]);
        let buffer = client.create_buffer();
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, 1, 1);
        client.request_frame(&surface);
        surface.commit();

        // Hold a scheduled tick until each transition is complete, independent of scheduler delays.
        let events = calloop::EventLoop::try_new().unwrap();
        let mut clock = FrameClock::new(events.handle());
        clock.armed = true;
        state.frames = Some(clock);
        let mut checked = false;
        client.roundtrip(|| {
            display.dispatch_clients(&mut state).unwrap();
            state.render_if_needed().unwrap();
            if !checked {
                assert_eq!(state.frames.as_ref().unwrap().visible.len(), 1);
                state.command("workspace 2").unwrap();
                state.render_if_needed().unwrap();
                let clock = state.frames.as_mut().unwrap();
                assert!(clock.visible.is_empty());
                clock.deliver(state.started);
                state.command("workspace 1").unwrap();
                state.render_if_needed().unwrap();
                let clock = state.frames.as_mut().unwrap();
                assert_eq!(clock.visible.len(), 1);
                clock.deliver(state.started);
                assert!(clock.visible.is_empty());
                checked = true;
            }
            display.flush_clients().unwrap();
        });
        assert!(checked);
        assert_eq!(client.frames(), 1);
    }
}

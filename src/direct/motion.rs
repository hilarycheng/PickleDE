//! Direct seats have native, unclipped libinput deltas. Never synthesize these
//! from a parent compositor's absolute coordinates or advertise them there.
use crate::ServerState;
use smithay::{
    delegate_pointer_constraints, delegate_relative_pointer,
    input::pointer::{PointerHandle, RelativeMotionEvent},
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Point},
    wayland::{
        pointer_constraints::{
            PointerConstraint, PointerConstraintsHandler, PointerConstraintsState,
            with_pointer_constraint,
        },
        relative_pointer::RelativePointerManagerState,
    },
};

type Position = Point<f64, Logical>;

#[derive(Default)]
pub(crate) struct Motion {
    // Reuse the hit test from pointer_motion, including the subsurface offset.
    focus: Option<(WlSurface, Position)>,
    requested: bool,
}

#[derive(PartialEq)]
enum Constraint {
    Lock,
    Confine,
    PendingFocus,
}

impl ServerState {
    pub(super) fn enable_direct_motion(&mut self) {
        RelativePointerManagerState::new::<Self>(&self.handle);
        PointerConstraintsState::new::<Self>(&self.handle);
        self.direct_motion = Some(Motion::default());
    }

    // Ordinary desktop motion needs no constraint lookups between focus changes.
    pub(crate) fn track_motion_focus(&mut self, focus: Option<&(WlSurface, Position)>) {
        let Some(motion) = &mut self.direct_motion else {
            return;
        };
        if motion.focus.as_ref() != focus {
            motion.focus = focus.cloned();
            motion.requested = focus.is_some_and(|(surface, _)| {
                with_pointer_constraint(surface, &self.pointer, |c| c.is_some())
            });
        }
    }

    // Smithay deactivates a constraint on pointer leave. The keyboard can
    // switch to another window while the pointer remains over the old one.
    fn constraint(&self, physical_motion: bool) -> Option<Constraint> {
        let motion = self.direct_motion.as_ref().filter(|m| m.requested)?;
        let (surface, origin) = motion.focus.as_ref()?;
        if !surface.is_alive() || self.pointer.current_focus().as_ref() != Some(surface) {
            return None;
        }
        let eligible = !self.shell.locked
            && !self.shell.blank
            && !self.pointer_outside
            && self.direct.as_ref().is_none_or(|d| !d.paused)
            && self.keyboard.current_focus().is_some_and(|keyboard| {
                keyboard == *surface || self.mapped_root(surface).as_ref() == Some(&keyboard)
            });
        let local = (self.pointer.current_location() - *origin).to_i32_floor();
        with_pointer_constraint(surface, &self.pointer, |constraint| {
            let constraint = constraint?;
            // libinput can deliver a workspace shortcut and more mouse
            // events in one dispatch, before the new hit targets exist.
            if physical_motion && self.repaint && !eligible && constraint.is_active() {
                return Some(Constraint::PendingFocus);
            }
            if !eligible || constraint.region().is_some_and(|r| !r.contains(local)) {
                if constraint.is_active() {
                    constraint.deactivate();
                }
                return None;
            }
            if !constraint.is_active() {
                constraint.activate();
            }
            Some(match &*constraint {
                PointerConstraint::Locked(_) => Constraint::Lock,
                PointerConstraint::Confined(_) => Constraint::Confine,
            })
        })
    }

    pub(crate) fn refresh_constraints(&self) -> bool {
        self.constraint(false) == Some(Constraint::Lock)
    }

    pub(super) fn direct_move(
        &mut self,
        mut location: Position,
        time: u32,
        relative: Option<RelativeMotionEvent>,
    ) {
        self.activity();
        self.pointer_outside = false;
        let pointer = self.pointer.clone();
        let focus = self.direct_motion.as_ref().and_then(|m| m.focus.as_ref());
        let mode = self.constraint(true);
        if mode == Some(Constraint::PendingFocus) {
            return;
        }
        let relative = relative.filter(|_| !self.shell.locked);
        if let Some(event) = relative.as_ref() {
            pointer.relative_motion(self, focus.cloned(), event);
        }
        if mode == Some(Constraint::Confine)
            && let Some((surface, origin)) =
                self.direct_motion.as_ref().and_then(|m| m.focus.as_ref())
        {
            location = confine(pointer.current_location(), location, |point| {
                // Smithay holds the surface mutex in with_pointer_constraint.
                // Complete the hit test outside that callback.
                self.surface_under(point)
                    .as_ref()
                    .is_some_and(|(s, _)| s == surface)
                    && with_pointer_constraint(surface, &pointer, |constraint| {
                        constraint.is_some_and(|c| {
                            c.region()
                                .is_none_or(|r| r.contains((point - *origin).to_i32_floor()))
                        })
                    })
            });
        }
        if mode == Some(Constraint::Lock) || location == pointer.current_location() {
            if relative.is_some() {
                pointer.frame(self);
            }
            return;
        }
        self.pointer_motion(location, time);
        if let Some(direct) = &mut self.direct {
            direct.scanout = true;
        }
    }
}

impl PointerConstraintsHandler for ServerState {
    fn new_constraint(&mut self, surface: &WlSurface, _: &PointerHandle<Self>) {
        if let Some(motion) = &mut self.direct_motion
            && motion.focus.as_ref().is_some_and(|(s, _)| s == surface)
        {
            motion.requested = true;
            self.refresh_constraints();
        }
    }

    fn cursor_position_hint(
        &mut self,
        surface: &WlSurface,
        pointer: &PointerHandle<Self>,
        local: Position,
    ) {
        let Some((focused, origin)) = self.direct_motion.as_ref().and_then(|m| m.focus.as_ref())
        else {
            return;
        };
        if surface != focused || !self.refresh_constraints() {
            return;
        }
        let location = *origin + local;
        if self
            .surface_under(location)
            .as_ref()
            .is_some_and(|(s, _)| s == surface)
            && with_pointer_constraint(surface, pointer, |constraint| {
                constraint
                    .is_some_and(|c| c.region().is_none_or(|r| r.contains(local.to_i32_floor())))
            })
        {
            // Set the starting position for unlock without sending synthetic movement.
            pointer.set_location(location);
        }
    }
}

delegate_pointer_constraints!(ServerState);
delegate_relative_pointer!(ServerState);

// Slide along an edge instead of losing the other component of a diagonal
// move. Only search near a boundary, to wl_fixed precision.
fn confine(mut from: Position, to: Position, inside: impl Fn(Position) -> bool) -> Position {
    if inside(to) {
        return to;
    }
    for horizontal in [true, false] {
        let mut end = from;
        if horizontal {
            end.x = to.x;
        } else {
            end.y = to.y;
        }
        if end == from {
            continue;
        }
        if inside(end) {
            from = end;
            continue;
        }
        while (end.x - from.x).abs().max((end.y - from.y).abs()) > 1.0 / 256.0 {
            let mid = (from + end).downscale(2.);
            if inside(mid) {
                from = mid;
            } else {
                end = mid;
            }
        }
    }
    from
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ClientState,
        tests::roundtrip,
        xdg_client::{InputEvent, XdgClient},
    };
    use smithay::{backend::input::ButtonState, reexports::wayland_server::Display};
    use std::{os::unix::net::UnixStream, sync::Arc};
    use wayland_client::{
        Connection, Dispatch, EventQueue, QueueHandle, delegate_noop,
        protocol::{
            wl_compositor::WlCompositor, wl_pointer::WlPointer, wl_region::WlRegion, wl_registry,
            wl_seat::WlSeat, wl_surface,
        },
    };
    use wayland_protocols::wp::{
        pointer_constraints::zv1::client::{
            zwp_confined_pointer_v1 as confined, zwp_locked_pointer_v1 as locked,
            zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1},
        },
        relative_pointer::zv1::client::{
            zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
            zwp_relative_pointer_v1 as relative,
        },
    };

    #[derive(Default)]
    struct Observer {
        compositor: Option<WlCompositor>,
        pointer: Option<WlPointer>,
        manager: Option<ZwpRelativePointerManagerV1>,
        constraints: Option<ZwpPointerConstraintsV1>,
        events: Vec<&'static str>,
        deltas: Vec<(u64, f64, f64, f64, f64)>,
    }

    impl Dispatch<wl_registry::WlRegistry, ()> for Observer {
        fn event(
            state: &mut Self,
            registry: &wl_registry::WlRegistry,
            event: wl_registry::Event,
            _: &(),
            _: &Connection,
            q: &QueueHandle<Self>,
        ) {
            let wl_registry::Event::Global {
                name, interface, ..
            } = event
            else {
                return;
            };
            match interface.as_str() {
                "wl_seat" => {
                    let seat: WlSeat = registry.bind(name, 1, q, ());
                    state.pointer = Some(seat.get_pointer(q, ()));
                }
                "wl_compositor" => state.compositor = Some(registry.bind(name, 1, q, ())),
                "zwp_relative_pointer_manager_v1" => {
                    state.manager = Some(registry.bind(name, 1, q, ()))
                }
                "zwp_pointer_constraints_v1" => {
                    state.constraints = Some(registry.bind(name, 1, q, ()))
                }
                _ => {}
            }
        }
    }
    delegate_noop!(Observer: ignore WlSeat);
    delegate_noop!(Observer: ignore WlPointer);
    delegate_noop!(Observer: ignore WlCompositor);
    delegate_noop!(Observer: ignore WlRegion);
    delegate_noop!(Observer: ignore ZwpRelativePointerManagerV1);
    delegate_noop!(Observer: ignore ZwpPointerConstraintsV1);

    impl Dispatch<relative::ZwpRelativePointerV1, ()> for Observer {
        fn event(
            state: &mut Self,
            _: &relative::ZwpRelativePointerV1,
            event: relative::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let relative::Event::RelativeMotion {
                utime_hi,
                utime_lo,
                dx,
                dy,
                dx_unaccel,
                dy_unaccel,
            } = event
            {
                state.deltas.push((
                    (u64::from(utime_hi) << 32) | u64::from(utime_lo),
                    dx,
                    dy,
                    dx_unaccel,
                    dy_unaccel,
                ));
            }
        }
    }

    impl Dispatch<locked::ZwpLockedPointerV1, ()> for Observer {
        fn event(
            state: &mut Self,
            _: &locked::ZwpLockedPointerV1,
            event: locked::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            state.events.push(match event {
                locked::Event::Locked => "locked",
                locked::Event::Unlocked => "unlocked",
                _ => unreachable!(),
            });
        }
    }

    impl Dispatch<confined::ZwpConfinedPointerV1, ()> for Observer {
        fn event(
            state: &mut Self,
            _: &confined::ZwpConfinedPointerV1,
            event: confined::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            state.events.push(match event {
                confined::Event::Confined => "confined",
                confined::Event::Unconfined => "unconfined",
                _ => unreachable!(),
            });
        }
    }

    struct Fixture {
        display: Display<ServerState>,
        state: ServerState,
        client: XdgClient,
        queue: EventQueue<Observer>,
        observer: Observer,
        surface: wl_surface::WlSurface,
        origin: Position,
    }

    impl Fixture {
        fn new() -> Self {
            let mut display = Display::new().unwrap();
            let mut state = ServerState::new(&display.handle()).unwrap();
            state.config.effects.outer_gap = 12;
            state.desktop.current_mut().effects = state.config.effects;
            let (server, client) = UnixStream::pair().unwrap();
            display
                .handle()
                .insert_client(server, Arc::new(ClientState::default()))
                .unwrap();
            let connection = Connection::from_socket(client).unwrap();
            let mut queue = connection.new_event_queue();
            let mut observer = Observer::default();
            let q = queue.handle();
            connection.display().get_registry(&q, ());
            let mut client = XdgClient::new(connection);
            client.discover_globals();
            roundtrip(&mut client, &mut display, &mut state);
            queue.dispatch_pending(&mut observer).unwrap();
            assert!(observer.manager.is_none() && observer.constraints.is_none());
            state.enable_direct_motion();
            for _ in 0..2 {
                roundtrip(&mut client, &mut display, &mut state);
                queue.dispatch_pending(&mut observer).unwrap();
            }
            observer.manager.as_ref().unwrap().get_relative_pointer(
                observer.pointer.as_ref().unwrap(),
                &q,
                (),
            );
            let surface = client.create_surface();
            let (shell, _role) = client.create_toplevel(&surface);
            surface.commit();
            roundtrip(&mut client, &mut display, &mut state);
            shell.ack_configure(client.configure_serials()[0]);
            let buffer = client.create_solid_buffer((96, 80), 0xff123456);
            surface.attach(Some(&buffer), 0, 0);
            surface.commit();
            roundtrip(&mut client, &mut display, &mut state);
            state.command("focus window 1").unwrap();
            state.render_if_needed().unwrap();
            let origin = state.shell.views[0].origin.to_f64();
            assert_ne!(origin, Position::default());
            state.direct_move(origin + Position::from((20., 20.)), 1, None);
            roundtrip(&mut client, &mut display, &mut state);
            assert!(
                client
                    .take_input_events()
                    .contains(&InputEvent::PointerEnter(surface.clone(), 20., 20.))
            );
            Self {
                display,
                state,
                client,
                queue,
                observer,
                surface,
                origin,
            }
        }

        fn pump(&mut self) -> Vec<InputEvent> {
            roundtrip(&mut self.client, &mut self.display, &mut self.state);
            self.queue.dispatch_pending(&mut self.observer).unwrap();
            self.client.take_input_events()
        }

        fn move_mouse(&mut self, dx: f64, dy: f64) {
            let delta = Position::from((dx, dy));
            self.state.direct_move(
                self.state.pointer.current_location() + delta,
                20,
                Some(RelativeMotionEvent {
                    delta,
                    delta_unaccel: (3.5, -1.75).into(),
                    utime: 0x1_0000_0005,
                }),
            );
        }

        fn lock(&self) -> locked::ZwpLockedPointerV1 {
            self.observer.constraints.as_ref().unwrap().lock_pointer(
                &self.surface,
                self.observer.pointer.as_ref().unwrap(),
                None,
                Lifetime::Persistent,
                &self.queue.handle(),
                (),
            )
        }

        fn region(&self, x: i32, y: i32) -> WlRegion {
            let region = self
                .observer
                .compositor
                .as_ref()
                .unwrap()
                .create_region(&self.queue.handle(), ());
            region.add(x, y, 10, 10);
            region
        }
    }

    #[test]
    fn lock_preserves_unclipped_motion_buttons_and_committed_hint() {
        let mut f = Fixture::new();
        let lock = f.lock();
        f.pump();
        assert_eq!(f.observer.events, ["locked"]);
        f.state.pointer_button(0x110, ButtonState::Pressed, 2);
        f.move_mouse(1500.25, -110.5);
        f.state.direct_move((200., 90.).into(), 21, None);
        f.state.pointer_button(0x110, ButtonState::Released, 22);
        f.state.refresh_input_focus(true);
        assert_eq!(
            f.state.pointer.current_location(),
            f.origin + Position::from((20., 20.))
        );
        let events = f.pump();
        assert_eq!(events.len(), 2, "{events:?}");
        assert!(
            events
                .iter()
                .all(|e| matches!(e, InputEvent::Button(0x110, _)))
        );
        assert_eq!(
            f.observer.deltas,
            [(0x1_0000_0005, 1500.25, -110.5, 3.5, -1.75)]
        );
        lock.set_cursor_position_hint(12., 24.);
        f.surface.commit();
        assert!(f.pump().is_empty());
        lock.set_cursor_position_hint(300., 500.);
        f.surface.commit();
        assert!(f.pump().is_empty());
        lock.destroy();
        f.pump();
        f.move_mouse(2., 3.);
        assert_eq!(f.pump(), [InputEvent::Motion(14., 27.)]);
        assert_eq!(f.observer.deltas.len(), 2);
    }

    #[test]
    fn fullscreen_unlock_uses_the_new_surface_origin() {
        let mut f = Fixture::new();
        let lock = f.lock();
        f.pump();
        f.state.command("fullscreen").unwrap();
        assert!(!f.pump().iter().any(|e| matches!(e, InputEvent::Motion(..))));
        assert_eq!(f.client.latest_size(), crate::output_size());
        assert_eq!(f.state.shell.views[0].origin, (0, 0).into());
        lock.set_cursor_position_hint(41., 33.);
        f.surface.commit();
        lock.destroy();
        f.pump();
        f.move_mouse(1., 2.);
        assert_eq!(f.pump(), [InputEvent::Motion(42., 35.)]);
        f.state.command("fullscreen").unwrap();
        f.pump();
        f.move_mouse(0., 1.);
        assert_eq!(
            f.pump(),
            [InputEvent::Motion(42. - f.origin.x, 36. - f.origin.y)]
        );
    }

    #[test]
    fn nt04_notification_preserves_pointer_lock_and_relative_motion() {
        let mut f = Fixture::new();
        let _lock = f.lock();
        f.pump();
        assert_eq!(f.observer.events, ["locked"]);
        let _notice =
            crate::input_tests::boundaries::notice(&mut f.client, &mut f.display, &mut f.state);
        f.move_mouse(5., 3.);
        f.pump();
        assert_eq!(f.observer.events, ["locked"]);
        assert_eq!(f.observer.deltas.len(), 1);
    }

    #[test]
    fn persistent_lock_ends_on_workspace_leave_and_screen_lock() {
        let mut f = Fixture::new();
        let _lock = f.lock();
        f.pump();
        f.state.command("workspace 2").unwrap();
        // The shortcut and mouse events can share a libinput batch.
        f.move_mouse(5., 3.);
        f.move_mouse(-2., 1.);
        f.pump();
        assert_eq!(f.observer.events, ["locked", "unlocked"]);
        f.move_mouse(1., 2.);
        f.pump();
        assert!(f.observer.deltas.is_empty());
        f.state.command("workspace 1").unwrap();
        f.pump();
        assert_eq!(f.observer.events, ["locked", "unlocked", "locked"]);
        f.state.isolate();
        f.move_mouse(10., 5.);
        f.pump();
        assert_eq!(
            f.observer.events,
            ["locked", "unlocked", "locked", "unlocked"]
        );
        assert!(f.observer.deltas.is_empty());
    }

    #[test]
    fn one_shot_waits_for_keyboard_focus_and_does_not_reactivate() {
        let mut f = Fixture::new();
        f.state.reset_lock_keyboard();
        let _lock = f.observer.constraints.as_ref().unwrap().lock_pointer(
            &f.surface,
            f.observer.pointer.as_ref().unwrap(),
            None,
            Lifetime::Oneshot,
            &f.queue.handle(),
            (),
        );
        f.pump();
        assert!(f.observer.events.is_empty());
        f.state.focus_window();
        f.pump();
        assert_eq!(f.observer.events, ["locked"]);
        f.state.reset_lock_keyboard();
        f.state.refresh_input_focus(false);
        f.pump();
        assert_eq!(f.observer.events, ["locked", "unlocked"]);
        f.state.focus_window();
        f.pump();
        f.move_mouse(4., 3.);
        assert_eq!(f.pump(), [InputEvent::Motion(24., 23.)]);
        assert_eq!(f.observer.events, ["locked", "unlocked"]);
    }

    #[test]
    fn confinement_intersects_input_region_and_tracks_commits() {
        let mut f = Fixture::new();
        let region = f.region(15, 15);
        let confinement = f.observer.constraints.as_ref().unwrap().confine_pointer(
            &f.surface,
            f.observer.pointer.as_ref().unwrap(),
            Some(&region),
            Lifetime::Persistent,
            &f.queue.handle(),
            (),
        );
        f.pump();
        assert_eq!(f.observer.events, ["confined"]);
        f.move_mouse(72., 3.);
        let events = f.pump();
        assert!(
            matches!(events.as_slice(), [InputEvent::Motion(x, 23.)] if (24.99..25.).contains(x)),
            "{events:?}"
        );
        assert_eq!(f.observer.deltas[0].1, 72.);
        let next = f.region(40, 40);
        confinement.set_region(Some(&next));
        f.pump();
        assert_eq!(f.observer.events, ["confined"]);
        f.surface.commit();
        f.pump();
        assert_eq!(f.observer.events, ["confined", "unconfined"]);
        f.state
            .direct_move(f.origin + Position::from((41., 41.)), 22, None);
        f.pump();
        assert_eq!(f.observer.events, ["confined", "unconfined", "confined"]);
        f.client.set_input_region(&f.surface, 44, 80);
        f.surface.commit();
        f.pump();
        f.move_mouse(5., 3.);
        let events = f.pump();
        assert!(
            matches!(events.as_slice(), [InputEvent::Motion(x, 44.)] if (43.49..44.).contains(x)),
            "{events:?}"
        );
        confinement.destroy();
        f.pump();
        f.move_mouse(9., 3.);
        assert!(
            f.pump()
                .contains(&InputEvent::PointerLeave(f.surface.clone()))
        );
    }
}

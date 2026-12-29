use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    input::pointer::{
        AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
        GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent,
        GestureSwipeEndEvent, GestureSwipeUpdateEvent, GrabStartData, MotionEvent, PointerGrab,
        PointerInnerHandle, RelativeMotionEvent,
    },
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Point},
    wayland::compositor::get_parent,
};

use crate::{ServerState, floating_drag::Drag};

pub(super) struct TilingGrab {
    start: GrabStartData<ServerState>,
    drag: Option<Box<Drag>>,
}

impl TilingGrab {
    pub(super) fn new(start: GrabStartData<ServerState>) -> Self {
        Self { start, drag: None }
    }

    pub(super) fn drag(start: GrabStartData<ServerState>, drag: Drag) -> Self {
        Self {
            start,
            drag: Some(Box::new(drag)),
        }
    }

    pub(super) fn is_drag(&self) -> bool {
        self.drag.is_some()
    }

    fn focus(&self, data: &ServerState) -> Option<(WlSurface, Point<f64, Logical>)> {
        let (surface, _) = self.start.focus.as_ref()?;
        let mut root = surface.clone();
        let mut offset = Point::<f64, Logical>::from((0.0, 0.0));
        loop {
            if !root.is_alive() {
                return None;
            }
            // SurfaceView uses committed subsurface positions, matching rendering and hit-testing.
            let view = with_renderer_surface_state(&root, |state| state.view()).flatten()?;
            offset += view.offset.to_f64();
            let Some(parent) = get_parent(&root) else {
                break;
            };
            root = parent;
        }
        let tile = data.shell.views.iter().find(|tile| tile.surface == root)?;
        Some((surface.clone(), tile.origin.to_f64() + offset))
    }
}

impl PointerGrab<ServerState> for TilingGrab {
    fn motion(
        &mut self,
        data: &mut ServerState,
        handle: &mut PointerInnerHandle<'_, ServerState>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        if let Some(drag) = &self.drag {
            let valid = drag.motion(data, event.location - self.start.location);
            handle.motion(data, None, event);
            if !valid {
                handle.unset_grab(self, data, event.serial, event.time, false);
            }
            return;
        }
        let focus = self.focus(data);
        handle.motion(data, focus, event);
    }

    fn relative_motion(
        &mut self,
        data: &mut ServerState,
        handle: &mut PointerInnerHandle<'_, ServerState>,
        focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &RelativeMotionEvent,
    ) {
        handle.relative_motion(data, focus, event);
    }

    fn button(
        &mut self,
        data: &mut ServerState,
        handle: &mut PointerInnerHandle<'_, ServerState>,
        event: &ButtonEvent,
    ) {
        if !self.is_drag() {
            handle.button(data, event);
        }
        if handle.current_pressed().is_empty()
            || self.is_drag() && !handle.current_pressed().contains(&self.start.button)
        {
            handle.unset_grab(self, data, event.serial, event.time, false);
        }
    }

    fn axis(
        &mut self,
        data: &mut ServerState,
        handle: &mut PointerInnerHandle<'_, ServerState>,
        details: AxisFrame,
    ) {
        handle.axis(data, details);
    }

    fn frame(&mut self, data: &mut ServerState, handle: &mut PointerInnerHandle<'_, ServerState>) {
        handle.frame(data);
    }

    fn gesture_swipe_begin(
        &mut self,
        data: &mut ServerState,
        handle: &mut PointerInnerHandle<'_, ServerState>,
        event: &GestureSwipeBeginEvent,
    ) {
        handle.gesture_swipe_begin(data, event);
    }

    fn gesture_swipe_update(
        &mut self,
        data: &mut ServerState,
        handle: &mut PointerInnerHandle<'_, ServerState>,
        event: &GestureSwipeUpdateEvent,
    ) {
        handle.gesture_swipe_update(data, event);
    }

    fn gesture_swipe_end(
        &mut self,
        data: &mut ServerState,
        handle: &mut PointerInnerHandle<'_, ServerState>,
        event: &GestureSwipeEndEvent,
    ) {
        handle.gesture_swipe_end(data, event);
    }

    fn gesture_pinch_begin(
        &mut self,
        data: &mut ServerState,
        handle: &mut PointerInnerHandle<'_, ServerState>,
        event: &GesturePinchBeginEvent,
    ) {
        handle.gesture_pinch_begin(data, event);
    }

    fn gesture_pinch_update(
        &mut self,
        data: &mut ServerState,
        handle: &mut PointerInnerHandle<'_, ServerState>,
        event: &GesturePinchUpdateEvent,
    ) {
        handle.gesture_pinch_update(data, event);
    }

    fn gesture_pinch_end(
        &mut self,
        data: &mut ServerState,
        handle: &mut PointerInnerHandle<'_, ServerState>,
        event: &GesturePinchEndEvent,
    ) {
        handle.gesture_pinch_end(data, event);
    }

    fn gesture_hold_begin(
        &mut self,
        data: &mut ServerState,
        handle: &mut PointerInnerHandle<'_, ServerState>,
        event: &GestureHoldBeginEvent,
    ) {
        handle.gesture_hold_begin(data, event);
    }

    fn gesture_hold_end(
        &mut self,
        data: &mut ServerState,
        handle: &mut PointerInnerHandle<'_, ServerState>,
        event: &GestureHoldEndEvent,
    ) {
        handle.gesture_hold_end(data, event);
    }

    fn start_data(&self) -> &GrabStartData<ServerState> {
        &self.start
    }

    fn unset(&mut self, data: &mut ServerState) {
        if let Some(drag) = &self.drag {
            drag.resizing(data, false);
        }
    }
}

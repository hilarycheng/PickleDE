use super::*;
use wayland_client::protocol::wl_output;
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1 as lm, ext_session_lock_surface_v1 as ls,
    ext_session_lock_v1 as lock,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1 as layers, zwlr_layer_surface_v1 as panel,
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1 as frame, zwlr_screencopy_manager_v1 as cm,
};

#[derive(Default)]
pub(super) struct Desktop {
    output: Option<wl_output::WlOutput>,
    output_names: Vec<(wl_output::WlOutput, String)>,
    crossings: Vec<(bool, String)>,
    capture: Option<cm::ZwlrScreencopyManagerV1>,
    manager: Option<lm::ExtSessionLockManagerV1>,
    layers: Option<layers::ZwlrLayerShellV1>,
    pub locked: bool,
    pub size: Option<(u32, u32)>,
    pub status: Option<bool>,
    pub frame_size: Option<(u32, u32)>,
}

impl Desktop {
    pub(super) fn global(
        &mut self,
        r: &wl_registry::WlRegistry,
        n: u32,
        name: &str,
        v: u32,
        q: &QueueHandle<State>,
    ) {
        match name {
            "wl_output" => {
                let output = r.bind(n, v.min(4), q, ());
                self.output.get_or_insert(output);
            }
            "zwlr_screencopy_manager_v1" => self.capture = Some(r.bind(n, v.min(3), q, ())),
            "ext_session_lock_manager_v1" => self.manager = Some(r.bind(n, 1, q, ())),
            "zwlr_layer_shell_v1" => self.layers = Some(r.bind(n, v.min(4), q, ())),
            _ => (),
        }
    }
}
impl XdgClient {
    pub fn panel(
        &self,
        surface: &wl_surface::WlSurface,
        overlay: bool,
    ) -> panel::ZwlrLayerSurfaceV1 {
        self.named_panel(surface, overlay, "test-panel")
    }

    pub fn named_panel(
        &self,
        surface: &wl_surface::WlSurface,
        overlay: bool,
        namespace: &str,
    ) -> panel::ZwlrLayerSurfaceV1 {
        let layer = if overlay {
            layers::Layer::Overlay
        } else {
            layers::Layer::Top
        };
        let role = self
            .state
            .desktop
            .layers
            .as_ref()
            .unwrap()
            .get_layer_surface(
                surface,
                None,
                layer,
                namespace.into(),
                &self.queue.handle(),
                (),
            );
        role.set_size(0, 30);
        role.set_anchor(panel::Anchor::Top | panel::Anchor::Left | panel::Anchor::Right);
        role.set_exclusive_zone(if overlay { -1 } else { 30 });
        surface.commit();
        role
    }
    pub fn take_output_changes(&mut self) -> Vec<(bool, String)> {
        std::mem::take(&mut self.state.desktop.crossings)
    }
    pub fn privileges(&self) -> (bool, bool) {
        (
            self.state.desktop.manager.is_some(),
            self.state.desktop.capture.is_some(),
        )
    }
    pub fn lock_desktop(
        &self,
        surface: &wl_surface::WlSurface,
    ) -> (lock::ExtSessionLockV1, ls::ExtSessionLockSurfaceV1) {
        let d = &self.state.desktop;
        let q = self.queue.handle();
        let lock = d.manager.as_ref().unwrap().lock(&q, ());
        let role = lock.get_lock_surface(surface, d.output.as_ref().unwrap(), &q, ());
        (lock, role)
    }
    pub fn lock_status(&self) -> (bool, Option<(u32, u32)>) {
        let d = &self.state.desktop;
        (d.locked, d.size)
    }
    pub fn frame(&mut self) -> frame::ZwlrScreencopyFrameV1 {
        self.frame_for_output(1)
    }
    pub fn frame_for_output(&mut self, index: usize) -> frame::ZwlrScreencopyFrameV1 {
        self.frame_region(index, (1277, 719, 6, 3))
    }
    pub fn frame_region(
        &mut self,
        index: usize,
        (x, y, width, height): (i32, i32, i32, i32),
    ) -> frame::ZwlrScreencopyFrameV1 {
        let d = &mut self.state.desktop;
        d.status = None;
        d.frame_size = None;
        let name = format!("HEADLESS-{index}");
        let (output, _) = d.output_names.iter().find(|(_, n)| n == &name).unwrap();
        d.capture.as_ref().unwrap().capture_output_region(
            0,
            output,
            x,
            y,
            width,
            height,
            &self.queue.handle(),
            (),
        )
    }
    pub fn frame_status(&self) -> (Option<bool>, Option<(u32, u32)>) {
        let d = &self.state.desktop;
        (d.status, d.frame_size)
    }
    pub fn copy_frame(&self, f: &frame::ZwlrScreencopyFrameV1) -> std::fs::File {
        self.copy_frame_at(f, 3, 1, 0)
    }
    pub fn copy_frame_at(
        &self,
        f: &frame::ZwlrScreencopyFrameV1,
        width: i32,
        height: i32,
        offset: i32,
    ) -> std::fs::File {
        let file = tempfile::tempfile().unwrap();
        let length = offset + width * height * 4;
        file.set_len(length as u64).unwrap();
        let q = &self.queue.handle();
        let pool = self
            .state
            .shm
            .as_ref()
            .unwrap()
            .create_pool(file.as_fd(), length, q, ());
        let buf = pool.create_buffer(
            offset,
            width,
            height,
            width * 4,
            wl_shm::Format::Xrgb8888,
            q,
            (),
        );
        pool.destroy();
        f.copy_with_damage(&buf);
        file
    }
}
impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(
        s: &mut Self,
        output: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            s.desktop.output_names.push((output.clone(), name));
        }
    }
}
impl Dispatch<wl_surface::WlSurface, ()> for State {
    fn event(
        s: &mut Self,
        _: &wl_surface::WlSurface,
        event: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let (enter, output) = match event {
            wl_surface::Event::Enter { output } => (true, output),
            wl_surface::Event::Leave { output } => (false, output),
            _ => return,
        };
        let (_, name) = s
            .desktop
            .output_names
            .iter()
            .find(|(o, _)| *o == output)
            .unwrap();
        s.desktop.crossings.push((enter, name.clone()));
    }
}
delegate_noop!(State: ignore cm::ZwlrScreencopyManagerV1);
delegate_noop!(State: ignore lm::ExtSessionLockManagerV1);
delegate_noop!(State: ignore layers::ZwlrLayerShellV1);

impl Dispatch<panel::ZwlrLayerSurfaceV1, ()> for State {
    fn event(
        _: &mut Self,
        role: &panel::ZwlrLayerSurfaceV1,
        event: panel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let panel::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            assert_eq!((width, height), (1280, 30));
            role.ack_configure(serial);
        }
    }
}

impl Dispatch<lock::ExtSessionLockV1, ()> for State {
    fn event(
        s: &mut Self,
        _: &lock::ExtSessionLockV1,
        e: lock::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        s.desktop.locked = matches!(e, lock::Event::Locked);
    }
}
impl Dispatch<ls::ExtSessionLockSurfaceV1, ()> for State {
    fn event(
        s: &mut Self,
        surface: &ls::ExtSessionLockSurfaceV1,
        e: ls::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ls::Event::Configure {
            serial,
            width,
            height,
        } = e
        {
            s.desktop.size = Some((width, height));
            surface.ack_configure(serial);
        }
    }
}
impl Dispatch<frame::ZwlrScreencopyFrameV1, ()> for State {
    fn event(
        s: &mut Self,
        _: &frame::ZwlrScreencopyFrameV1,
        e: frame::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            frame::Event::Buffer { width, height, .. } => {
                s.desktop.frame_size = Some((width, height))
            }
            frame::Event::Ready { .. } => s.desktop.status = Some(true),
            frame::Event::Failed => s.desktop.status = Some(false),
            _ => (),
        }
    }
}

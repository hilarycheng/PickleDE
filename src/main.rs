use std::{io::Write, os::fd::AsFd, sync::Arc, time::Instant};

mod actions;
mod capture;
mod clipboard;
mod config;
mod damage;
mod desktop;
#[cfg(feature = "standalone")]
mod direct;
mod effects;
mod floating_drag;
mod frames;
mod gpu;
mod gpu_recording;
mod gpu_trace;
mod greeter;
mod network;
use smithay::backend::renderer::gles::GlesRenderer;
mod health;
mod host;
mod input;
mod input_grab;
mod ipc;
mod layout;
#[cfg(all(feature = "native-drm", target_os = "linux"))]
mod native;
#[cfg(all(feature = "native-input", target_os = "linux"))]
mod native_input;
mod output_info;
mod placement;
#[cfg(test)]
#[path = "../tests/support/seat_driver.rs"]
mod seat_driver;
mod seat_timeout;
mod settings;
pub mod sharing;
mod shell;
mod shortcuts;
mod space;
mod tabs;
mod titlebar;
mod tree;
mod wallpaper;
mod x11;

use calloop::{
    EventLoop, Interest, Mode, PostAction,
    generic::Generic,
    signals::{Signal, Signals},
};
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, ListeningSocket, New,
    Resource,
    backend::{ClientData, ClientId, DisconnectReason},
    protocol::{wl_buffer, wl_output, wl_seat, wl_surface},
};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, Color32F, Frame, Offscreen, Renderer,
            damage::OutputDamageTracker,
            element::{
                Element, Kind,
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
                utils::CropRenderElement,
            },
            pixman::PixmanRenderer,
            utils::{RendererSurfaceStateUserData, draw_render_elements, on_commit_buffer_handler},
        },
    },
    delegate_compositor, delegate_seat, delegate_shm, delegate_xdg_shell,
    input::{
        SeatHandler, SeatState,
        keyboard::{KeyboardHandle, XkbConfig},
        pointer::{CursorImageStatus, PointerHandle},
    },
    reexports::{
        pixman::Image,
        wayland_protocols::xdg::shell::server::xdg_toplevel::{ResizeEdge, WmCapabilities},
    },
    utils::{Rectangle, Serial, Transform},
    wayland::{
        buffer::BufferHandler,
        compositor::{
            CompositorClientState, CompositorHandler, CompositorState, SurfaceAttributes,
            SurfaceData, TraversalAction, with_surface_tree_downward,
        },
        shell::xdg::{
            PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
        },
        shm::{ShmHandler, ShmState},
    },
};

const OUTPUT_SIZE: (i32, i32) = (1280, 720);
static RUNTIME_OUTPUT_SIZE: std::sync::OnceLock<(i32, i32)> = std::sync::OnceLock::new();

pub(crate) fn output_size() -> (i32, i32) {
    *RUNTIME_OUTPUT_SIZE.get().unwrap_or(&OUTPUT_SIZE)
}

fn configure_output_size(
    native: bool,
    nested: bool,
    profile: Option<&std::path::Path>,
) -> std::io::Result<()> {
    let size = match std::env::var("PICKLEDE_OUTPUT_SIZE") {
        Ok(value) => {
            let (width, height) = value.split_once('x').ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "PICKLEDE_OUTPUT_SIZE must be WIDTHxHEIGHT",
                )
            })?;
            let width = width.parse::<i32>().map_err(|_| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "PICKLEDE_OUTPUT_SIZE must contain positive pixel dimensions",
                )
            })?;
            let height = height.parse::<i32>().map_err(|_| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "PICKLEDE_OUTPUT_SIZE must contain positive pixel dimensions",
                )
            })?;
            if !(1..=3840).contains(&width)
                || !(1..=2160).contains(&height)
                || i64::from(width) * i64::from(height) > 3840 * 2160
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "PICKLEDE_OUTPUT_SIZE exceeds supported dimensions",
                ));
            }
            (width, height)
        }
        Err(std::env::VarError::NotPresent) if !native => {
            config::login_size(profile, nested).unwrap_or(OUTPUT_SIZE)
        }
        Err(std::env::VarError::NotPresent) => OUTPUT_SIZE,
        Err(error) => return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, error)),
    };
    RUNTIME_OUTPUT_SIZE
        .set(size)
        .map_err(|_| std::io::Error::other("output dimensions were already initialized"))
}

struct ServerState {
    compositor: CompositorState,
    shell: shell::Shell,
    access: capture::Access,
    clipboard: clipboard::Clipboard,
    x11: x11::X11,
    xdg_shell: XdgShellState,
    initial_fullscreen: std::collections::HashSet<wl_surface::WlSurface>,
    seats: SeatState<Self>,
    keyboard: KeyboardHandle<Self>,
    pointer: PointerHandle<Self>,
    pointer_outside: bool,
    pressed_buttons: Vec<u32>,
    menu_press: Option<input::MenuPress>,
    menu_key: Option<(Serial, Instant, Option<Serial>)>,
    tiles: Vec<layout::Tile>,
    windows: Vec<(tree::Id, ToplevelSurface)>,
    urgent: std::collections::BTreeSet<tree::Id>,
    next_id: tree::Id,
    desktop: desktop::Desktop,
    config: config::Config,
    preferences: Option<settings::Preferences>,
    placement: placement::Placement,
    config_path: Option<std::path::PathBuf>,
    socket_name: Option<String>,
    greeter: bool,
    pending_startup: bool,
    children: Vec<std::process::Child>,
    launcher_pid: Option<u32>,
    plugins: std::collections::BTreeMap<String, config::Plugin>,
    health: health::Health,
    recorder: gpu_recording::Recorder,
    listeners: Vec<(ipc::Sink, std::sync::Weak<()>)>,
    last_snapshot: Option<Arc<String>>,
    last_desktop_status: Option<ipc::DesktopStatus>,
    handle: DisplayHandle,
    native: bool,
    gpu: Option<gpu::Gpu>,
    #[cfg(feature = "standalone")]
    direct: Option<direct::Backend>,
    #[cfg(feature = "standalone")]
    direct_motion: Option<direct::Motion>,
    dmabuf: smithay::wayland::dmabuf::DmabufState,
    host: Option<host::Host>,
    globals: Vec<smithay::reexports::wayland_server::backend::GlobalId>,
    bound_outputs: Vec<(usize, wl_output::WlOutput)>,
    surface_outputs: std::collections::HashSet<(wl_surface::WlSurface, wl_output::WlOutput)>,
    logical_outputs: Vec<output_info::LogicalOutput>,
    floating_headers: usize,
    title_regions: Vec<(usize, tree::Rect)>,
    titles_under_notices: Vec<(usize, tree::Rect)>,
    headers: Vec<(tree::Id, tree::Rect, bool)>,
    previous_headers: Option<Vec<(tree::Id, tree::Rect, bool)>>,
    tab_labels: tabs::Labels,
    background: wallpaper::Background,
    resize_mode: bool,
    intercepted: Vec<smithay::input::keyboard::Keycode>,
    keys_across_lock: std::collections::HashSet<smithay::input::keyboard::Keycode>,
    shm: ShmState,
    renderer: PixmanRenderer,
    framebuffer: Image<'static, 'static>,
    frame_damage: Option<OutputDamageTracker>,
    frames: Option<frames::FrameClock>,
    decorations: effects::Decorations,
    #[cfg(all(feature = "native-drm", target_os = "linux"))]
    native_output: Option<native::NativeOutput>,
    repaint: bool,
    started: Instant,
}

smithay::backend::renderer::element::render_elements! {
    DesktopElement<=PixmanRenderer>;
    Window=CropRenderElement<WaylandSurfaceRenderElement<PixmanRenderer>>,
    Edge=smithay::backend::renderer::element::solid::SolidColorRenderElement,
}

smithay::backend::renderer::element::render_elements! {
    GpuElement<=GlesRenderer>;
    Window=CropRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>,
    Edge=smithay::backend::renderer::element::solid::SolidColorRenderElement,
}

impl ServerState {
    fn new(display: &DisplayHandle) -> Result<Self, Box<dyn std::error::Error>> {
        let mut renderer = PixmanRenderer::new()?;
        // Leave the first repaint pending until run_server selects the renderer.
        // Only Pixman needs a desktop-sized CPU framebuffer.
        let framebuffer = renderer.create_buffer(Fourcc::Argb8888, (1, 1).into())?;
        let mut seats = SeatState::new();
        let mut seat = seats.new_wl_seat(display, "headless");
        let keyboard = seat.add_keyboard(
            XkbConfig {
                rules: "evdev",
                model: "pc105",
                layout: "us",
                variant: "",
                options: Some(String::new()),
            },
            200,
            25,
        )?;
        let pointer = seat.add_pointer();
        output_info::publish(display);
        smithay::wayland::shell::xdg::decoration::XdgDecorationState::new::<Self>(display);
        Ok(Self {
            compositor: CompositorState::new::<Self>(display),
            shell: shell::Shell::new(display),
            access: Default::default(),
            clipboard: clipboard::Clipboard::new(display, seat),
            x11: x11::X11::new(display),
            xdg_shell: XdgShellState::new_with_capabilities::<Self>(
                display,
                [WmCapabilities::Fullscreen],
            ),
            initial_fullscreen: Default::default(),
            seats,
            keyboard,
            pointer,
            pointer_outside: false,
            pressed_buttons: Vec::new(),
            menu_press: None,
            menu_key: None,
            tiles: Vec::new(),
            windows: Vec::new(),
            urgent: Default::default(),
            next_id: 1,
            desktop: desktop::Desktop::default(),
            config: config::Config::default(),
            preferences: None,
            placement: placement::Placement::default(),
            config_path: None,
            socket_name: None,
            greeter: false,
            pending_startup: false,
            children: Vec::new(),
            launcher_pid: None,
            plugins: Default::default(),
            health: Default::default(),
            recorder: Default::default(),
            listeners: Vec::new(),
            last_snapshot: None,
            last_desktop_status: None,
            handle: display.clone(),
            native: false,
            gpu: None,
            #[cfg(feature = "standalone")]
            direct: None,
            #[cfg(feature = "standalone")]
            direct_motion: None,
            dmabuf: smithay::wayland::dmabuf::DmabufState::new(),
            host: None,
            globals: Vec::new(),
            bound_outputs: Vec::new(),
            surface_outputs: Default::default(),
            logical_outputs: Vec::new(),
            headers: Vec::new(),
            previous_headers: None,
            floating_headers: 0,
            title_regions: Vec::new(),
            titles_under_notices: Vec::new(),
            tab_labels: Default::default(),
            background: Default::default(),
            resize_mode: false,
            intercepted: Vec::new(),
            keys_across_lock: Default::default(),
            shm: ShmState::new::<Self>(display, []),
            renderer,
            framebuffer,
            frame_damage: None,
            frames: None,
            decorations: Default::default(),
            #[cfg(all(feature = "native-drm", target_os = "linux"))]
            native_output: None,
            repaint: true,
            started: Instant::now(),
        })
    }

    fn framebuffer_bytes<'a>(
        image: &'a mut Image<'static, 'static>,
        (width, height): (i32, i32),
    ) -> std::io::Result<&'a mut [u8]> {
        if image.width() != width as usize
            || image.height() != height as usize
            || image.stride() != width as usize * 4
        {
            return Err(std::io::Error::other("unexpected framebuffer dimensions"));
        }
        // SAFETY: Our offscreen buffers are initialized, packed Pixman ARGB images.
        // This borrow excludes drawing or resizing until the synchronous consumer returns.
        Ok(unsafe {
            std::slice::from_raw_parts_mut(image.data().cast(), image.stride() * image.height())
        })
    }

    fn start_login_apps(&mut self) {
        // An X11 entry launched before the server is ready would inherit no DISPLAY.
        if self.pending_startup && !self.shell.locked && self.x11.status() != "starting" {
            self.pending_startup = false;
            if let Err(error) = self.command("exec picklede-preferences --startup") {
                eprintln!("Desktop startup: {error}");
            }
        }
    }

    fn ready_to_lock(&self) -> bool {
        #[cfg(feature = "standalone")]
        if let Some(direct) = &self.direct {
            return direct.lock_visible();
        }
        true
    }

    pub(crate) fn output_name(&self, index: usize) -> String {
        #[cfg(feature = "standalone")]
        if let Some(direct) = &self.direct {
            return direct.name(index);
        }
        if self.native {
            "LEASE-1".into()
        } else {
            format!("HEADLESS-{}", index + 1)
        }
    }

    pub(crate) fn output_model(&self) -> &'static str {
        #[cfg(feature = "standalone")]
        if self.direct.is_some() {
            return "DRM/KMS";
        }
        if self.native { "DRM lease" } else { "Headless" }
    }

    pub(crate) fn send_mode(&self, output: &wl_output::WlOutput, _index: usize) {
        let refresh = frames::refresh();
        #[cfg(feature = "standalone")]
        let refresh = self.direct.as_ref().map_or(refresh, |d| d.refresh(_index));
        // Each head displays one logical viewport. Scanout alone scales it to the hardware mode.
        output.mode(
            wl_output::Mode::Current | wl_output::Mode::Preferred,
            output_size().0,
            output_size().1,
            refresh,
        );
    }

    // Return whether this frame already published the latest state to IPC subscribers.
    fn render_if_needed(&mut self) -> Result<bool, Box<dyn std::error::Error + Send + Sync>> {
        #[cfg(feature = "standalone")]
        if self.direct.is_some() {
            if self.direct.as_ref().is_some_and(|d| d.paused) {
                return Ok(false);
            }
            match self.draw_frame() {
                Err(e) if self.gpu.is_some() => {
                    gpu_trace::mark(gpu_trace::Op::Recover);
                    self.recover_graphics(&e.to_string())?;
                    return self.draw_frame();
                }
                result => return result,
            }
        }
        self.draw_frame()
    }

    fn draw_frame(&mut self) -> Result<bool, Box<dyn std::error::Error + Send + Sync>> {
        self.repaint |= self
            .placement
            .waiting
            .iter()
            .any(|(_, end)| std::time::Instant::now() >= *end)
            || self
                .x11
                .waiting
                .iter()
                .any(|(_, end)| std::time::Instant::now() >= *end);
        if !self.shell.locked {
            self.clipboard.fetch(&self.handle)
        }
        if !self.repaint {
            #[cfg(feature = "standalone")]
            if self.direct.as_ref().is_some_and(|d| d.scanout) {
                self.present_pending()?;
            }
            self.update_cursor()?;
            return Ok(false);
        }

        let selected = self.desktop.current().focus;
        self.resolve_pending_x11();
        let layout_changed = self.update_tiles() | self.update_views();
        let old_headers = self.previous_headers.take().unwrap_or_default();
        self.clip_titles();
        if self.config.focus_on_map && selected != self.desktop.current().focus {
            self.focus_window();
        } else if let Some(id) = self.x11.pending_focus {
            if self.shell.locked
                || self.desktop.current().focus != Some(id)
                || self.keyboard.current_focus().is_some()
                || self.x11.window(id).is_none()
            {
                self.x11.pending_focus = None;
            } else if self
                .x11
                .views
                .iter()
                .any(|(window, view)| *window == id && self.mapped_root(&view.surface).is_some())
            {
                self.focus_window();
            }
        }
        let tabs_changed = self.prepare_tab_labels() || self.headers != old_headers;
        // Without headers the renderer can cull the wallpaper under opaque windows.
        let split = if self.headers.is_empty() {
            0
        } else {
            self.shell.background_count
        };
        let border_style = self.config.effects.style();
        let mut border_colors = [None, None];
        let (background, foreground) = self.shell.views.split_at(split);
        let screen_size = self.desktop.size();
        // Both backends use the same damage, clipping, chrome and lock-screen rules.
        macro_rules! render_scene {
            ($kind:ident, $element:ident, $renderer:expr, $buffer:expr, $background:expr, $labels:expr) => {{
                let mut elements = |views: &[shell::View]| -> Vec<$element> {
                    let mut result = Vec::new();
                    for tile in views.iter().rev().filter(|_| !self.shell.blank) {
                        result.extend(
                            render_elements_from_surface_tree::<
                                $kind,
                                WaylandSurfaceRenderElement<$kind>,
                            >(
                                &mut $renderer,
                                &tile.surface,
                                tile.origin.to_physical(1),
                                1.0,
                                1.0,
                                Kind::Unspecified,
                            )
                            .into_iter()
                            .filter_map(|element| {
                                CropRenderElement::from_element(element, 1.0, tile.rect.to_physical(1))
                                    .map($element::Window)
                            }),
                        );
                        if !self.shell.locked
                            && let Some(border) = self.decorations.visible_border(tile, border_style)
                        {
                            let active = self.decorations.owner.as_ref() == Some(&tile.surface);
                            let colors = border_colors[usize::from(active)].get_or_insert_with(|| {
                                effects::BorderColors::new(
                                    self.config.theme.as_ref(),
                                    self.preferences.as_ref().is_some_and(|p| p.light),
                                    active,
                                    border_style,
                                )
                            });
                            result.extend(border.edges(tile, colors).map($element::Edge));
                        }
                    }
                    result
                };
                let underneath = elements(background);
                let elements = elements(foreground);
                let show_background = !self.shell.locked && !self.shell.blank;
                // The offscreen buffer always holds the last complete frame. Discard history on
                // lock, blank or any failed render. Neither side of a lock may reuse the other.
                let mut tracker = self.frame_damage.take();
                let whole = Rectangle::from_size(screen_size.into());
                let mut regions = damage::Damage::default();
                if show_background {
                    let age = usize::from(tracker.is_some());
                    let history = tracker.get_or_insert_with(|| {
                        OutputDamageTracker::new(screen_size, 1.0, Transform::Normal)
                    });
                    let surfaces: Vec<_> = elements.iter().chain(&underneath).collect();
                    let (changed, _) = history.damage_output(age, &surfaces)?;
                    // Preserve the strip on client-only updates, including terminal cursor blinks.
                    // Include both sets of positions when tabs move or change appearance.
                    for region in changed
                        .into_iter()
                        .flatten()
                        .copied()
                        .chain(
                            old_headers
                                .iter()
                                .chain(&self.headers)
                                .filter(|_| tabs_changed)
                                .map(|(_, r, _)| r.to_physical(1)),
                        )
                        .filter_map(|region| region.intersection(whole))
                    {
                        regions.add(region);
                    }
                } else {
                    tracker = None;
                    regions.add(whole);
                }
                let damage = regions.as_slice();
                let mut target = $renderer.bind(&mut $buffer)?;
                let mut frame = $renderer.render(&mut target, screen_size.into(), Transform::Normal)?;
                let clear = if show_background && self.config.wallpaper == Some("solid") {
                    let [r, g, b] = self.config.theme.as_ref().map_or([28, 26, 25], |t| t.base);
                    Color32F::new(r as f32 / 255., g as f32 / 255., b as f32 / 255., 1.)
                } else {
                    Color32F::BLACK
                };
                if !damage.is_empty() {
                    frame.clear(clear, damage)?;
                }
                if self.background.ready()
                    && show_background
                    && !damage.is_empty()
                    && self.shell.gaming_outputs[..self.desktop.visible.len()].contains(&false)
                {
                    // Opaque tiles usually cover most of the wallpaper. Bound the clipping work for complex windows.
                    let covered: Vec<_> = elements
                        .iter()
                        .chain(&underneath)
                        .flat_map(|element| {
                            let origin = element.geometry(1.0.into()).loc;
                            element
                                .opaque_regions(1.0.into())
                                .into_iter()
                                .map(move |mut region| {
                                    region.loc += origin;
                                    region
                                })
                        })
                        .take(16)
                        .collect();
                    for index in 0..self.desktop.visible.len() {
                        if self.shell.gaming_outputs[index] {
                            continue;
                        }
                        let area = Rectangle::new(self.desktop.origin(index).into(), output_size().into());
                        for &dirty in damage {
                            $background.draw(&mut frame, area, dirty, &covered, screen_size)?;
                        }
                    }
                }
                draw_render_elements::<$kind, _, _>(&mut frame, 1.0, &underneath, damage)?;
                let split_titles = self.headers.len() - self.floating_headers;
                // Tiled headers sit behind clients. Draw clipped floating bars above them.
                let tiled = self.headers[..split_titles].iter().enumerate().map(|(i, h)| (i, h.1));
                for entry in tiled.map(Some).chain([None]).chain(self.title_regions.iter().copied().map(Some)) {
                    let Some((index, clip)) = entry else {
                        draw_render_elements::<$kind, _, _>(&mut frame, 1.0, &elements, damage)?;
                        continue;
                    };
                    let (id, rect, active) = &self.headers[index];
                    if self.shell.locked || self.shell.blank || damage.is_empty() {
                        continue;
                    }
                    let mut bar = rect.to_physical(1);
                    bar.size.w -= 1;
                    if bar.size.w <= 0 || bar.size.h <= 0 {
                        continue;
                    }
                    for dirty in damage.iter().filter_map(|&area| bar.intersection(area)?.intersection(clip.to_physical(1))) {
                        let light = self.preferences.as_ref().is_some_and(|p| p.light);
                        let (base, accent) = if let Some(theme) = &self.config.theme {
                            (theme.base, theme.accent)
                        } else if light {
                            ([246, 242, 233], [145, 67, 43])
                        } else {
                            ([28, 26, 25], [230, 183, 134])
                        };
                        let rgb =
                            |[r, g, b]: [u8; 3]| [r as f32 / 255., g as f32 / 255., b as f32 / 255., 1.];
                        let mut color = rgb(base);
                        if *active {
                            for (channel, highlight) in color[..3].iter_mut().zip(rgb(accent)) {
                                *channel = *channel * 0.86 + highlight * 0.14;
                            }
                        }
                        // Clip every pass so a small translucent overlay cannot erase the rest of the strip.
                        frame.clear(color.into(), &[dirty])?;
                        if self.config.title_bar == titlebar::Mode::Thin3d && bar.size.h >= 14 {
                            let mut line = bar;
                            line.size.h = 1;
                            if let Some(line) = line.intersection(dirty) {
                                let mut edge = color;
                                for channel in &mut edge[..3] {
                                    *channel += (1. - *channel) * 0.26;
                                }
                                frame.clear(edge.into(), &[line])?;
                            }
                        }
                        if self.config.title_bar.enabled() && bar.size.h >= 14 && bar.size.w >= 96 {
                            if *active {
                                let mut mark = bar;
                                mark.loc.x += 9;
                                mark.loc.y += (bar.size.h - 14) / 2;
                                mark.size = (3, 14).into();
                                if let Some(mark) = mark.intersection(dirty) {
                                    frame.clear(rgb(accent).into(), &[mark])?;
                                }
                            }
                        }
                        if let Some(label) = $labels.get(&(index, *id)) {
                            if let Some(buttons) = &label.buttons {
                                let mut bounds = buttons.bounds;
                                bounds.loc += bar.loc;
                                if let Some(area) = dirty.intersection(bounds) {
                                    frame.render_texture_at(
                                        &buttons.texture,
                                        bounds.loc,
                                        1,
                                        1.0,
                                        Transform::Normal,
                                        &[Rectangle::new(area.loc - bounds.loc, area.size)],
                                        &[],
                                        1.0,
                                    )?;
                                }
                            }
                            let mut glyphs = label.bounds;
                            glyphs.loc += bar.loc;
                            let Some(area) = dirty.intersection(glyphs) else {
                                continue;
                            };
                            frame.render_texture_at(
                                &label.texture,
                                glyphs.loc,
                                1,
                                1.0,
                                Transform::Normal,
                                &[Rectangle::new(area.loc - glyphs.loc, area.size)],
                                &[],
                                1.0,
                            )?;
                        }
                    }
                }

                let sync = frame.finish()?;
                gpu_trace::mark(gpu_trace::Op::Rendered);
                (regions, tracker, sync)
            }};
        }
        #[cfg(feature = "standalone")]
        if let Some(direct) = &mut self.direct {
            direct.prepare(
                self.pointer.current_location(),
                &mut self.renderer,
                self.shell.locked || self.shell.blank,
                self.preferences.as_ref(),
                &mut self.frames,
            );
        }
        if let Some(gpu) = &mut self.gpu {
            gpu_trace::mark(gpu_trace::Op::Gles);
            gpu.prepare(
                &mut self.renderer,
                screen_size,
                &mut self.background,
                &self.tab_labels,
                tabs_changed,
            )?;
            let (regions, tracker, _sync) = render_scene!(
                GlesRenderer,
                GpuElement,
                gpu.renderer,
                gpu.screen,
                gpu.background,
                gpu.labels
            );
            if let Some(host) = &mut self.host
                && (!regions.as_slice().is_empty() || host.deferred)
            {
                let locking = self.shell.pending.is_some();
                let changed = if host.deferred || locking {
                    &[][..]
                } else {
                    regions.as_slice()
                };
                if host.prepare_gpu(locking) {
                    gpu.present(screen_size, changed)?;
                    host.flush_gpu(false)?;
                }
            }
            #[cfg(feature = "standalone")]
            if let Some(direct) = &mut self.direct {
                direct.present(
                    &self.desktop,
                    direct::Source::Gpu(gpu),
                    regions.as_slice(),
                    self.shell.locked,
                    self.shell.blank,
                )?;
            }
            self.frame_damage = tracker;
        } else {
            if (self.framebuffer.width(), self.framebuffer.height())
                != (screen_size.0 as usize, screen_size.1 as usize)
            {
                self.framebuffer = self
                    .renderer
                    .create_buffer(Fourcc::Argb8888, screen_size.into())?;
            }
            gpu_trace::mark(gpu_trace::Op::Pixman);
            let (regions, tracker, sync) = render_scene!(
                PixmanRenderer,
                DesktopElement,
                self.renderer,
                self.framebuffer,
                self.background,
                self.tab_labels
            );
            let damage = regions.as_slice();
            self.renderer.wait(&sync)?;
            gpu_trace::mark(gpu_trace::Op::PixmanWait);
            if let Some(host) = &mut self.host
                && (!damage.is_empty() || host.deferred)
            {
                if host.ready() {
                    host.present(
                        screen_size,
                        Self::framebuffer_bytes(&mut self.framebuffer, screen_size)?,
                        self.shell.pending.is_some(),
                        damage,
                    )?;
                } else {
                    host.deferred = true;
                }
            }
            #[cfg(all(feature = "native-drm", target_os = "linux"))]
            if let Some(output) = self.native_output.as_mut()
                && !damage.is_empty()
            {
                output.present(
                    Self::framebuffer_bytes(&mut self.framebuffer, output_size())?,
                    damage,
                )?;
            }
            #[cfg(feature = "standalone")]
            if let Some(direct) = &mut self.direct {
                direct.present(
                    &self.desktop,
                    direct::Source::Cpu(Self::framebuffer_bytes(
                        &mut self.framebuffer,
                        screen_size,
                    )?),
                    damage,
                    self.shell.locked,
                    self.shell.blank,
                )?;
            }
            self.frame_damage = tracker;
        }
        self.repaint = false;
        if self.host.is_none() && self.ready_to_lock() {
            self.confirm_lock()
        }

        // Rebuild the visible set before a pending timer can reach a hidden surface.
        if let Some(clock) = &mut self.frames {
            clock.visible.clear();
        }
        let view = |states: &SurfaceData| {
            states
                .data_map
                .get::<RendererSurfaceStateUserData>()
                .and_then(|state| state.lock().unwrap().view())
        };
        self.bound_outputs.retain(|(_, output)| output.is_alive());
        let mut memberships = std::collections::HashSet::new();
        for tile in &self.shell.views {
            with_surface_tree_downward(
                &tile.surface,
                tile.origin,
                |_, states, origin| {
                    if let Some(view) = view(states) {
                        TraversalAction::DoChildren(*origin + view.offset)
                    } else {
                        TraversalAction::SkipChildren
                    }
                },
                |surface, states, origin| {
                    let Some(view) = view(states) else { return };
                    let bounds = Rectangle::new(*origin + view.offset, view.dst);
                    if let Some(visible) = tile.rect.intersection(bounds) {
                        for (index, output) in &self.bound_outputs {
                            if !surface.id().same_client_as(&output.id()) {
                                continue;
                            }
                            let area = Rectangle::new(
                                self.desktop.origin(*index).into(),
                                output_size().into(),
                            );
                            if visible.overlaps(area) {
                                memberships.insert((surface.clone(), output.clone()));
                            }
                        }
                    }
                    let mut attributes = states.cached_state.get::<SurfaceAttributes>();
                    let callbacks = &mut attributes.current().frame_callbacks;
                    if !callbacks.is_empty() {
                        if let Some(clock) = &mut self.frames {
                            clock.visible.push(surface.clone());
                        } else {
                            // Standalone in-process renderers have no event loop to drive a timer.
                            let timestamp = self.started.elapsed().as_millis() as u32;
                            for callback in callbacks.drain(..) {
                                callback.done(timestamp);
                            }
                        }
                    }
                },
                |_, _, _| true,
            );
        }
        for (surface, output) in self.surface_outputs.difference(&memberships) {
            if surface.is_alive() && output.is_alive() {
                surface.leave(output);
            }
        }
        for (surface, output) in memberships.difference(&self.surface_outputs) {
            surface.enter(output);
        }
        self.surface_outputs = memberships;
        self.refresh_input_focus(layout_changed);
        self.update_cursor()?;
        if let Some(clock) = &mut self.frames {
            clock.submit(self.started);
        }
        self.publish();
        Ok(true)
    }
}

#[derive(Default)]
struct ClientState {
    portal: std::sync::atomic::AtomicBool,
    locker: std::sync::atomic::AtomicBool,
    ime: std::sync::atomic::AtomicBool,
    clipboard_closed: std::sync::OnceLock<Arc<std::sync::atomic::AtomicBool>>,
    compositor: CompositorClientState,
}

impl ClientData for ClientState {
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {
        if let Some(closed) = self.clipboard_closed.get() {
            closed.store(true, std::sync::atomic::Ordering::Release);
        }
    }
}

impl ShmHandler for ServerState {
    fn shm_state(&self) -> &ShmState {
        &self.shm
    }
}

impl BufferHandler for ServerState {
    fn buffer_destroyed(&mut self, _: &wl_buffer::WlBuffer) {
        gpu_trace::mark(gpu_trace::Op::BufferDestroyed);
    }
}

impl SeatHandler for ServerState {
    type KeyboardFocus = wl_surface::WlSurface;
    type PointerFocus = wl_surface::WlSurface;
    type TouchFocus = wl_surface::WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seats
    }
    fn cursor_image(&mut self, _: &smithay::input::Seat<Self>, image: CursorImageStatus) {
        #[cfg(feature = "standalone")]
        if !self.shell.locked
            && let Some(direct) = &mut self.direct
        {
            direct.cursor.set(image);
            self.repaint = true;
            return;
        }
        if !self.shell.locked
            && let Some(host) = &mut self.host
        {
            host.set_cursor(image);
        }
    }
    fn focus_changed(
        &mut self,
        _seat: &smithay::input::Seat<Self>,
        focused: Option<&wl_surface::WlSurface>,
    ) {
        self.menu_key = None;
        let client = focused
            .filter(|_| !self.shell.locked)
            .and_then(Resource::client);
        self.activate_toplevel(focused);
        let x11_focus = self.x11.activate(
            focused,
            &mut self.urgent,
            &self.desktop,
            &self.config.rules,
            self.shell.locked,
        );
        self.clipboard.x11.focus(x11_focus && !self.shell.locked);
        self.clipboard.set_focus(&self.handle, client);
    }
}

impl CompositorHandler for ServerState {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        if let Some(data) = client.get_data::<smithay::xwayland::XWaylandClientData>() {
            return &data.compositor_state;
        }
        &client.get_data::<ClientState>().unwrap().compositor
    }

    fn commit(&mut self, surface: &wl_surface::WlSurface) {
        gpu_trace::mark(gpu_trace::Op::SurfaceCommit);
        on_commit_buffer_handler::<Self>(surface);
        if smithay::wayland::compositor::get_role(surface)
            == Some(smithay::wayland::seat::CURSOR_IMAGE_ROLE)
        {
            if let Some(host) = &mut self.host {
                host.cursor_changed(surface, false);
            }
            #[cfg(feature = "standalone")]
            if let Some(direct) = &mut self.direct {
                self.repaint |= direct.cursor.committed(surface, false);
            }
            return;
        }
        self.configure_panel(surface);
        if let Some(popup) = self
            .xdg_shell
            .popup_surfaces()
            .iter()
            .find(|p| p.wl_surface() == surface)
        {
            if shell::menu_dismissed(popup) {
                return;
            }
            if !popup.is_initial_configure_sent() && popup.send_configure().is_err() {
                shell::dismiss_menu(popup);
            }
        }
        self.repaint = true;
        if let Some(toplevel) = self
            .xdg_shell
            .toplevel_surfaces()
            .iter()
            .find(|toplevel| toplevel.wl_surface() == surface)
        {
            if !toplevel.is_initial_configure_sent() {
                self.configure_new_toplevel(toplevel);
            } else {
                self.grow_fixed_float(surface);
            }
        }
    }

    fn destroyed(&mut self, surface: &wl_surface::WlSurface) {
        #[cfg(feature = "standalone")]
        if let Some(direct) = &mut self.direct {
            direct.cursor.committed(surface, true);
        }
        if let Some(host) = &mut self.host {
            host.cursor_changed(surface, true);
        }
        self.repaint = true;
    }
}

impl XdgShellHandler for ServerState {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell
    }

    fn new_toplevel(&mut self, _: ToplevelSurface) {}

    fn title_changed(&mut self, toplevel: ToplevelSurface) {
        if let Some((id, _)) = self.windows.iter().find(|(_, top)| *top == toplevel) {
            self.tab_labels.retain(|(_, owner), _| owner != id);
        }
        self.repaint = true;
    }

    fn app_id_changed(&mut self, toplevel: ToplevelSurface) {
        self.title_changed(toplevel);
    }

    fn toplevel_destroyed(&mut self, top: ToplevelSurface) {
        self.initial_fullscreen.remove(top.wl_surface());
        self.repaint = true;
    }

    fn move_request(&mut self, top: ToplevelSurface, seat: wl_seat::WlSeat, serial: Serial) {
        self.xdg_drag(top, seat, serial, ResizeEdge::None);
    }

    fn resize_request(
        &mut self,
        top: ToplevelSurface,
        seat: wl_seat::WlSeat,
        serial: Serial,
        edge: ResizeEdge,
    ) {
        if edge != ResizeEdge::None {
            self.xdg_drag(top, seat, serial, edge);
        }
    }

    fn new_popup(&mut self, surface: PopupSurface, position: PositionerState) {
        self.new_menu(&surface, position);
    }

    fn grab(&mut self, popup: PopupSurface, _: wl_seat::WlSeat, serial: Serial) {
        if self.shell.menus.contains(&popup) {
            return;
        }
        let parent = popup.get_parent_surface();
        let keyboard = self.keyboard.current_focus();
        // A menu key belongs to the focused parent, regardless of the pointer location.
        let via_key = parent.is_some()
            && parent == keyboard
            && self.menu_key.is_some_and(|(press, at, release)| {
                (press == serial || release == Some(serial))
                    && at.elapsed() < std::time::Duration::from_secs(1)
            });
        // GtkDropDown can ask on release, using the preceding press serial.
        let via_pointer = self.menu_press.as_ref().is_some_and(|press| {
            press.serial == serial
                && parent.as_ref() == Some(&press.owner)
                && (self.pointer.has_grab(serial)
                    || (press
                        .released
                        .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(1))
                        && self
                            .pointer
                            .current_focus()
                            .and_then(|s| self.mapped_root(&s))
                            .as_ref()
                            == Some(&press.owner)
                        && (keyboard.as_ref() == Some(&self.menu_keyboard_target(&press.owner))
                            || self.shell.passive_panel(&press.owner))))
        });
        if (via_pointer || via_key) && !self.shell.locked && !shell::menu_dismissed(&popup) {
            self.menu_press = None;
            self.menu_key = None;
            self.shell.menus.push(popup);
        } else {
            shell::dismiss_menu(&popup);
        }
    }

    fn popup_destroyed(&mut self, popup: PopupSurface) {
        self.shell.menus.retain(|p| *p != popup);
        if !self.shell.locked
            && self.shell.exclusive().is_none()
            && self.keyboard.current_focus().as_ref() == Some(popup.wl_surface())
            && let Some(parent) = popup.get_parent_surface()
            && parent.is_alive()
            && self.shell.views.iter().any(|v| v.surface == parent)
        {
            if self.shell.passive_panel(&parent) {
                self.focus_window();
                return;
            }
            self.keyboard.clone().set_focus(
                self,
                Some(parent),
                smithay::utils::SERIAL_COUNTER.next_serial(),
            );
        }
        self.repaint = true;
    }

    fn reposition_request(&mut self, surface: PopupSurface, position: PositionerState, token: u32) {
        self.position_menu(&surface, position);
        surface.send_repositioned(token);
    }

    // Keep the tiling policy and tell the client which state to draw.
    fn maximize_request(&mut self, surface: ToplevelSurface) {
        self.settings_size(&surface, true);
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        self.settings_size(&surface, false);
    }

    fn fullscreen_request(&mut self, surface: ToplevelSurface, _: Option<wl_output::WlOutput>) {
        self.client_fullscreen(&surface, true);
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        self.client_fullscreen(&surface, false);
    }
}

delegate_compositor!(ServerState);
delegate_seat!(ServerState);
delegate_shm!(ServerState);
delegate_xdg_shell!(ServerState);

impl GlobalDispatch<wl_output::WlOutput, usize> for ServerState {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<wl_output::WlOutput>,
        index: &usize,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let output = data_init.init(resource, ());
        state.bound_outputs.retain(|(_, o)| o.is_alive());
        state.bound_outputs.push((*index, output.clone()));
        state.repaint = true;
        let (x, y) = state.desktop.origin(*index);
        output.geometry(
            x,
            y,
            0,
            0,
            wl_output::Subpixel::Unknown,
            "PickleDE".into(),
            state.output_model().into(),
            wl_output::Transform::Normal,
        );
        state.send_mode(&output, *index);
        if output.version() >= 4 {
            output.name(state.output_name(*index));
            output.description(
                if state.native {
                    "PickleDE leased DRM output"
                } else if state.output_model() == "DRM/KMS" {
                    "PickleDE physical output"
                } else {
                    "PickleDE virtual output"
                }
                .into(),
            );
        }
        if output.version() >= 2 {
            output.scale(1);
            output.done();
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for ServerState {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_output::WlOutput,
        _: wl_output::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        // The only request is release; the Wayland backend handles this destructor.
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    const USAGE: &str = "usage: picklede [--serve [--config PATH] [--direct | --nested] [--drm-lease-stdin] [--keyboard-fd FD] [--pointer-fd FD] | --ctl COMMAND ...]";
    let first = args.next();
    let login = first.as_deref() == Some(std::ffi::OsStr::new("--greeter"));
    let serve = match first {
        None => false,
        Some(arg) if arg == "--serve" || login => true,
        Some(arg) if arg == "--network-monitor" => {
            let args: Vec<_> = args.map(|a| a.to_string_lossy().into_owned()).collect();
            return network::monitor(&args);
        }
        Some(arg) if arg == "--ctl" => {
            return ipc::cli(
                args.map(|s| s.into_string().map_err(|_| "expected UTF-8 command"))
                    .collect::<Result<Vec<_>, _>>()?,
            );
        }
        _ => return Err(USAGE.into()),
    };
    let mut native = false;
    let mut nested = false;
    let mut direct = false;
    let mut config_path = None;
    let mut keyboard_fd = None;
    let mut pointer_fd = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--nested") if !nested => nested = true,
            Some("--direct") if !direct => direct = true,
            Some("--drm-lease-stdin") if !native => native = true,
            Some("--config") if config_path.is_none() => {
                config_path = Some(std::path::PathBuf::from(args.next().ok_or(USAGE)?))
            }
            Some("--keyboard-fd" | "--pointer-fd") => {
                let slot = if arg == "--keyboard-fd" {
                    &mut keyboard_fd
                } else {
                    &mut pointer_fd
                };
                if slot.is_some() {
                    return Err(USAGE.into());
                }
                let value = args.next().ok_or(USAGE)?;
                *slot = Some(
                    value
                        .to_str()
                        .and_then(|value| value.parse::<i32>().ok())
                        .filter(|fd| *fd >= 0)
                        .ok_or("input FD must be a nonnegative integer")?,
                );
            }
            _ => return Err(USAGE.into()),
        }
    }

    // A large local wallpaper can raise glibc's dynamic mmap threshold. Later
    // decodes then leave tens of MiB in worker arenas after switching to solid.
    #[cfg(all(feature = "standalone", target_os = "linux", target_env = "gnu"))]
    if serve
        && std::env::var_os("GLIBC_TUNABLES").is_none()
        && !std::env::vars_os().any(|(key, _)| key.as_encoded_bytes().starts_with(b"MALLOC_"))
    {
        // SAFETY: configure only this compositor before starting any threads.
        // Keep the allocator's default behavior if it declines the request.
        unsafe {
            nix::libc::mallopt(nix::libc::M_MMAP_THRESHOLD, 256 * 1024);
        }
    }

    let display = Display::<ServerState>::new()?;
    if serve {
        if direct && (nested || native || keyboard_fd.is_some() || pointer_fd.is_some()) {
            return Err("--direct manages its own display and input devices".into());
        }
        if nested && (native || keyboard_fd.is_some() || pointer_fd.is_some()) {
            return Err("--nested uses the host display and seat".into());
        }
        if login {
            if !(direct || nested) || config_path.is_some() {
                return Err(USAGE.into());
            }
            greeter::check(nested)?;
        }
        run_server(
            display,
            login,
            native,
            keyboard_fd,
            pointer_fd,
            config_path,
            nested,
            direct,
        )?;
    } else {
        println!("PickleDE foundation");
    }
    Ok(())
}

fn run_server(
    display: Display<ServerState>,
    login: bool,
    native: bool,
    keyboard_fd: Option<i32>,
    pointer_fd: Option<i32>,
    config_path: Option<std::path::PathBuf>,
    nested: bool,
    direct: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let required = config_path.is_some();
    let config_path = if login {
        None
    } else {
        config_path.or_else(config::path)
    };
    #[cfg(not(feature = "standalone"))]
    if direct {
        return Err("--direct requires a standalone build".into());
    }
    #[cfg(feature = "standalone")]
    let seat = if direct {
        let seat = direct::Seat::open(if login {
            None
        } else {
            config::login_size(config_path.as_deref(), false)
        })?;
        RUNTIME_OUTPUT_SIZE
            .set(seat.size())
            .map_err(|_| "output size already set")?;
        Some(seat)
    } else {
        None
    };
    if !direct {
        configure_output_size(native, nested, config_path.as_deref())?;
    }
    let signals = Signals::new(&[Signal::SIGINT, Signal::SIGTERM, Signal::SIGHUP])?;
    let children = Signals::new(&[Signal::SIGCHLD])?;
    let mut state = ServerState::new(&display.handle())?;
    #[cfg(all(feature = "native-input", target_os = "linux"))]
    let native_inputs = {
        use native_input::{DeviceKind, inherited_device};
        let mut inputs = Vec::new();
        let mut devices = Vec::new();
        for (fd, kind) in [
            (keyboard_fd, DeviceKind::Keyboard),
            (pointer_fd, DeviceKind::Pointer),
        ] {
            if let Some(fd) = fd {
                let fd =
                    inherited_device(fd, kind).map_err(|error| format!("native input: {error}"))?;
                let device = smithay::reexports::rustix::fs::fstat(&fd)?.st_rdev;
                if devices.contains(&device) {
                    return Err("keyboard and pointer must use distinct event devices".into());
                }
                devices.push(device);
                inputs.push((fd, kind));
            }
        }
        inputs
    };
    #[cfg(not(all(feature = "native-input", target_os = "linux")))]
    if keyboard_fd.is_some() || pointer_fd.is_some() {
        return Err("native input requires Linux and the native-input Cargo feature".into());
    }
    if native {
        #[cfg(all(feature = "native-drm", target_os = "linux"))]
        {
            state.native_output = Some(
                native::NativeOutput::from_stdin()
                    .map_err(|error| format!("native DRM output: {error}"))?,
            );
            state.frame_damage = None;
            state.repaint = true;
        }
        #[cfg(not(all(feature = "native-drm", target_os = "linux")))]
        return Err("native DRM output requires Linux and the native-drm Cargo feature".into());
    }
    state.native = native;
    state.outputs(1, false)?;
    let mut event_loop = EventLoop::<(Display<ServerState>, ServerState)>::try_new()?;
    let handle = event_loop.handle();
    #[cfg(test)]
    seat_driver::attach(&handle, event_loop.get_signal())?;
    state.frames = Some(frames::FrameClock::new(
        handle.clone(),
        event_loop.get_signal(),
    ));
    #[cfg(feature = "standalone")]
    if let Some(seat) = seat {
        seat.attach(&handle, &mut state)?;
    }
    if nested {
        state.host = Some(host::attach(&handle, event_loop.get_signal())?);
        state.pointer_outside = true;
        state.repaint = true;
    }

    wallpaper::attach(&handle, &mut state)?;
    state.greeter = login;
    let mut child = None;
    let mut _control = None;
    let mut listener = None;
    if login {
        child = Some(greeter::start(&mut state, nested)?);
    } else {
        let socket = ListeningSocket::bind_auto("picklede", 0..32)?;
        let name = socket.socket_name().unwrap().to_string_lossy().into_owned();
        _control = Some(ipc::attach(&handle, &name)?);
        state.socket_name = Some(name);
        listener = Some(socket);
        state.config_path = config_path;
        state.reload(required)?;
    }
    #[cfg(feature = "standalone")]
    if direct {
        state.start_direct().map_err(std::io::Error::other)?;
    }
    if nested {
        state.start_gpu();
    }
    if state.x11.enabled == Some(true) {
        state.x11.event_loop = Some(handle.clone());
        if let Err(error) = state.start_xwayland() {
            if std::env::var("PICKLEDE_SESSION").as_deref() != Ok("1") {
                return Err(error.into());
            }
            eprintln!("XWayland unavailable: {error}");
        }
    }
    let signal = event_loop.get_signal();
    let exit = std::rc::Rc::new(std::cell::Cell::new(false));
    let success = exit.clone();
    handle.insert_source(children, move |_, _, (_, state)| {
        if let Some(child) = child.as_mut() {
            if let Ok(Some(status)) = child.try_wait() {
                success.set(status.success());
                signal.stop();
            }
            return;
        }
        state.reap();
        state.publish();
    })?;
    state.render_if_needed().map_err(std::io::Error::other)?;

    handle.insert_source(
        Generic::new(
            display.as_fd().try_clone_to_owned()?,
            Interest::READ,
            Mode::Level,
        ),
        |_, _, (display, state)| {
            display.dispatch_clients(state)?;
            // Retire an early XWayland disconnect before its closed readiness pipe can spin.
            state.check_xwayland();
            state.render_if_needed().map_err(std::io::Error::other)?;
            display.flush_clients()?;
            Ok(PostAction::Continue)
        },
    )?;

    if let Some(socket) = listener {
        handle.insert_source(
            Generic::new(socket, Interest::READ, Mode::Level),
            |_, socket, (display, state)| {
                while let Some(stream) = socket.accept()? {
                    let data = Arc::new(ClientState::default());
                    let client = display.handle().insert_client(stream, data.clone())?;
                    if let Ok(credentials) = client.get_credentials(&state.handle) {
                        let pid = credentials.pid as u32;
                        data.portal.store(
                            state
                                .plugins
                                .get("screencast")
                                .is_some_and(|p| p.child.id() == pid),
                            std::sync::atomic::Ordering::Release,
                        );
                        data.locker.store(
                            state
                                .shell
                                .locker
                                .as_ref()
                                .is_some_and(|child| child.id() == pid),
                            std::sync::atomic::Ordering::Release,
                        );
                        data.ime.store(
                            state
                                .plugins
                                .get("input-method")
                                .is_some_and(|p| p.child.id() == pid),
                            std::sync::atomic::Ordering::Release,
                        );
                    }
                }
                Ok(PostAction::Continue)
            },
        )?;
    }
    #[cfg(all(feature = "native-input", target_os = "linux"))]
    for (fd, kind) in native_inputs {
        let mut reader = native_input::Reader::new(kind);
        handle.insert_source(
            Generic::new(fd, Interest::READ, Mode::Level),
            move |_, fd, (display, state)| {
                reader.read_ready(fd.as_fd(), state)?;
                state.render_if_needed().map_err(std::io::Error::other)?;
                display.flush_clients()?;
                Ok(PostAction::Continue)
            },
        )?;
    }

    let stop = event_loop.get_signal();
    handle.insert_source(
        calloop::timer::Timer::from_duration(std::time::Duration::from_secs(1)),
        move |_, _, (display, state)| {
            if !login {
                state.idle();
            }
            #[cfg(feature = "standalone")]
            state.check_outputs();
            if !login {
                state.check_xwayland();
                state.start_login_apps();
                state.recover_services(Instant::now());
                state.clipboard.x11.expire();
            }
            if state.repaint || (!state.shell.locked && state.clipboard.x11.source_closed()) {
                if let Err(e) = state.render_if_needed() {
                    eprintln!("idle: {e}")
                }
                let _ = display.flush_clients();
            }
            calloop::timer::TimeoutAction::ToDuration(std::time::Duration::from_secs(1))
        },
    )?;
    handle.insert_source(signals, move |_, _, _| stop.stop())?;

    if !login {
        println!("WAYLAND_DISPLAY={}", state.socket_name.as_ref().unwrap());
        std::io::stdout().flush()?;
        // Only the login entry opts into the first-run guide. Never show it on reload.
        if std::env::var("PICKLEDE_FIRST_LOGIN").as_deref() == Ok("1")
            && std::env::var("PICKLEDE_SESSION").as_deref() == Ok("1")
            && std::env::var("PICKLEDE_AUTOSTART").as_deref() == Ok("1")
            && std::env::var_os("PICKLEDE_PREVIEW_DIR").is_none()
            && let Err(error) = state.command("exec picklede-preferences --welcome-login")
        {
            eprintln!("Welcome guide: {error}");
        }
        // Start user-selected applications only once per login, never on config reload.
        state.pending_startup = std::env::var("PICKLEDE_SESSION").as_deref() == Ok("1")
            && std::env::var("PICKLEDE_AUTOSTART").as_deref() == Ok("1")
            && std::env::var_os("PICKLEDE_PREVIEW_DIR").is_none()
            && state.config.startup;
        state.start_login_apps();
    }
    let mut runtime = (display, state);
    event_loop.run(None, &mut runtime, |_runtime| {
        #[cfg(feature = "standalone")]
        {
            let (display, state) = _runtime;
            if let Some(direct) = &state.direct {
                if (state.repaint || direct.scanout)
                    && let Err(error) = state.render_if_needed()
                {
                    eprintln!("PickleDE console: {error}");
                }
                if let Err(e) = display.flush_clients() {
                    eprintln!("PickleDE flush: {e}");
                }
            }
        }
    })?;
    if login && !exit.get() {
        return Err("greeter stopped without handoff".into());
    }
    if runtime.1.host.is_some_and(|host| host.configure_timed_out) {
        return Err("Wayland parent initial configure timed out after 8s".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/support/xdg_client.rs"]
mod xdg_client;

#[cfg(test)]
mod input_tests;

#[cfg(test)]
mod layout_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::backend::renderer::ExportMem;
    use smithay::backend::renderer::utils::with_renderer_surface_state;
    use smithay::wayland::{compositor::with_states, shell::xdg::XdgToplevelSurfaceData};
    use std::os::unix::net::UnixStream;
    use wayland_client::Connection;
    use xdg_client::{WINDOW_PIXELS, WINDOW_SIZE, XdgClient};

    pub(super) fn assert_framebuffer(state: &mut ServerState, mapped: bool) {
        let target = state.renderer.bind(&mut state.framebuffer).unwrap();
        let mapping = state
            .renderer
            .copy_framebuffer(
                &target,
                Rectangle::from_size(OUTPUT_SIZE.into()),
                Fourcc::Argb8888,
            )
            .unwrap();
        let pixels = state.renderer.map_texture(&mapping).unwrap();
        assert_eq!(pixels.len(), (OUTPUT_SIZE.0 * OUTPUT_SIZE.1 * 4) as usize);
        assert!(ServerState::framebuffer_bytes(&mut state.framebuffer, (1, 1)).is_err());
        let presented =
            ServerState::framebuffer_bytes(&mut state.framebuffer, OUTPUT_SIZE).unwrap();
        assert!(
            pixels == presented,
            "presented frame differs from renderer export"
        );
        for (index, pixel) in pixels.chunks_exact(4).enumerate() {
            let x = index % OUTPUT_SIZE.0 as usize;
            let y = index / OUTPUT_SIZE.0 as usize;
            let expected = if mapped && x < WINDOW_SIZE.0 as usize && y < WINDOW_SIZE.1 as usize {
                WINDOW_PIXELS[y * WINDOW_SIZE.0 as usize + x]
            } else {
                0xff000000
            };
            assert_eq!(
                u32::from_ne_bytes(pixel.try_into().unwrap()),
                expected,
                "pixel ({x}, {y})"
            );
        }
    }

    pub(super) fn roundtrip(
        client: &mut XdgClient,
        display: &mut Display<ServerState>,
        state: &mut ServerState,
    ) {
        client.roundtrip(|| {
            display.dispatch_clients(state).unwrap();
            state.render_if_needed().unwrap();
            display.flush_clients().unwrap();
        });
    }

    #[test]
    fn toplevel_state_follows_client_lifecycle() {
        let mut display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let (server, client) = UnixStream::pair().unwrap();
        display
            .handle()
            .insert_client(server, Arc::new(ClientState::default()))
            .unwrap();
        let mut client = XdgClient::new(Connection::from_socket(client).unwrap());

        roundtrip(&mut client, &mut display, &mut state);
        assert!(state.xdg_shell.toplevel_surfaces().is_empty());
        client.discover_globals();
        roundtrip(&mut client, &mut display, &mut state);
        let surface = client.create_surface();
        roundtrip(&mut client, &mut display, &mut state);
        assert!(state.xdg_shell.toplevel_surfaces().is_empty());

        let (xdg_surface, toplevel) = client.create_toplevel(&surface);
        toplevel.set_maximized();
        toplevel.unset_maximized();
        toplevel.set_fullscreen(None);
        roundtrip(&mut client, &mut display, &mut state);
        assert_eq!(state.xdg_shell.toplevel_surfaces().len(), 1);
        assert!(client.configure_serials().is_empty());
        assert_eq!(client.toplevel_configures(), 0);

        surface.commit();
        roundtrip(&mut client, &mut display, &mut state);
        assert_eq!(client.configure_serials().len(), 1);
        assert_eq!(client.toplevel_configures(), 1);
        let serial = client.configure_serials()[0];
        xdg_surface.ack_configure(serial);
        roundtrip(&mut client, &mut display, &mut state);
        with_states(
            state.xdg_shell.toplevel_surfaces()[0].wl_surface(),
            |states| {
                let data = states
                    .data_map
                    .get::<XdgToplevelSurfaceData>()
                    .unwrap()
                    .lock()
                    .unwrap();
                assert!(data.configured);
                assert_eq!(data.configure_serial, Some(serial.into()));
            },
        );

        toplevel.destroy();
        roundtrip(&mut client, &mut display, &mut state);
        assert!(state.xdg_shell.toplevel_surfaces().is_empty());
        xdg_surface.destroy();
        surface.destroy();
        roundtrip(&mut client, &mut display, &mut state);
        assert!(state.xdg_shell.toplevel_surfaces().is_empty());
    }

    #[test]
    fn buffer_before_configure_ack_is_not_rendered() {
        let mut display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let (server, client) = UnixStream::pair().unwrap();
        display
            .handle()
            .insert_client(server, Arc::new(ClientState::default()))
            .unwrap();
        let connection = Connection::from_socket(client).unwrap();
        let mut client = XdgClient::new(connection.clone());
        client.discover_globals();
        roundtrip(&mut client, &mut display, &mut state);
        let surface = client.create_surface();
        let (_xdg_surface, _toplevel) = client.create_toplevel(&surface);
        surface.commit();
        roundtrip(&mut client, &mut display, &mut state);
        assert_eq!(client.configure_serials().len(), 1);

        // Deliberately submit pixels without acknowledging the configure.
        let buffer = client.create_buffer();
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, WINDOW_SIZE.0, WINDOW_SIZE.1);
        surface.commit();
        connection.flush().unwrap();
        display.dispatch_clients(&mut state).unwrap();
        assert!(
            with_renderer_surface_state(
                state.xdg_shell.toplevel_surfaces()[0].wl_surface(),
                |state| state.buffer().is_some(),
            )
            .unwrap()
        );
        state.render_if_needed().unwrap();
        assert_framebuffer(&mut state, false);
    }

    #[test]
    fn output_setup_defers_the_cpu_framebuffer_until_the_first_pixman_frame() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        state.outputs(2, false).unwrap();
        assert_eq!(
            (state.framebuffer.width(), state.framebuffer.height()),
            (1, 1)
        );
        assert!(state.frame_damage.is_none());
        assert!(state.render_if_needed().unwrap());
        let size = (OUTPUT_SIZE.0 * 2, OUTPUT_SIZE.1);
        assert!(ServerState::framebuffer_bytes(&mut state.framebuffer, size).is_ok());
        assert!(!state.render_if_needed().unwrap());
    }

    #[test]
    fn shm_window_renders_and_unmaps_to_background() {
        let mut display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let (server, client) = UnixStream::pair().unwrap();
        display
            .handle()
            .insert_client(server, Arc::new(ClientState::default()))
            .unwrap();
        let mut client = XdgClient::new(Connection::from_socket(client).unwrap());
        assert!(state.render_if_needed().unwrap());
        assert_framebuffer(&mut state, false);

        client.discover_globals();
        roundtrip(&mut client, &mut display, &mut state);
        let surface = client.create_surface();
        let (xdg_surface, toplevel) = client.create_toplevel(&surface);
        surface.commit();
        roundtrip(&mut client, &mut display, &mut state);
        xdg_surface.ack_configure(client.configure_serials()[0]);
        let buffer = client.create_buffer();
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, WINDOW_SIZE.0, WINDOW_SIZE.1);
        client.request_frame(&surface);
        surface.commit();
        roundtrip(&mut client, &mut display, &mut state);
        assert_eq!(client.frames(), 1);
        assert_framebuffer(&mut state, true);

        surface.attach(None, 0, 0);
        surface.commit();
        roundtrip(&mut client, &mut display, &mut state);
        assert_framebuffer(&mut state, false);
        assert_eq!(client.released_buffers(), 1);
        assert_eq!(client.configure_serials().len(), 1);

        surface.commit();
        roundtrip(&mut client, &mut display, &mut state);
        assert_eq!(client.configure_serials().len(), 2);
        xdg_surface.ack_configure(client.configure_serials()[1]);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, WINDOW_SIZE.0, WINDOW_SIZE.1);
        client.request_frame(&surface);
        surface.commit();
        roundtrip(&mut client, &mut display, &mut state);
        assert_eq!(client.frames(), 2);
        assert_framebuffer(&mut state, true);

        toplevel.destroy();
        roundtrip(&mut client, &mut display, &mut state);
        assert_framebuffer(&mut state, false);
        xdg_surface.destroy();
        surface.destroy();
        roundtrip(&mut client, &mut display, &mut state);
        assert!(state.xdg_shell.toplevel_surfaces().is_empty());
        assert_framebuffer(&mut state, false);
        assert_eq!(client.released_buffers(), 2);
        buffer.destroy();
    }
}

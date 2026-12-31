use std::{os::unix::net::UnixStream, sync::Arc};

use smithay::{
    backend::{
        allocator::Fourcc,
        input::ButtonState,
        renderer::{Bind, ExportMem},
    },
    reexports::wayland_server::Display,
    utils::Rectangle,
};
use wayland_client::{
    Connection,
    protocol::{wl_buffer, wl_pointer, wl_surface},
};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel};

use crate::{
    ClientState, OUTPUT_SIZE, ServerState,
    tests::roundtrip,
    xdg_client::{InputEvent, XdgClient},
};

struct Window {
    client: XdgClient,
    surface: wl_surface::WlSurface,
    shell: xdg_surface::XdgSurface,
    role: xdg_toplevel::XdgToplevel,
    buffer: Option<wl_buffer::WlBuffer>,
    acknowledged: usize,
}

impl Window {
    fn new(display: &mut Display<ServerState>, state: &mut ServerState) -> Self {
        let (server, client) = UnixStream::pair().unwrap();
        display
            .handle()
            .insert_client(server, Arc::new(ClientState::default()))
            .unwrap();
        let mut client = XdgClient::new(Connection::from_socket(client).unwrap());
        client.discover_globals();
        for _ in 0..3 {
            roundtrip(&mut client, display, state);
        }
        let surface = client.create_surface();
        let (shell, role) = client.create_toplevel(&surface);
        roundtrip(&mut client, display, state);
        assert!(client.configure_serials().is_empty());
        surface.commit();
        roundtrip(&mut client, display, state);
        for edge in [
            xdg_toplevel::State::TiledLeft,
            xdg_toplevel::State::TiledRight,
            xdg_toplevel::State::TiledTop,
            xdg_toplevel::State::TiledBottom,
        ] {
            assert!(client.toplevel_states().contains(&(edge as u32)));
        }
        assert_eq!(client.toplevel_states().len(), 4);
        Self {
            client,
            surface,
            shell,
            role,
            buffer: None,
            acknowledged: 0,
        }
    }

    fn paint(
        &mut self,
        display: &mut Display<ServerState>,
        state: &mut ServerState,
        color: u32,
        padding: i32,
    ) {
        roundtrip(&mut self.client, display, state);
        let size = self.client.latest_size();
        let serials = self.client.configure_serials();
        if serials.len() > self.acknowledged {
            self.shell.ack_configure(*serials.last().unwrap());
            self.acknowledged = serials.len();
        }
        self.shell
            .set_window_geometry(padding, padding, size.0, size.1);
        let buffer = self
            .client
            .create_solid_buffer((size.0 + padding * 2, size.1 + padding * 2), color);
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        self.client.request_frame(&self.surface);
        self.surface.commit();
        roundtrip(&mut self.client, display, state);
        if let Some(old) = self.buffer.replace(buffer) {
            old.destroy();
        }
    }
}

fn assert_columns(state: &mut ServerState, columns: &[(usize, u32)]) {
    assert_eq!(
        columns.iter().map(|(width, _)| width).sum::<usize>(),
        OUTPUT_SIZE.0 as usize
    );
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
    for (index, pixel) in pixels.chunks_exact(4).enumerate() {
        let mut x = index % OUTPUT_SIZE.0 as usize;
        let expected = columns
            .iter()
            .find_map(|&(width, color)| {
                if x < width {
                    Some(color)
                } else {
                    x -= width;
                    None
                }
            })
            .unwrap();
        assert_eq!(
            u32::from_ne_bytes(pixel.try_into().unwrap()),
            expected,
            "pixel {index}"
        );
    }
}

#[test]
fn partial_damage_matches_full_render_and_preserves_frame_callbacks() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state);
    window.paint(&mut display, &mut state, 0xff282019, 0);
    let (w, h) = OUTPUT_SIZE;
    let mut pixels = vec![0xff282019; (w * h) as usize];
    for y in 42..46 {
        pixels[(y * w + 117) as usize..(y * w + 123) as usize].fill(0xffd19c61);
    }
    let buffer = window.client.create_pixels_buffer(OUTPUT_SIZE, &pixels);
    window.surface.attach(Some(&buffer), 0, 0);
    window.surface.damage_buffer(117, 42, 6, 4);
    window.surface.commit();
    roundtrip(&mut window.client, &mut display, &mut state);
    let bytes = |state: &mut ServerState| {
        ServerState::framebuffer_bytes(&mut state.framebuffer, OUTPUT_SIZE)
            .unwrap()
            .to_vec()
    };
    let partial = bytes(&mut state);
    assert!(
        partial
            .chunks_exact(4)
            .zip(pixels)
            .all(|(p, v)| p == v.to_ne_bytes())
    );
    // Crop across both edges of the dirty area. The source stride is a full output.
    let mut png = Vec::new();
    state
        .screenshot("screenshot 115 41 10 6")
        .unwrap()
        .png(&mut png)
        .unwrap();
    let mut rgb = [0; 10 * 6 * 3];
    png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap()
        .next_frame(&mut rgb)
        .unwrap();
    for (index, pixel) in rgb.chunks_exact(3).enumerate() {
        let changed = (2..8).contains(&(index % 10)) && (1..5).contains(&(index / 10));
        assert_eq!(
            pixel,
            if changed {
                [0xd1, 0x9c, 0x61]
            } else {
                [0x28, 0x20, 0x19]
            }
        );
    }
    let count = window.client.frames();
    window.client.request_frame(&window.surface);
    window.surface.commit();
    roundtrip(&mut window.client, &mut display, &mut state);
    assert_eq!(window.client.frames(), count + 1);
    assert!(bytes(&mut state) == partial);
    state.frame_damage = None;
    state.repaint = true;
    state.render_if_needed().unwrap();
    assert!(bytes(&mut state) == partial);
    state.shell.blank = true;
    state.repaint = true;
    state.render_if_needed().unwrap();
    crate::tests::assert_framebuffer(&mut state, false);
    assert!(state.frame_damage.is_none());
    state.shell.blank = false;
    state.repaint = true;
    state.render_if_needed().unwrap();
    assert!(bytes(&mut state) == partial);
}

#[test]
fn headless_workload_tabbed_cursor() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let config = tempfile::NamedTempFile::new().unwrap();
    state.config_path = Some(config.path().to_owned());
    std::fs::write(config.path(), "default_layout='tabbed'\nfocus_on_map=true").unwrap();
    state.reload(true).unwrap();
    let mut editor = Window::new(&mut display, &mut state);
    editor.paint(&mut display, &mut state, 0xff524436, 0);
    let mut terminal = Window::new(&mut display, &mut state);
    terminal.role.set_title("Terminal".into());
    let base = 0xff282019;
    let ink = 0xffe6b786;
    terminal.paint(&mut display, &mut state, base, 0);
    assert_eq!(state.headers.len(), 2);
    let (w, h) = terminal.client.latest_size();
    let (x, y) = (w - 32, h - 42);
    let mut pixels = vec![base; (w * h) as usize];
    for row in y..y + 18 {
        pixels[(row * w + x) as usize..(row * w + x + 8) as usize].fill(ink);
    }
    let on = terminal.client.create_pixels_buffer((w, h), &pixels);
    let off = terminal.buffer.as_ref().unwrap();
    let initial_frames = terminal.client.frames();
    let initial_releases = terminal.client.released_buffers();
    let offset = ((state.tiles[0].rect.loc.y + y) * OUTPUT_SIZE.0 + x) as usize * 4;
    #[cfg(target_os = "linux")]
    let thread_ns = || {
        use smithay::reexports::rustix::time::{ClockId, clock_gettime};
        std::time::Duration::try_from(clock_gettime(ClockId::ThreadCPUTime))
            .unwrap()
            .as_nanos()
    };
    #[cfg(target_os = "linux")]
    let mut costs = Vec::with_capacity(64);
    for i in 0..72 {
        let (buffer, color) = if i % 2 == 0 { (&on, ink) } else { (off, base) };
        #[cfg(target_os = "linux")]
        let start = thread_ns();
        terminal.surface.attach(Some(buffer), 0, 0);
        terminal.surface.damage_buffer(x, y, 8, 18);
        terminal.client.request_frame(&terminal.surface);
        terminal.surface.commit();
        roundtrip(&mut terminal.client, &mut display, &mut state);
        #[cfg(target_os = "linux")]
        if i >= 8 {
            costs.push(thread_ns() - start);
        }
        assert_eq!(terminal.client.frames(), initial_frames + i + 1);
        assert_eq!(terminal.client.released_buffers(), initial_releases + i + 1);
        let bytes = ServerState::framebuffer_bytes(&mut state.framebuffer, OUTPUT_SIZE).unwrap();
        assert_eq!(bytes[offset..offset + 4], color.to_ne_bytes());
    }
    #[cfg(target_os = "linux")]
    {
        costs.sort_unstable();
        println!(
            "headless tabbed cursor: 64 updates, thread CPU median {:.1} us, p95 {:.1} us",
            costs[31] as f64 / 1000.,
            costs[60] as f64 / 1000.
        );
    }
    let partial = ServerState::framebuffer_bytes(&mut state.framebuffer, OUTPUT_SIZE)
        .unwrap()
        .to_vec();
    state.frame_damage = None;
    state.repaint = true;
    state.render_if_needed().unwrap();
    assert!(
        ServerState::framebuffer_bytes(&mut state.framebuffer, OUTPUT_SIZE).unwrap() == partial
    );
}

#[test]
fn headless_workload_distant_damage() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state);
    let base = 0xff302724;
    let ink = 0xffe6b786;
    window.paint(&mut display, &mut state, base, 0);
    let (w, h) = OUTPUT_SIZE;
    let corners = [(16, 16), (w - 24, h - 34)];
    let mut pixels = vec![base; (w * h) as usize];
    for (x, y) in corners {
        for row in y..y + 18 {
            pixels[(row * w + x) as usize..(row * w + x + 8) as usize].fill(ink);
        }
    }
    let on = window.client.create_pixels_buffer(OUTPUT_SIZE, &pixels);
    let off = window.buffer.as_ref().unwrap();
    let frames = window.client.frames();
    let released = window.client.released_buffers();
    #[cfg(target_os = "linux")]
    let cpu = || {
        use smithay::reexports::rustix::time::{ClockId, clock_gettime};
        std::time::Duration::try_from(clock_gettime(ClockId::ThreadCPUTime)).unwrap()
    };
    #[cfg(target_os = "linux")]
    let mut samples = Vec::with_capacity(64);
    for i in 0..73 {
        let (buffer, color) = if i % 2 == 0 { (&on, ink) } else { (off, base) };
        #[cfg(target_os = "linux")]
        let start = cpu();
        window.surface.attach(Some(buffer), 0, 0);
        for (x, y) in corners {
            window.surface.damage_buffer(x, y, 8, 18);
        }
        window.client.request_frame(&window.surface);
        window.surface.commit();
        roundtrip(&mut window.client, &mut display, &mut state);
        #[cfg(target_os = "linux")]
        if i >= 9 {
            samples.push(cpu() - start);
        }
        assert_eq!(window.client.frames(), frames + i + 1);
        assert_eq!(window.client.released_buffers(), released + i + 1);
        let bytes = ServerState::framebuffer_bytes(&mut state.framebuffer, OUTPUT_SIZE).unwrap();
        for (x, y) in corners {
            let offset = (y * w + x) as usize * 4;
            assert_eq!(bytes[offset..offset + 4], color.to_ne_bytes());
        }
    }
    #[cfg(target_os = "linux")]
    {
        samples.sort_unstable();
        println!(
            "headless distant damage: 64 updates, thread CPU median {:.1} us, p95 {:.1} us",
            samples[31].as_secs_f64() * 1e6,
            samples[60].as_secs_f64() * 1e6
        );
    }
    let result = ServerState::framebuffer_bytes(&mut state.framebuffer, OUTPUT_SIZE).unwrap();
    assert!(
        result
            .chunks_exact(4)
            .zip(pixels)
            .all(|(p, v)| p == v.to_ne_bytes())
    );
}

#[test]
fn headless_workload_stacked_title_textures() {
    use smithay::backend::renderer::Texture;
    use std::hash::{DefaultHasher, Hasher};
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let config = tempfile::NamedTempFile::new().unwrap();
    state.config_path = Some(config.path().to_owned());
    std::fs::write(config.path(), "default_layout='stacked'\ntab_height=28").unwrap();
    state.reload(true).unwrap();
    let mut windows = Vec::new();
    for title in [
        "Terminal",
        "檔案",
        "Editor — 日記",
        "Café",
        "עברית",
        "Notes",
        "桌面設定",
        "Files",
        "Browser",
        "🖼 Photo",
        "Long title",
        "Calendar",
    ] {
        let mut window = Window::new(&mut display, &mut state);
        window.role.set_title(if title == "Long title" {
            title.repeat(30)
        } else {
            title.into()
        });
        window.paint(&mut display, &mut state, 0xff342719, 0);
        windows.push(window);
    }
    assert_eq!(state.tab_labels.len(), windows.len());
    let bytes: u32 = state
        .tab_labels
        .values()
        .map(|label| label.texture.width() * label.texture.height() * 4)
        .sum();
    let mut hash = DefaultHasher::new();
    hash.write(ServerState::framebuffer_bytes(&mut state.framebuffer, OUTPUT_SIZE).unwrap());
    let full: i32 = state
        .headers
        .iter()
        .map(|(_, rect, _)| (rect.size.w - 1) * (rect.size.h - 1) * 4)
        .sum();
    assert!(bytes < full as u32 / 2);
    println!(
        "headless stacked titles: {} labels, {} texture bytes, frame {:016x}",
        windows.len(),
        bytes,
        hash.finish()
    );
    state.command("workspace 2").unwrap();
    state.render_if_needed().unwrap();
    assert!(state.tab_labels.is_empty());
}

#[test]
fn small_overlay_updates_preserve_tab_titles_and_selection_marks() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state);
    window.role.set_title("First".into());
    window.paint(&mut display, &mut state, 0xff382d20, 0);
    state.command("layout tabbed").unwrap();
    let mut second = Window::new(&mut display, &mut state);
    second.role.set_title("Selected".into());
    second.paint(&mut display, &mut state, 0xff763f20, 0);
    assert_eq!(state.headers.len(), 2);
    let surface = second.client.create_surface();
    let _panel = second.client.panel(&surface, true);
    roundtrip(&mut second.client, &mut display, &mut state);
    let size = (OUTPUT_SIZE.0, 30);
    let mut pixels = vec![0x80342815; (size.0 * size.1) as usize];
    let base = second.client.create_pixels_buffer(size, &pixels);
    surface.attach(Some(&base), 0, 0);
    surface.damage_buffer(0, 0, size.0, size.1);
    surface.commit();
    roundtrip(&mut second.client, &mut display, &mut state);
    let bytes = |state: &mut ServerState| {
        ServerState::framebuffer_bytes(&mut state.framebuffer, OUTPUT_SIZE)
            .unwrap()
            .to_vec()
    };
    let before = bytes(&mut state);
    let (_, rect, _) = state.headers.iter().find(|(_, _, active)| *active).unwrap();
    let x = rect.loc.x + rect.size.w / 2 - 3;
    let (_, other, _) = state
        .headers
        .iter()
        .find(|(_, _, active)| !*active)
        .unwrap();
    let other_x = other.loc.x + other.size.w / 2 - 3;
    for row in 4..18 {
        pixels[(row * size.0 + x) as usize..(row * size.0 + x + 6) as usize].fill(0x804c6651);
        let start = (row * size.0 + other_x) as usize;
        pixels[start..start + 6].fill(0x80434213);
    }
    let update = second.client.create_pixels_buffer(size, &pixels);
    surface.attach(Some(&update), 0, 0);
    surface.damage_buffer(x, 4, 6, 14);
    surface.damage_buffer(other_x, 4, 6, 14);
    surface.damage_buffer(other_x + 2, 7, 4, 6);
    surface.commit();
    roundtrip(&mut second.client, &mut display, &mut state);
    let partial = bytes(&mut state);
    assert!(partial != before);
    state.frame_damage = None;
    state.repaint = true;
    state.render_if_needed().unwrap();
    assert!(bytes(&mut state) == partial);
    surface.attach(Some(&base), 0, 0);
    surface.damage_buffer(x, 4, 6, 14);
    surface.damage_buffer(other_x, 4, 6, 14);
    surface.commit();
    roundtrip(&mut second.client, &mut display, &mut state);
    assert!(bytes(&mut state) == before);
}

#[test]
fn real_windows_tile_reflow_and_clip_with_matching_input_coordinates() {
    const RED: u32 = 0xffff0000;
    const BLUE: u32 = 0xff0000ff;
    const GREEN: u32 = 0xff00ff00;
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut first = Window::new(&mut display, &mut state);
    assert_eq!(first.client.latest_size(), OUTPUT_SIZE);
    first.paint(&mut display, &mut state, RED, 0);
    assert_columns(&mut state, &[(1280, RED)]);

    let mut second = Window::new(&mut display, &mut state);
    assert_eq!(second.client.latest_size(), (640, 720));
    assert_eq!(state.tiles.len(), 1, "unmapped role reserved a tile");
    assert_columns(&mut state, &[(1280, RED)]);
    second.paint(&mut display, &mut state, BLUE, 4);
    roundtrip(&mut first.client, &mut display, &mut state);
    assert_eq!(first.client.latest_size(), (640, 720));
    assert_columns(&mut state, &[(640, RED), (640, BLUE)]);
    let count = second.client.configure_serials().len();
    second.paint(&mut display, &mut state, BLUE, 4);
    assert_eq!(
        second.client.configure_serials().len(),
        count,
        "unchanged tile resent configure"
    );
    first.client.take_input_events();
    second.client.take_input_events();
    state.pointer_motion((641.0, 1.0).into(), 1);
    state.pointer_button(0x110, ButtonState::Pressed, 2);
    state.pointer_button(0x110, ButtonState::Released, 3);
    roundtrip(&mut second.client, &mut display, &mut state);
    let events = second.client.take_input_events();
    assert!(events.contains(&InputEvent::PointerEnter(second.surface.clone(), 5.0, 5.0)));
    assert!(events.contains(&InputEvent::Button(0x110, wl_pointer::ButtonState::Pressed)));
    state.pointer_motion((639.0, 1.0).into(), 4);
    roundtrip(&mut first.client, &mut display, &mut state);
    assert!(
        first
            .client
            .take_input_events()
            .contains(&InputEvent::PointerEnter(first.surface.clone(), 639.0, 1.0))
    );

    let mut third = Window::new(&mut display, &mut state);
    assert_eq!(third.client.latest_size(), (427, 720));
    third.paint(&mut display, &mut state, GREEN, 0);
    roundtrip(&mut first.client, &mut display, &mut state);
    roundtrip(&mut second.client, &mut display, &mut state);
    assert_eq!(first.client.latest_size(), (426, 720));
    assert_eq!(second.client.latest_size(), (427, 720));
    assert_columns(&mut state, &[(426, RED), (427, BLUE), (427, GREEN)]);

    third.surface.attach(None, 0, 0);
    third.surface.commit();
    roundtrip(&mut third.client, &mut display, &mut state);
    first.paint(&mut display, &mut state, RED, 0);
    second.paint(&mut display, &mut state, BLUE, 4);
    assert_columns(&mut state, &[(640, RED), (640, BLUE)]);
    third.surface.commit();
    roundtrip(&mut third.client, &mut display, &mut state);
    third.paint(&mut display, &mut state, GREEN, 0);
    assert_columns(&mut state, &[(426, RED), (427, BLUE), (427, GREEN)]);
    third.role.destroy();
    roundtrip(&mut third.client, &mut display, &mut state);
    assert_columns(&mut state, &[(640, RED), (640, BLUE)]);

    state.pointer_motion((641.0, 1.0).into(), 5);
    state.pointer_button(0x110, ButtonState::Pressed, 6);
    roundtrip(&mut second.client, &mut display, &mut state);
    second.client.take_input_events();
    first.client.disconnect();
    second.paint(&mut display, &mut state, BLUE, 4);
    assert_eq!(second.client.latest_size(), OUTPUT_SIZE);
    assert_columns(&mut state, &[(1280, BLUE)]);
    assert!(state.pointer.is_grabbed());
    state.pointer_motion((642.0, 2.0).into(), 7);
    state.pointer_button(0x110, ButtonState::Released, 8);
    roundtrip(&mut second.client, &mut display, &mut state);
    let events = second.client.take_input_events();
    assert!(events.contains(&InputEvent::Motion(646.0, 6.0)));
    assert!(events.contains(&InputEvent::Button(
        0x110,
        wl_pointer::ButtonState::Released
    )));
    assert!(!state.pointer.is_grabbed());
    second.client.disconnect();
    display.dispatch_clients(&mut state).unwrap();
    state.render_if_needed().unwrap();
    assert!(state.tiles.is_empty());
    assert_columns(&mut state, &[(1280, 0xff000000)]);
}

#[test]
fn split_commands_resize_move_and_restore_focus() {
    use crate::{
        space::{Space, parse},
        tree::Rect,
    };
    let mut space = Space::default();
    let area = Rect::from_size(OUTPUT_SIZE.into());
    let apply = |space: &mut Space, text: &str| {
        space
            .apply(
                parse(&text.split_whitespace().collect::<Vec<_>>()).unwrap(),
                area,
            )
            .unwrap();
    };
    space.insert(1);
    apply(&mut space, "split horizontal");
    space.insert(2);
    apply(&mut space, "split vertical");
    space.insert(3);
    assert_eq!(
        space.scene(area).windows,
        vec![
            (1, Rect::new((0, 0).into(), (640, 720).into())),
            (2, Rect::new((640, 0).into(), (640, 360).into())),
            (3, Rect::new((640, 360).into(), (640, 360).into())),
        ]
    );
    apply(&mut space, "resize up 80");
    let scene = space.scene(area);
    assert_eq!(scene.windows[1].1.size.h, 280);
    assert_eq!(scene.windows[2].1.size.h, 440);
    apply(&mut space, "focus left");
    assert_eq!(space.focus, Some(1));
    apply(&mut space, "move right");
    assert_eq!(
        space.scene(area).windows[2],
        (1, Rect::new((0, 480).into(), (1280, 240).into()))
    );
    apply(&mut space, "layout tabbed");
    assert_eq!(space.scene(area).headers.len(), 3);
    apply(&mut space, "focus left");
    assert_eq!(space.scene(area).windows[0].0, 3);
    apply(&mut space, "layout stacked");
    apply(&mut space, "focus up");
    assert_eq!(
        space.scene(area).windows,
        vec![(2, Rect::new((0, 54).into(), (1280, 666).into()))]
    );
    apply(&mut space, "floating");
    apply(&mut space, "move 50 20");
    apply(&mut space, "resize -10 80");
    let saved = space.scene(area).windows;
    assert_eq!(
        saved[1],
        (2, Rect::new((370, 200).into(), (630, 440).into()))
    );
    apply(&mut space, "fullscreen");
    assert_eq!(space.scene(area).windows, vec![(2, area)]);
    apply(&mut space, "fullscreen");
    assert_eq!(space.scene(area).windows, saved);
    apply(&mut space, "scratchpad hide");
    assert_ne!(space.focus, Some(2));
    assert!(space.hidden(2));
    apply(&mut space, "scratchpad show");
    assert_eq!(space.focus, Some(2));
    assert_eq!(space.scene(area).windows, saved);
    apply(&mut space, "floating");
    assert!(!space.floating(2));
}

#[test]
fn opening_frame_uses_the_mapped_size_before_the_first_buffer() {
    for (app, title, expected, tiled, expanded) in [
        ("org.picklede.Welcome", "Welcome", (796, 556), false, false),
        (
            "org.picklede.Preferences",
            "PickleDE Settings",
            (1256, 666),
            true,
            false,
        ),
        ("org.example.Tool", "Tool", (476, 316), false, false),
        ("org.example.Editor", "Editor", (1256, 666), true, false),
    ] {
        let mut display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let profile: crate::config::Config =
            toml::from_str(include_str!("../session/config.toml")).unwrap();
        state.config.rules = profile.rules;
        state.config.rules.push(crate::placement::Rule {
            app_id: "org.example.Tool*".into(),
            floating: true,
            floating_size: Some([480, 320]),
            ..Default::default()
        });
        state.config.effects = crate::config::Effects {
            border: 2,
            border_style: Some(crate::config::BorderStyle::Thin3d),
            outer_gap: 10,
            animation: crate::config::Animation::SlideUp,
            ..Default::default()
        };
        state.desktop.current_mut().effects = state.config.effects;
        let (server, socket) = UnixStream::pair().unwrap();
        display
            .handle()
            .insert_client(server, Arc::new(ClientState::default()))
            .unwrap();
        let mut client = XdgClient::new(Connection::from_socket(socket).unwrap());
        client.discover_globals();
        roundtrip(&mut client, &mut display, &mut state);
        let bar = client.create_surface();
        let _panel = client.panel(&bar, false);
        roundtrip(&mut client, &mut display, &mut state);
        let pixels = client.create_solid_buffer((1280, 30), 0xff334455);
        bar.attach(Some(&pixels), 0, 0);
        bar.commit();
        roundtrip(&mut client, &mut display, &mut state);

        let surface = client.create_surface();
        let (shell, role) = client.create_toplevel(&surface);
        role.set_app_id(app.into());
        role.set_title(title.into());
        surface.commit();
        roundtrip(&mut client, &mut display, &mut state);
        assert_eq!(client.latest_size(), expected, "{app}");
        assert_eq!(
            client
                .toplevel_states()
                .contains(&(xdg_toplevel::State::TiledTop as u32)),
            tiled,
            "{app}"
        );
        assert_eq!(
            client
                .toplevel_states()
                .contains(&(xdg_toplevel::State::Maximized as u32)),
            expanded,
            "{app}"
        );
        assert!(state.windows.is_empty() && state.placement.members.is_empty());
        assert_eq!(state.desktop.current().focus, None);
        shell.ack_configure(client.configure_serials()[0]);
        let buffer = client.create_solid_buffer(expected, 0xff335599);
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        roundtrip(&mut client, &mut display, &mut state);
        assert_eq!(state.tiles[0].rect.size, expected.into(), "{app}");
        assert_eq!(client.latest_size(), expected, "{app}");
    }
}

#[test]
fn fullscreen_before_mapping_respects_regions_and_resets_on_unmap() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.outputs(2, false).unwrap();
    state.config = toml::from_str(
        r#"
[regions]
movie = [400,25,620,490]
[[rules]]
app_id = "Player"
workspace = 2
output = 2
region = "movie"
lock = true
"#,
    )
    .unwrap();
    let (server, socket) = UnixStream::pair().unwrap();
    display
        .handle()
        .insert_client(server, Arc::new(ClientState::default()))
        .unwrap();
    let mut client = XdgClient::new(Connection::from_socket(socket).unwrap());
    client.discover_globals();
    roundtrip(&mut client, &mut display, &mut state);
    let surface = client.create_surface();
    let (shell, role) = client.create_toplevel(&surface);
    let fullscreen = xdg_toplevel::State::Fullscreen as u32;
    role.set_app_id("Player".into());
    role.set_fullscreen(None);
    roundtrip(&mut client, &mut display, &mut state);
    assert!(client.configure_serials().is_empty());
    surface.commit();
    roundtrip(&mut client, &mut display, &mut state);
    assert_eq!(client.toplevel_states(), [fullscreen]);
    assert!(
        client
            .wm_capabilities()
            .contains(&(xdg_toplevel::WmCapabilities::Fullscreen as u32))
    );
    assert_eq!(client.latest_size(), (620, 490));
    assert!(state.windows.is_empty());
    assert!(state.placement.members.is_empty());
    shell.ack_configure(client.configure_serials()[0]);
    let buffer = client.create_solid_buffer((620, 490), 0xff223344);
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    roundtrip(&mut client, &mut display, &mut state);
    assert_eq!(state.desktop.active, 0);
    assert_eq!(state.desktop.spaces[1].fullscreen, Some(1));
    assert_eq!(
        state.tiles[0].rect,
        Rectangle::new((1680, 25).into(), (620, 490).into())
    );

    surface.attach(None, 0, 0);
    surface.commit();
    roundtrip(&mut client, &mut display, &mut state);
    assert_eq!(state.desktop.spaces[1].fullscreen, None);
    surface.commit();
    roundtrip(&mut client, &mut display, &mut state);
    assert!(!client.toplevel_states().contains(&fullscreen));
    role.set_fullscreen(None);
    roundtrip(&mut client, &mut display, &mut state);
    assert!(client.toplevel_states().contains(&fullscreen));
    role.unset_fullscreen();
    roundtrip(&mut client, &mut display, &mut state);
    assert!(!client.toplevel_states().contains(&fullscreen));
    shell.ack_configure(*client.configure_serials().last().unwrap());
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    roundtrip(&mut client, &mut display, &mut state);
    assert_eq!(state.desktop.spaces[1].fullscreen, None);
    assert_eq!(state.tiles.len(), 1);
}

#[test]
fn state_requests_receive_configures_without_repeating_unacknowledged_replies() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state);
    window.paint(&mut display, &mut state, 0xff448899, 0);
    state.select_window(1);
    window.paint(&mut display, &mut state, 0xff448899, 0);
    let fullscreen = xdg_toplevel::State::Fullscreen as u32;
    let maximized = xdg_toplevel::State::Maximized as u32;
    for (step, expected) in [false, false, false, true, true, false, false]
        .into_iter()
        .enumerate()
    {
        let before = window.client.toplevel_configures();
        for _ in 0..128 {
            match step {
                0 => window.role.set_maximized(),
                1 => window.role.unset_maximized(),
                3 | 4 => window.role.set_fullscreen(None),
                _ => window.role.unset_fullscreen(),
            }
        }
        roundtrip(&mut window.client, &mut display, &mut state);
        assert_eq!(
            window.client.toplevel_configures(),
            before + 1,
            "step {step}"
        );
        assert_eq!(
            window.client.toplevel_states().contains(&fullscreen),
            expected
        );
        assert!(!window.client.toplevel_states().contains(&maximized));
        window.paint(&mut display, &mut state, 0xff448899, 0);
    }
    let before = window.client.toplevel_configures();
    window.role.set_fullscreen(None);
    window.role.unset_fullscreen();
    roundtrip(&mut window.client, &mut display, &mut state);
    assert_eq!(window.client.toplevel_configures(), before + 1);
    assert!(!window.client.toplevel_states().contains(&fullscreen));
}

#[test]
fn waybar_attention_follows_wayland_windows_without_moving_focus() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state);
    window.paint(&mut display, &mut state, 0xff3388cc, 0);
    state.focus_window();
    let urgent = |state: &ServerState| {
        serde_json::from_str::<serde_json::Value>(&state.snapshot()).unwrap()["workspaces"][0]["urgent"]
            == true
    };
    let request =
        |window: &mut Window, display: &mut Display<ServerState>, state: &mut ServerState| {
            window.client.request_token();
            roundtrip(&mut window.client, display, state);
            let token = window.client.take_token();
            window.client.activate(&token, &window.surface);
            roundtrip(&mut window.client, display, state);
            token
        };
    request(&mut window, &mut display, &mut state);
    assert!(!urgent(&state), "the active window marked itself urgent");
    state.command("workspace 2").unwrap();
    let mut other = Window::new(&mut display, &mut state);
    other.paint(&mut display, &mut state, 0xff00ff00, 0);
    state.focus_window();
    let focus = state.keyboard.current_focus().unwrap();
    let token = request(&mut window, &mut display, &mut state);
    assert!(urgent(&state));
    assert_eq!(state.desktop.active, 1);
    assert_eq!(state.keyboard.current_focus(), Some(focus));
    state.command("workspace 1").unwrap();
    assert!(!urgent(&state));
    state.command("workspace 2").unwrap();
    window.client.activate(&token, &window.surface);
    roundtrip(&mut window.client, &mut display, &mut state);
    assert!(!urgent(&state), "token replay changed the workspace");
    request(&mut window, &mut display, &mut state);
    assert!(urgent(&state));
    window.surface.attach(None, 0, 0);
    window.surface.commit();
    roundtrip(&mut window.client, &mut display, &mut state);
    assert!(state.urgent.is_empty());
}

#[test]
fn waybar_attention_limits_pending_requests_and_clears_them_at_lock() {
    use smithay::wayland::xdg_activation::XdgActivationHandler;
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state);
    window.paint(&mut display, &mut state, 0xff3388cc, 0);
    state.command("workspace 2").unwrap();
    for _ in 0..12 {
        window.client.request_token();
    }
    roundtrip(&mut window.client, &mut display, &mut state);
    assert_eq!(state.activation_state().tokens().count(), 8);
    state.isolate();
    assert_eq!(state.activation_state().tokens().count(), 0);
    window.client.request_token();
    roundtrip(&mut window.client, &mut display, &mut state);
    assert_eq!(state.activation_state().tokens().count(), 0);
    let token = window.client.take_token();
    window.client.activate(&token, &window.surface);
    roundtrip(&mut window.client, &mut display, &mut state);
    assert!(state.urgent.is_empty());
    assert!(!state.snapshot().contains("workspaces"));
}

#[test]
fn state_requests_cannot_raise_hidden_windows_or_change_the_locked_desktop() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state);
    window.paint(&mut display, &mut state, 0xff3388cc, 0);
    state.command("scratchpad hide").unwrap();
    state.render_if_needed().unwrap();
    for locked in [false, true] {
        if locked {
            state.command("scratchpad show").unwrap();
            state.isolate();
            state.render_if_needed().unwrap();
        }
        roundtrip(&mut window.client, &mut display, &mut state);
        let before = window.client.toplevel_configures();
        if before > window.acknowledged {
            window
                .shell
                .ack_configure(*window.client.configure_serials().last().unwrap());
            window.acknowledged = before;
        }
        window.role.set_fullscreen(None);
        roundtrip(&mut window.client, &mut display, &mut state);
        assert_eq!(state.desktop.current().fullscreen, None);
        assert!(state.keyboard.current_focus().is_none());
        assert_eq!(window.client.toplevel_configures(), before + 1);
        assert!(
            !window
                .client
                .toplevel_states()
                .contains(&(xdg_toplevel::State::Fullscreen as u32))
        );
    }
}

#[test]
fn client_receives_resize_focus_fullscreen_and_close() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut first = Window::new(&mut display, &mut state);
    first.paint(&mut display, &mut state, 0xffffffff, 0);
    state.command("split vertical").unwrap();
    let mut second = Window::new(&mut display, &mut state);
    second.paint(&mut display, &mut state, 0xff00ffff, 0);
    assert_eq!(second.client.latest_size(), (1280, 360));
    state.command("resize up 32").unwrap();
    second.paint(&mut display, &mut state, 0xff00ffff, 0);
    assert_eq!(second.client.latest_size(), (1280, 392));
    state.command("scratchpad hide").unwrap();
    roundtrip(&mut first.client, &mut display, &mut state);
    assert_eq!(state.tiles.len(), 1);
    assert_eq!(
        state.keyboard.current_focus().as_ref(),
        Some(state.tiles[0].toplevel.wl_surface())
    );
    state.command("scratchpad show").unwrap();
    state.command("fullscreen").unwrap();
    second.paint(&mut display, &mut state, 0xff00ffff, 0);
    assert_eq!(second.client.latest_size(), OUTPUT_SIZE);
    assert!(
        second
            .client
            .toplevel_states()
            .contains(&(xdg_toplevel::State::Fullscreen as u32))
    );
    assert!(
        second
            .client
            .take_input_events()
            .contains(&InputEvent::KeyboardEnter(second.surface.clone()))
    );
    second.role.unset_fullscreen();
    second.paint(&mut display, &mut state, 0xff00ffff, 0);
    assert_eq!(second.client.latest_size(), (1280, 392));
    state.command("close").unwrap();
    roundtrip(&mut second.client, &mut display, &mut state);
    assert!(second.client.close_requested());
    assert!(!first.client.close_requested());
}

#[test]
fn monitor_preview_expires_without_a_client_and_respects_newer_changes() {
    use std::time::{Duration, Instant};
    let display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let later = || Instant::now() + Duration::from_secs(16);
    assert!(state.command("outputs preview 1 vertical 1").is_err());
    state.command("outputs 2 horizontal").unwrap();
    for command in [
        "outputs preview 3 vertical 1",
        "outputs preview 2 vertical 0",
        "outputs preview 2 horizontal 1",
        "outputs keep 1",
        "outputs revert 1",
    ] {
        assert!(state.command(command).is_err(), "{command}");
    }
    state.command("share start").unwrap();
    assert!(state.command("outputs preview 2 vertical 1").is_err());
    assert!(state.access.enabled);
    state.command("share stop").unwrap();
    let visible = state.desktop.visible.clone();
    state.command("outputs preview 2 vertical 1").unwrap();
    assert!(state.desktop.vertical);
    assert!(state.command("share start").is_err());
    assert!(state.command("outputs preview 2 horizontal 2").is_err());
    assert!(state.command("outputs revert 2").is_err());
    assert!(state.command("outputs keep 2").is_err());
    state.expire_outputs(Instant::now());
    assert!(state.desktop.vertical);
    state.expire_outputs(later());
    assert!(!state.desktop.vertical);
    assert!(state.command("outputs keep 1").is_err());
    state.command("outputs preview 2 vertical 2").unwrap();
    state.command("outputs revert 2").unwrap();
    assert!(!state.desktop.vertical);
    state.command("outputs preview 2 vertical 3").unwrap();
    state.command("outputs keep 3").unwrap();
    state.expire_outputs(later());
    assert!(state.desktop.vertical);
    assert_eq!(state.desktop.visible, visible);
    state.command("outputs preview 2 horizontal 4").unwrap();
    state.command("outputs 1 horizontal").unwrap();
    state.expire_outputs(later());
    assert!(!state.desktop.vertical);
    assert_eq!(state.desktop.visible.len(), 1);
    assert!(state.command("outputs revert 4").is_err());
    state.command("outputs 2 horizontal").unwrap();
    state.command("outputs preview 2 vertical 5").unwrap();
    state.isolate();
    assert!(!state.desktop.vertical && !state.previewing_outputs());
}

#[test]
fn workspace_keys_moves_and_output_removal_keep_windows_reachable() {
    use smithay::backend::input::KeyState;
    use smithay::input::keyboard::Keycode;
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.command("outputs 2").unwrap();
    let mut first = Window::new(&mut display, &mut state);
    first.paint(&mut display, &mut state, 0xff224466, 0);
    let mut second = Window::new(&mut display, &mut state);
    second.paint(&mut display, &mut state, 0xff999999, 0);
    let first_surface = state.tiles[0].toplevel.wl_surface().clone();
    let second_surface = state.tiles[1].toplevel.wl_surface().clone();
    state.command("move output 2").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.tiles[1].rect.loc.x, 1280);
    assert_eq!(state.keyboard.current_focus(), Some(first_surface.clone()));
    state.command("focus output 2").unwrap();
    assert_eq!(state.keyboard.current_focus(), Some(second_surface.clone()));
    state.command("outputs 2 vertical").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.tiles[1].rect.loc.y, 720);
    state.command("workspace output 1").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.tiles[0].toplevel.wl_surface(), &second_surface);
    state.command("outputs 1").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.tiles.len(), 1);
    assert_eq!(state.desktop.assigned, [0; 10]);
    for (code, pressed) in [(125, true), (11, true), (11, false), (125, false)] {
        state.keyboard_key(
            Keycode::from(code as u32 + 8),
            if pressed {
                KeyState::Pressed
            } else {
                KeyState::Released
            },
            1,
        );
    }
    state.render_if_needed().unwrap();
    assert_eq!(state.desktop.active, 9);
    assert!(state.tiles.is_empty());
    assert_eq!(state.keyboard.current_focus(), None);
    state.command("workspace 1").unwrap();
    assert_eq!(state.keyboard.current_focus(), Some(first_surface.clone()));
    state.command("move workspace 10").unwrap();
    state.command("workspace 10").unwrap();
    assert_eq!(state.keyboard.current_focus(), Some(first_surface));
    state.command("workspace 2").unwrap();
    assert_eq!(state.keyboard.current_focus(), Some(second_surface));
    assert!(state.command("outputs 0").is_err());
    assert!(state.command("workspace 11").is_err());
}

#[test]
fn related_windows_inherit_placement_until_unlock_and_survive_output_loss() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.command("outputs 2").unwrap();
    state.config = toml::from_str(
        r#"
[regions]
game = [100,80,900,600]
[[rules]]
app_id = "Steam"
workspace = 2
output = 2
region = "game"
lock = true
[[rules]]
app_id = "steam_app_*"
workspace = 1
fullscreen = true
"#,
    )
    .unwrap();
    let mut first = Window::new(&mut display, &mut state);
    first.role.set_app_id("Steam".into());
    first.paint(&mut display, &mut state, 0xff668833, 0);
    assert_eq!(state.tiles[0].rect.loc.x, 1380);
    let mut second = Window::new(&mut display, &mut state);
    second.role.set_app_id("steam_app_42".into());
    second.paint(&mut display, &mut state, 0xff336688, 0);
    let rect = Rectangle::new((1380, 80).into(), (900, 600).into());
    assert_eq!(state.tiles.len(), 1);
    assert_eq!(state.tiles[0].rect, rect);
    assert_eq!(state.placement.members[&1], state.placement.members[&2]);
    state.command("workspace 2").unwrap();
    assert!(state.command("move workspace 7").is_err());
    assert!(state.command("workspace output 1").is_err());
    first.client.disconnect();
    roundtrip(&mut second.client, &mut display, &mut state);
    assert_eq!(state.placement.members.len(), 1);
    state.command("outputs 1").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.tiles[0].rect.loc.x, 100);
    assert_eq!(state.tiles[0].rect.size, rect.size);
    state.command("unlock").unwrap();
    state.command("move workspace 7").unwrap();
    state.command("workspace 7").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(
        state.tiles[0].rect,
        Rectangle::from_size(OUTPUT_SIZE.into())
    );
    state.command("lock region game").unwrap();
    assert!(state.command("move workspace 1").is_err());
    state.command("unlock").unwrap();
    assert!(
        state
            .command("launch workspace=12 -- /usr/bin/false")
            .is_err()
    );
}

#[test]
fn lock_clears_input_and_revokes_pending_captures() {
    use smithay::{
        backend::input::KeyState, input::keyboard::Keycode,
        wayland::session_lock::SessionLockHandler,
    };
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state);
    window.paint(&mut display, &mut state, 0xff3388cc, 0);
    state.pointer_button(0x110, ButtonState::Pressed, 1);
    assert!(state.keyboard.current_focus().is_some());
    assert!(state.pointer.is_grabbed());
    let active = xdg_toplevel::State::Activated as u32;
    roundtrip(&mut window.client, &mut display, &mut state);
    assert!(window.client.toplevel_states().contains(&active));
    let mut bytes = Vec::new();
    state
        .screenshot("screenshot 1278 719 2 1")
        .unwrap()
        .png(&mut bytes)
        .unwrap();
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut data = [0; 6];
    decoder.next_frame(&mut data).unwrap();
    assert_eq!(data, [0x33, 0x88, 0xcc, 0x33, 0x88, 0xcc]);
    for cmd in [
        "screenshot -1 1 1 1",
        "screenshot 0 0 0 1",
        "screenshot 0 0 -1 1",
        "screenshot 1279 719 2 1",
        "screenshot 2147483647 1 1 1",
    ] {
        assert!(state.screenshot(cmd).is_err());
    }
    state.command("share start").unwrap();
    let pending = state.screenshot("screenshot").unwrap();
    state.command("share stop").unwrap();
    assert!(pending.png(Vec::new()).is_err());
    state.command("share start").unwrap();
    state.isolate();
    state.render_if_needed().unwrap();
    assert_columns(&mut state, &[(1280, 0xff000000)]);
    assert!(state.keyboard.current_focus().is_none());
    assert!(!state.pointer.is_grabbed());
    assert!(state.pointer.current_focus().is_none());
    assert!(!state.access.enabled);
    assert!(state.screenshot("screenshot").is_err());
    assert!(state.command("share start").is_err());
    assert!(!state.snapshot().contains("windows"));
    roundtrip(&mut window.client, &mut display, &mut state);
    assert!(!window.client.toplevel_states().contains(&active));
    window.client.take_input_events();
    state.keyboard_key(Keycode::from(38u32), KeyState::Pressed, 2);
    state.keyboard_key(Keycode::from(38u32), KeyState::Released, 3);
    state.pointer_button(0x110, ButtonState::Released, 4);
    roundtrip(&mut window.client, &mut display, &mut state);
    assert!(window.client.take_input_events().is_empty());
    state.config.idle_blank = 1;
    state.shell.last_input -= std::time::Duration::from_secs(2);
    state.idle();
    assert!(state.shell.blank);
    state.unlock();
    state.render_if_needed().unwrap();
    // Input isolation alone cannot authorize an unlock.
    assert!(state.shell.locked);
    assert!(state.keyboard.current_focus().is_none());
    assert!(state.shell.blank);
    assert!(!state.access.enabled);
    assert_columns(&mut state, &[(1280, 0xff000000)]);
}

#[test]
fn desktop_protocols_lock_does_not_carry_held_keys_across_focus_changes() {
    use smithay::{backend::input::KeyState, input::keyboard::Keycode};
    use wayland_client::protocol::wl_keyboard;

    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.outputs(1, false).unwrap();
    let mut window = Window::new(&mut display, &mut state);
    window.paint(&mut display, &mut state, 0xff123456, 0);
    state.focus_window();
    let key = |state: &mut ServerState, evdev: u32, action| {
        state.keyboard_key(Keycode::from(evdev + 8), action, 1);
    };
    key(&mut state, 29, KeyState::Pressed); // Ctrl
    key(&mut state, 30, KeyState::Pressed);
    roundtrip(&mut window.client, &mut display, &mut state);
    window.client.take_input_events();

    let (server, client) = UnixStream::pair().unwrap();
    let data = Arc::new(ClientState::default());
    data.locker
        .store(true, std::sync::atomic::Ordering::Release);
    display.handle().insert_client(server, data).unwrap();
    let mut locker = XdgClient::new(Connection::from_socket(client).unwrap());
    locker.discover_globals();
    for _ in 0..3 {
        roundtrip(&mut locker, &mut display, &mut state);
    }
    let surface = locker.create_surface();
    let (lock, role) = locker.lock_desktop(&surface);
    for _ in 0..2 {
        roundtrip(&mut locker, &mut display, &mut state);
    }
    let pixels = locker.create_solid_buffer(OUTPUT_SIZE, 0xff122330);
    surface.attach(Some(&pixels), 0, 0);
    surface.commit();
    roundtrip(&mut locker, &mut display, &mut state);
    assert_eq!(locker.enter_keys(), Some([].as_slice()));
    assert!(!state.keyboard.modifier_state().ctrl);
    key(&mut state, 29, KeyState::Released);
    key(&mut state, 30, KeyState::Released);
    roundtrip(&mut locker, &mut display, &mut state);
    assert!(
        !locker
            .take_input_events()
            .iter()
            .any(|event| matches!(event, InputEvent::Key(..)))
    );

    key(&mut state, 42, KeyState::Pressed); // Shift
    key(&mut state, 28, KeyState::Pressed); // Enter
    roundtrip(&mut locker, &mut display, &mut state);
    assert!(
        locker
            .take_input_events()
            .contains(&InputEvent::Key(28, wl_keyboard::KeyState::Pressed))
    );
    lock.unlock_and_destroy();
    role.destroy();
    surface.destroy();
    roundtrip(&mut locker, &mut display, &mut state);
    roundtrip(&mut window.client, &mut display, &mut state);
    assert!(!state.shell.locked);
    assert!(
        window
            .client
            .take_input_events()
            .contains(&InputEvent::KeyboardEnter(window.surface.clone()))
    );
    assert_eq!(window.client.enter_keys(), Some([].as_slice()));
    assert!(!state.keyboard.modifier_state().shift);
    key(&mut state, 42, KeyState::Released);
    key(&mut state, 28, KeyState::Released);
    key(&mut state, 28, KeyState::Pressed);
    key(&mut state, 28, KeyState::Released);
    roundtrip(&mut window.client, &mut display, &mut state);
    let keys: Vec<_> = window
        .client
        .take_input_events()
        .into_iter()
        .filter(|event| matches!(event, InputEvent::Key(..)))
        .collect();
    assert_eq!(
        keys,
        [
            InputEvent::Key(28, wl_keyboard::KeyState::Pressed),
            InputEvent::Key(28, wl_keyboard::KeyState::Released),
        ]
    );
}

#[test]
fn headless_workload_clipboard_releases_stalled_wayland_readers() {
    use smithay::reexports::rustix::event::{PollFd, PollFlags, Timespec, poll};
    use std::time::{Duration, Instant};

    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state);
    window.paint(&mut display, &mut state, 0xff443322, 0);
    let client = &mut window.client;
    client.transfers(false);
    roundtrip(client, &mut display, &mut state);
    state.pointer_motion((12., 12.).into(), 0);
    state.pointer_button(0x110, ButtonState::Pressed, 1);
    state.pointer_button(0x110, ButtonState::Released, 2);
    roundtrip(client, &mut display, &mut state);
    for action in ["clear", "lower limit", "text only", "lock"] {
        client.hold_copy_writers();
        for _ in 0..4 {
            client.copy("text/plain", b"incomplete", None);
            roundtrip(client, &mut display, &mut state);
            roundtrip(client, &mut display, &mut state);
        }
        let writers = client.take_copy_writers();
        assert_eq!(writers.len(), 4);
        let start = Instant::now();
        match action {
            "clear" => state.command("clipboard clear").unwrap(),
            "lower limit" => state.clipboard.set_policy(Some(2), false),
            "text only" => state.clipboard.set_policy(Some(2), true),
            _ => state.isolate(),
        }
        for writer in &writers {
            let mut ready = [PollFd::new(writer, PollFlags::empty())];
            let timeout = Timespec::try_from(Duration::from_secs(1)).unwrap();
            assert_eq!(poll(&mut ready, Some(&timeout)).unwrap(), 1, "{action}");
            assert!(
                ready[0]
                    .revents()
                    .intersects(PollFlags::HUP | PollFlags::ERR)
            );
        }
        eprintln!(
            "Clipboard {action}: released four readers in {:?}",
            start.elapsed()
        );
        assert_eq!(state.clipboard.search(""), "[]");
    }
}

#[test]
fn clipboard_drag_and_input_method_use_wayland_clients() {
    use std::io::Read;
    use std::os::fd::AsFd;
    use std::time::{Duration, Instant};
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut first = Window::new(&mut display, &mut state);
    first.paint(&mut display, &mut state, 0xff443322, 0);
    let mut second = Window::new(&mut display, &mut state);
    second.paint(&mut display, &mut state, 0xff112233, 0);
    let (server, client) = UnixStream::pair().unwrap();
    let data = Arc::new(ClientState::default());
    data.ime.store(true, std::sync::atomic::Ordering::Release);
    display.handle().insert_client(server, data).unwrap();
    let mut method = XdgClient::new(Connection::from_socket(client).unwrap());
    method.discover_globals();
    roundtrip(&mut method, &mut display, &mut state);
    method.transfers(true);
    first.client.transfers(false);
    second.client.transfers(false);
    macro_rules! pump {
        () => {
            for _ in 0..3 {
                for c in [&mut method, &mut first.client, &mut second.client] {
                    roundtrip(c, &mut display, &mut state);
                }
            }
        };
    }
    pump!();
    state.pointer_motion((12., 12.).into(), 0);
    state.pointer_button(0x110, ButtonState::Pressed, 1);
    state.pointer_button(0x110, ButtonState::Released, 2);
    pump!();
    method.send_text("PickleDE");
    pump!();
    assert_eq!(first.client.committed(), "PickleDE");
    let mut image = Vec::new();
    state
        .screenshot("screenshot 0 0 2 2")
        .unwrap()
        .png(&mut image)
        .unwrap();
    for (mime, bytes, search) in [
        ("text/plain", b"Some sample text".as_slice(), "SAMPLE"),
        ("image/png", &image[..], "image"),
    ] {
        first.client.copy(mime, bytes, None);
        pump!();
        let deadline = Instant::now() + Duration::from_secs(3);
        let id = loop {
            let entries: serde_json::Value =
                serde_json::from_str(&state.clipboard.search(search)).unwrap();
            if let Some(id) = entries[0]["id"].as_u64() {
                break id;
            }
            assert!(Instant::now() < deadline, "missing {mime}");
            std::thread::sleep(Duration::from_millis(5));
        };
        state.command(&format!("clipboard restore {id}")).unwrap();
        pump!();
        assert!(first.client.has_selection());
        let mut rx = first.client.receive(mime, false);
        pump!();
        let mut received = Vec::new();
        rx.read_to_end(&mut received).unwrap();
        assert_eq!(received, bytes);
    }
    // Replacing a restored image also revokes its offer with history and XWayland disabled.
    let restored = first.client.take_selection_offer();
    state.clipboard.set_policy(Some(0), true);
    first.client.copy("text/plain", b"live text", None);
    pump!();
    let (mut rx, tx) = UnixStream::pair().unwrap();
    rx.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    restored.receive("image/png".into(), tx.as_fd());
    drop(tx);
    pump!();
    assert_eq!(rx.read(&mut [0]).unwrap(), 0);
    restored.destroy();
    state.pointer_button(0x110, ButtonState::Pressed, 3);
    pump!();
    first
        .client
        .copy("text/plain", b"drag", Some(&first.surface));
    pump!();
    state.pointer_motion((720., 23.).into(), 4);
    pump!();
    state.pointer_button(0x110, ButtonState::Released, 5);
    pump!();
    let mut rx = second.client.receive("text/plain", true);
    pump!();
    let mut received = String::new();
    rx.read_to_string(&mut received).unwrap();
    assert_eq!(received, "drag");
}

#[test]
fn four_pending_output_frames_do_not_consume_the_image_budget() {
    use std::{os::unix::fs::FileExt, sync::atomic::Ordering};
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.outputs(4, false).unwrap();
    let (server, client) = UnixStream::pair().unwrap();
    let data = Arc::new(ClientState::default());
    data.portal.store(true, Ordering::Release);
    display.handle().insert_client(server, data).unwrap();
    let mut portal = XdgClient::new(Connection::from_socket(client).unwrap());
    portal.discover_globals();
    for _ in 0..2 {
        roundtrip(&mut portal, &mut display, &mut state);
    }
    state.command("share start").unwrap();
    let frames: Vec<_> = (1..=4).map(|i| portal.frame_for_output(i)).collect();
    roundtrip(&mut portal, &mut display, &mut state);
    for frame in &frames {
        let file = portal.copy_frame(frame);
        roundtrip(&mut portal, &mut display, &mut state);
        assert_eq!(portal.frame_status().0, Some(true));
        let mut pixels = [0; 12];
        file.read_exact_at(&mut pixels, 0).unwrap();
        assert_eq!(pixels.as_slice(), 0xff000000u32.to_ne_bytes().repeat(3));
    }
    let screenshot = "screenshot 0 0 1 1";
    let images: Vec<_> = (0..4)
        .map(|_| state.screenshot(screenshot).unwrap())
        .collect();
    assert_eq!(
        state.screenshot(screenshot).err().as_deref(),
        Some("capture busy")
    );
    drop(images);
    assert!(state.screenshot(screenshot).is_ok());
    for frame in frames {
        frame.destroy();
    }
}

#[test]
fn desktop_protocols_enforce_lock_and_per_frame_permission() {
    use std::{os::unix::fs::FileExt, sync::atomic::Ordering};
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.outputs(1, false).unwrap();
    let mut window = Window::new(&mut display, &mut state);
    window.paint(&mut display, &mut state, 0xff123456, 0);
    assert_eq!(window.client.privileges(), (false, false));
    let mut connect = |locker: bool| {
        let (server, client) = UnixStream::pair().unwrap();
        let data = Arc::new(ClientState::default());
        data.locker.store(locker, Ordering::Release);
        data.portal.store(!locker, Ordering::Release);
        display.handle().insert_client(server, data).unwrap();
        let mut client = XdgClient::new(Connection::from_socket(client).unwrap());
        client.discover_globals();
        for _ in 0..2 {
            roundtrip(&mut client, &mut display, &mut state)
        }
        client
    };
    let mut portal = connect(false);
    let mut locker = connect(true);
    assert_eq!(portal.privileges(), (false, true));
    assert_eq!(locker.privileges(), (true, false));
    let denied = portal.frame();
    roundtrip(&mut portal, &mut display, &mut state);
    assert_eq!(portal.frame_status(), (Some(false), None));
    denied.destroy();
    state.command("share start").unwrap();
    for _ in 0..3 {
        let frame = portal.frame();
        roundtrip(&mut portal, &mut display, &mut state);
        assert_eq!(portal.frame_status(), (None, Some((3, 1))));
        let file = portal.copy_frame(&frame);
        roundtrip(&mut portal, &mut display, &mut state);
        assert_eq!(portal.frame_status().0, Some(true));
        let mut data = [0; 12];
        file.read_exact_at(&mut data, 0).unwrap();
        assert_eq!(data.to_vec(), 0xff123456u32.to_ne_bytes().repeat(3));
        frame.destroy();
    }
    let region = portal.frame_region(1, (1276, 717, 12, 8));
    roundtrip(&mut portal, &mut display, &mut state);
    assert_eq!(portal.frame_status(), (None, Some((4, 3))));
    let file = portal.copy_frame_at(&region, 4, 3, 16);
    roundtrip(&mut portal, &mut display, &mut state);
    assert_eq!(portal.frame_status().0, Some(true));
    let mut copied = [0xaa; 64];
    file.read_exact_at(&mut copied, 0).unwrap();
    assert_eq!(copied[..16], [0; 16]);
    assert_eq!(copied[16..], 0xff123456u32.to_ne_bytes().repeat(12));
    region.destroy();
    let wrong = portal.frame();
    roundtrip(&mut portal, &mut display, &mut state);
    let file = portal.copy_frame_at(&wrong, 2, 1, 4);
    roundtrip(&mut portal, &mut display, &mut state);
    assert_eq!(portal.frame_status().0, Some(false));
    let mut unchanged = [0xaa; 12];
    file.read_exact_at(&mut unchanged, 0).unwrap();
    assert_eq!(unchanged, [0; 12]);
    wrong.destroy();
    let stale = portal.frame();
    roundtrip(&mut portal, &mut display, &mut state);
    // Keep the old permission alive across revocation and a new sharing session.
    let old_image = state.screenshot("screenshot 0 0 1 1").unwrap();
    state.command("share stop").unwrap();
    state.command("share start").unwrap();
    assert!(old_image.png(Vec::new()).is_err());
    let file = portal.copy_frame(&stale);
    roundtrip(&mut portal, &mut display, &mut state);
    assert_eq!(portal.frame_status().0, Some(false));
    let mut data = [1; 12];
    file.read_exact_at(&mut data, 0).unwrap();
    assert_eq!(data, [0; 12]);
    stale.destroy();
    let surface = locker.create_surface();
    let (lock, role) = locker.lock_desktop(&surface);
    locker.roundtrip(|| {
        display.dispatch_clients(&mut state).unwrap();
        display.flush_clients().unwrap();
    });
    let pending: serde_json::Value = serde_json::from_str(&state.snapshot()).unwrap();
    assert_eq!(
        pending,
        serde_json::json!({"locked":true,"lock_confirmed":false,"blank":false})
    );
    assert!(!locker.lock_status().0);
    assert!(state.screenshot("screenshot").is_err());
    for _ in 0..2 {
        roundtrip(&mut locker, &mut display, &mut state)
    }
    assert!(state.shell.locked);
    let confirmed: serde_json::Value = serde_json::from_str(&state.snapshot()).unwrap();
    assert_eq!(confirmed["lock_confirmed"], true);
    assert_eq!(locker.lock_status(), (true, Some((1280, 720))));
    assert_columns(&mut state, &[(1280, 0xff000000)]);
    let pixels = locker.create_solid_buffer(OUTPUT_SIZE, 0xff122330);
    surface.attach(Some(&pixels), 0, 0);
    surface.commit();
    roundtrip(&mut locker, &mut display, &mut state);
    assert_columns(&mut state, &[(1280, 0xff122330)]);
    let blocked = portal.frame();
    roundtrip(&mut portal, &mut display, &mut state);
    assert_eq!(portal.frame_status().0, Some(false));
    blocked.destroy();
    state.config.idle_blank = 1;
    state.shell.last_input -= std::time::Duration::from_secs(2);
    state.idle();
    assert!(state.shell.blank);
    lock.unlock_and_destroy();
    role.destroy();
    surface.destroy();
    roundtrip(&mut locker, &mut display, &mut state);
    assert!(!state.shell.locked);
    assert!(!state.shell.blank);
    assert!(state.keyboard.current_focus().is_some());
    assert!(!state.access.enabled);
    assert_columns(&mut state, &[(1280, 0xff123456)]);
}

#[test]
fn desktop_protocols_show_application_menus_without_tiling_them() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state);
    window.paint(&mut display, &mut state, 0xff223344, 0);
    let count = window.client.configure_serials().len();
    let (surface, shell, popup) = window.client.menu(&window.shell, false);
    roundtrip(&mut window.client, &mut display, &mut state);
    shell.ack_configure(window.client.configure_serials()[count]);
    let buffer = window.client.create_solid_buffer((150, 90), 0xff448866);
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    roundtrip(&mut window.client, &mut display, &mut state);
    assert_eq!(state.tiles.len(), 1);
    assert_eq!(state.shell.views.len(), 2);
    assert_eq!(
        state.shell.views[1].rect,
        Rectangle::new((42, 50).into(), (150, 90).into())
    );
    state.pointer_motion((44., 60.).into(), 1);
    roundtrip(&mut window.client, &mut display, &mut state);
    assert!(
        window
            .client
            .take_input_events()
            .contains(&InputEvent::PointerEnter(surface.clone(), 2., 10.))
    );
    popup.destroy();
    shell.destroy();
    surface.destroy();
    roundtrip(&mut window.client, &mut display, &mut state);
    assert_eq!(state.shell.views.len(), 1);
}

#[test]
fn a_popup_can_extend_across_a_split_and_keeps_the_whole_click() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut app = Window::new(&mut display, &mut state);
    app.paint(&mut display, &mut state, 0xff223344, 4);
    let mut neighbor = Window::new(&mut display, &mut state);
    neighbor.paint(&mut display, &mut state, 0xff115577, 0);
    state.command("resize left 520").unwrap();
    state.command("focus left").unwrap();
    app.paint(&mut display, &mut state, 0xff223344, 4);
    neighbor.paint(&mut display, &mut state, 0xff115577, 0);
    assert_eq!(app.client.latest_size().0, 120);
    let owner = state.keyboard.current_focus().unwrap();
    let (surface, shell, popup) = app.client.menu(&app.shell, false);
    roundtrip(&mut app.client, &mut display, &mut state);
    shell.ack_configure(*app.client.configure_serials().last().unwrap());
    let buffer = app.client.create_solid_buffer((150, 90), 0xff448866);
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    roundtrip(&mut app.client, &mut display, &mut state);
    let point = (190., 137.).into();
    state.pointer_motion(point, 1);
    state.pointer_button(0x110, ButtonState::Pressed, 2);
    state.pointer_button(0x110, ButtonState::Released, 3);
    roundtrip(&mut app.client, &mut display, &mut state);
    let events = app.client.take_input_events();
    assert!(events.contains(&InputEvent::PointerEnter(surface, 148., 87.)));
    assert!(events.contains(&InputEvent::Button(0x110, wl_pointer::ButtonState::Pressed)));
    assert!(events.contains(&InputEvent::Button(
        0x110,
        wl_pointer::ButtonState::Released
    )));
    assert_eq!(state.keyboard.current_focus(), Some(owner));
    assert!(app.client.take_popup_done().is_empty());
    state.pointer_motion((600., 180.).into(), 4);
    state.pointer_button(0x110, ButtonState::Pressed, 5);
    state.pointer_button(0x110, ButtonState::Released, 6);
    roundtrip(&mut app.client, &mut display, &mut state);
    roundtrip(&mut neighbor.client, &mut display, &mut state);
    assert_eq!(app.client.take_popup_done(), [popup]);
    assert_eq!(state.shell.views.len(), 2);
    let events = neighbor.client.take_input_events();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, InputEvent::Button(..)))
            .count(),
        2
    );
}

#[test]
fn a_floating_popup_can_outgrow_its_parent_but_stays_on_its_output() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.command("outputs 2").unwrap();
    for origin in [0, 1280] {
        if origin != 0 {
            state.command("focus output 2").unwrap();
        }
        let mut app = Window::new(&mut display, &mut state);
        app.paint(&mut display, &mut state, 0xff223344, 0);
        state.command("floating").unwrap();
        state.command("resize -540 -280").unwrap();
        state.command("move 1280 720").unwrap();
        app.paint(&mut display, &mut state, 0xff223344, 0);
        assert_eq!(app.client.latest_size(), (100, 80));
        let (surface, shell, _popup) = app.client.menu(&app.shell, false);
        roundtrip(&mut app.client, &mut display, &mut state);
        shell.ack_configure(*app.client.configure_serials().last().unwrap());
        // The menu has a four-pixel shadow outside its window geometry.
        shell.set_window_geometry(4, 4, 150, 90);
        let buffer = app.client.create_solid_buffer((158, 98), 0xff448866);
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        roundtrip(&mut app.client, &mut display, &mut state);
        let view = state.shell.views.last().unwrap();
        assert_eq!(
            view.rect,
            Rectangle::new((origin + 1130, 630).into(), (150, 90).into())
        );
        state.pointer_motion(((origin + 1131) as f64, 631.).into(), 1);
        roundtrip(&mut app.client, &mut display, &mut state);
        assert!(
            app.client
                .take_input_events()
                .contains(&InputEvent::PointerEnter(surface, 5., 5.))
        );
    }
}

#[test]
fn an_ungrabbed_menu_cannot_cover_an_unrelated_floating_window() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.config.focus_on_map = true;
    let mut app = Window::new(&mut display, &mut state);
    app.paint(&mut display, &mut state, 0xff223344, 0);
    let mut foreground = Window::new(&mut display, &mut state);
    foreground.paint(&mut display, &mut state, 0xff113355, 0);
    state.command("floating").unwrap();
    state.command("move -500 -350").unwrap();
    foreground.paint(&mut display, &mut state, 0xff113355, 0);
    app.paint(&mut display, &mut state, 0xff223344, 0);
    let focus = state.keyboard.current_focus().unwrap();
    let (surface, shell, _popup) = app.client.menu(&app.shell, false);
    roundtrip(&mut app.client, &mut display, &mut state);
    shell.ack_configure(*app.client.configure_serials().last().unwrap());
    let buffer = app.client.create_solid_buffer((150, 90), 0xff448866);
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    roundtrip(&mut app.client, &mut display, &mut state);
    assert_eq!(state.shell.views.len(), 3);
    assert_eq!(state.shell.views[2].surface, focus);
    state.pointer_motion((52., 60.).into(), 1);
    assert_eq!(state.pointer.current_focus(), Some(focus.clone()));
    assert_eq!(state.keyboard.current_focus(), Some(focus));
}

#[test]
fn nested_menus_stay_in_the_fullscreen_region_of_the_root_window() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state);
    window.paint(&mut display, &mut state, 0xff223344, 0);
    state
        .config
        .regions
        .insert("notes".into(), [520, 225, 200, 160]);
    state.command("lock region notes").unwrap();
    state.command("fullscreen").unwrap();
    window.paint(&mut display, &mut state, 0xff223344, 0);
    let mut parent = window.shell.clone();
    let mut menus = Vec::new();
    for color in [0xff448866, 0xff663311] {
        let count = window.client.configure_serials().len();
        let (surface, shell, popup) = window.client.menu(&parent, false);
        roundtrip(&mut window.client, &mut display, &mut state);
        shell.ack_configure(window.client.configure_serials()[count]);
        let buffer = window.client.create_solid_buffer((150, 90), color);
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        roundtrip(&mut window.client, &mut display, &mut state);
        parent = shell.clone();
        menus.push((surface, shell, popup));
    }
    assert_eq!(state.shell.views.len(), 3);
    assert_eq!(state.shell.views[1].rect.loc, (562, 275).into());
    assert_eq!(
        state.shell.views[2].rect,
        Rectangle::new((570, 295).into(), (150, 90).into())
    );
    state.pointer_motion((719., 384.).into(), 1);
    assert_eq!(
        state.pointer.current_focus().unwrap(),
        state.shell.views[2].surface
    );
    state.pointer_button(0x110, ButtonState::Pressed, 2);
    state.pointer_button(0x110, ButtonState::Released, 3);
    // Both popups are ungrabbed. Only the pointer enters the nested surface.
    assert_eq!(
        state.keyboard.current_focus().unwrap(),
        state.shell.views[0].surface
    );
    state.pointer_motion((725., 350.).into(), 4);
    assert!(state.pointer.current_focus().is_none());
    while let Some((surface, shell, popup)) = menus.pop() {
        popup.destroy();
        shell.destroy();
        surface.destroy();
        roundtrip(&mut window.client, &mut display, &mut state);
        assert_eq!(
            state.keyboard.current_focus().as_ref(),
            Some(&state.shell.views[0].surface)
        );
    }
    let events = window.client.take_input_events();
    assert!(events.contains(&InputEvent::KeyboardEnter(window.surface.clone())));
    assert!(!events.contains(&InputEvent::KeyboardLeave(window.surface.clone())));
    for button in [
        wl_pointer::ButtonState::Pressed,
        wl_pointer::ButtonState::Released,
    ] {
        assert!(events.contains(&InputEvent::Button(0x110, button)));
    }
}

#[test]
fn regional_fullscreen_preserves_a_disjoint_window_and_restores_tiling_on_click() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut first = Window::new(&mut display, &mut state);
    first.paint(&mut display, &mut state, 0xff332211, 0);
    let mut second = Window::new(&mut display, &mut state);
    second.paint(&mut display, &mut state, 0xff227799, 0);
    state.select_window(1);
    state.config.regions.insert("left".into(), [0, 0, 640, 720]);
    state.command("lock region left").unwrap();
    state.command("fullscreen").unwrap();
    first.paint(&mut display, &mut state, 0xff332211, 0);
    assert_eq!(state.tiles.len(), 2);
    assert_columns(&mut state, &[(640, 0xff332211), (640, 0xff227799)]);
    assert_eq!(state.desktop.current().fullscreen, Some(1));
    state.pointer_motion((770., 42.).into(), 1);
    state.pointer_button(0x110, ButtonState::Pressed, 2);
    state.pointer_button(0x110, ButtonState::Released, 3);
    state.render_if_needed().unwrap();
    assert_eq!(state.desktop.current().focus, Some(2));
    assert_eq!(state.desktop.current().fullscreen, None);
    assert!(state.placement.group(1).unwrap().locked);
    state.command("fullscreen").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.tiles.len(), 1);
    assert_eq!(state.tiles[0].rect.size, OUTPUT_SIZE.into());
}

#[test]
fn gaming_mode_defers_passive_frames_and_resumes_without_restarting_the_client() {
    use smithay::wayland::compositor::{SurfaceAttributes, with_states};
    use wayland_client::Proxy;
    use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;

    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state);
    window.paint(&mut display, &mut state, 0xff336699, 0);
    let lower = window.client.create_surface();
    let role = window.client.panel(&lower, false);
    role.set_layer(Layer::Bottom);
    role.set_exclusive_zone(0);
    lower.commit();
    roundtrip(&mut window.client, &mut display, &mut state);
    let bar = window.client.create_solid_buffer((1280, 30), 0xff227766);
    lower.attach(Some(&bar), 0, 0);
    lower.commit();
    roundtrip(&mut window.client, &mut display, &mut state);
    state.command("fullscreen").unwrap();
    window.paint(&mut display, &mut state, 0xff336699, 0);
    assert!(!state.config.gaming_mode);
    assert_eq!(state.shell.background_count, 1);
    let passive = state.shell.views[0].surface.clone();
    let frames = window.client.frames();
    let serials = window.client.configure_serials().len();
    state.config.gaming_mode = true;
    state.repaint = true;
    state.render_if_needed().unwrap();
    assert_eq!(state.shell.background_count, 0);
    assert!(state.shell.gaming_outputs[0]);
    assert_eq!(state.shell.views.len(), 1);
    assert_eq!(state.shell.views[0].rect.size, OUTPUT_SIZE.into());
    window.client.request_frame(&lower);
    lower.commit();
    lower.backend().upgrade().unwrap().flush().unwrap();
    display.dispatch_clients(&mut state).unwrap();
    state.render_if_needed().unwrap();
    with_states(&passive, |data| {
        let mut attrs = data.cached_state.get::<SurfaceAttributes>();
        assert_eq!(attrs.current().frame_callbacks.len(), 1);
    });
    // Switching off mid-game resumes the very same pending callback.
    state.config_path = None;
    state.command("reload").unwrap();
    assert!(!state.config.gaming_mode);
    assert!(state.repaint);
    roundtrip(&mut window.client, &mut display, &mut state);
    assert!(!state.shell.gaming_outputs[0]);
    assert_eq!(window.client.frames(), frames + 1);
    assert_eq!(window.client.configure_serials().len(), serials);
    assert_eq!(state.shell.views[0].surface, passive);
    state.config.gaming_mode = true;
    state.command("fullscreen").unwrap();
    window.paint(&mut display, &mut state, 0xff336699, 0);
    assert!(!state.shell.gaming_outputs[0]);
    assert_eq!(state.shell.background_count, 1);
}

#[test]
fn gaming_mode_tracks_only_visible_full_outputs_and_preserves_overlays() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.config.gaming_mode = true;
    state.outputs(2, false).unwrap();
    let mut window = Window::new(&mut display, &mut state);
    window.paint(&mut display, &mut state, 0xff336699, 0);
    let overlay = window.client.create_surface();
    let _role = window.client.panel(&overlay, true);
    roundtrip(&mut window.client, &mut display, &mut state);
    let bar = window.client.create_solid_buffer((1280, 30), 0xff227766);
    overlay.attach(Some(&bar), 0, 0);
    overlay.commit();
    roundtrip(&mut window.client, &mut display, &mut state);
    let top = state.shell.views.last().unwrap().surface.clone();
    state.command("fullscreen").unwrap();
    window.paint(&mut display, &mut state, 0xff336699, 0);
    assert_eq!(&state.shell.gaming_outputs[..2], &[true, false]);
    assert_eq!(state.shell.views.last().unwrap().surface, top);
    let query: serde_json::Value = serde_json::from_str(&state.snapshot()).unwrap();
    assert_eq!(query["gaming_outputs"], serde_json::json!([1]));
    state.command("workspace 3").unwrap();
    state.render_if_needed().unwrap();
    assert!(!state.shell.gaming_outputs.contains(&true));
    state.command("workspace 1").unwrap();
    state.render_if_needed().unwrap();
    assert!(state.shell.gaming_outputs[0]);
    state.config.regions.insert("half".into(), [0, 0, 640, 720]);
    state.command("lock region half").unwrap();
    state.render_if_needed().unwrap();
    assert!(!state.shell.gaming_outputs.contains(&true));
    state.command("unlock").unwrap();
    state.render_if_needed().unwrap();
    assert!(state.shell.gaming_outputs[0]);
    state.isolate();
    state.render_if_needed().unwrap();
    assert!(!state.shell.gaming_outputs.contains(&true));
    assert!(state.shell.views.is_empty());
    assert!(!state.snapshot().contains("gaming_mode"));
}

#[test]
fn fullscreen_hides_only_the_panel_on_its_output_and_preserves_overlays() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.outputs(2, false).unwrap();
    let mut window = Window::new(&mut display, &mut state);
    window.paint(&mut display, &mut state, 0xff225566, 0);
    for (ws, overlay) in [(1, false), (2, false), (1, true)] {
        state.command(&format!("workspace {ws}")).unwrap();
        let surface = window.client.create_surface();
        let _role = window.client.panel(&surface, overlay);
        roundtrip(&mut window.client, &mut display, &mut state);
        let buffer = window.client.create_solid_buffer((1280, 30), 0xff559955);
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        roundtrip(&mut window.client, &mut display, &mut state);
    }
    assert_eq!(state.tiles[0].rect.loc.y, 30);
    let original = state.shell.views.clone();
    assert_eq!(original.len(), 4);
    state.command("fullscreen").unwrap();
    window.paint(&mut display, &mut state, 0xff225566, 0);
    assert_eq!(state.tiles[0].rect.size, OUTPUT_SIZE.into());
    assert_eq!(state.shell.views.len(), 3);
    assert_eq!(state.shell.views[1].surface, original[2].surface);
    assert_eq!(state.shell.views[2].surface, original[3].surface);
    state
        .config
        .regions
        .insert("small".into(), [100, 80, 700, 400]);
    state.command("lock region small").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.shell.views.len(), 4);
    assert_eq!(state.shell.views[1].surface, original[1].surface);
    state.command("unlock").unwrap();
    state.command("fullscreen").unwrap();
    window.paint(&mut display, &mut state, 0xff225566, 0);
    assert_eq!(state.tiles[0].rect.loc.y, 30);
    assert!(state.shell.views == original);
}

#[test]
fn tabbed_session_maps_clicks_and_restores_focus_without_repacking_on_reload() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let config = tempfile::NamedTempFile::new().unwrap();
    state.config_path = Some(config.path().to_owned());
    std::fs::write(config.path(), "default_layout='tabbed'\nfocus_on_map=true").unwrap();
    state.reload(true).unwrap();
    let mut first = Window::new(&mut display, &mut state);
    first.role.set_title("Editor".into());
    first.paint(&mut display, &mut state, 0xff225566, 0);
    let mut second = Window::new(&mut display, &mut state);
    second.role.set_title("Terminal".into());
    second.paint(&mut display, &mut state, 0xff123456, 0);
    assert_eq!(state.tiles.len(), 1);
    assert_eq!(state.tab_labels.len(), 2);
    assert_eq!(state.desktop.current().focus, Some(2));
    assert_eq!(
        state.keyboard.current_focus().as_ref(),
        Some(state.tiles[0].toplevel.wl_surface())
    );
    let strip = |state: &mut ServerState| {
        let mut png = Vec::new();
        state
            .screenshot("screenshot 0 0 640 18")
            .unwrap()
            .png(&mut png)
            .unwrap();
        png
    };
    let before = strip(&mut state);
    first.role.set_title("New tab 標題".into());
    roundtrip(&mut first.client, &mut display, &mut state);
    assert_ne!(before, strip(&mut state));
    state.pointer_motion((320., 8.).into(), 1);
    state.pointer_button(0x110, ButtonState::Pressed, 2);
    state.pointer_button(0x110, ButtonState::Released, 3);
    roundtrip(&mut first.client, &mut display, &mut state);
    assert_eq!(state.desktop.current().focus, Some(1));
    assert!(
        first
            .client
            .toplevel_states()
            .contains(&(xdg_toplevel::State::Activated as u32))
    );
    std::fs::write(
        config.path(),
        "default_layout='vertical'\ntab_height=34\nfocus_on_map=true",
    )
    .unwrap();
    state.reload(true).unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.headers[0].1.size.h, 34);
    assert_eq!(state.tiles[0].rect.loc.y, 34);
    state.command("workspace 2").unwrap();
    state.command("workspace 1").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.headers.len(), 2);
    first.role.destroy();
    roundtrip(&mut first.client, &mut display, &mut state);
    roundtrip(&mut second.client, &mut display, &mut state);
    assert_eq!(state.desktop.current().focus, Some(2));
    assert_eq!(
        state.keyboard.current_focus().as_ref(),
        Some(state.tiles[0].toplevel.wl_surface())
    );
    second.role.destroy();
    roundtrip(&mut second.client, &mut display, &mut state);
    assert!(state.tab_labels.is_empty());
    for space in &mut state.desktop.spaces {
        space.insert(3);
        space.insert(4);
        let scene = space.scene(Rectangle::from_size(OUTPUT_SIZE.into()));
        assert_eq!(scene.windows[1].1.loc.y, 360);
    }
}

#[test]
fn custom_tab_height_preserves_split_resize_and_tiny_stacks() {
    use crate::{
        space::{Space, parse},
        tree::Rect,
    };
    let mut space = Space::default();
    space.tab_height = Some(28);
    let area = Rect::from_size(OUTPUT_SIZE.into());
    let apply = |space: &mut Space, command: &str| {
        space
            .apply(
                parse(&command.split_whitespace().collect::<Vec<_>>()).unwrap(),
                area,
            )
            .unwrap();
    };
    space.insert(1);
    space.insert(2);
    apply(&mut space, "layout tabbed");
    apply(&mut space, "split vertical");
    space.insert(3);
    apply(&mut space, "resize up 20");
    let scene = space.scene(area);
    assert_eq!(scene.headers.len(), 2);
    assert_eq!(
        scene.windows[0].1,
        Rect::new((0, 28).into(), (1280, 326).into())
    );
    assert_eq!(
        scene.windows[1].1,
        Rect::new((0, 354).into(), (1280, 366).into())
    );
    apply(&mut space, "layout stacked");
    let tiny = space.scene(Rect::from_size((120, 40).into()));
    assert_eq!(tiny.headers[2].1.size.h, 5);
    assert_eq!(
        tiny.windows[0].1,
        Rect::new((0, 38).into(), (120, 2).into())
    );
}

#[test]
fn nested_tab_and_stack_labels_keep_their_own_widths() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.config.focus_on_map = true;
    let mut first = Window::new(&mut display, &mut state);
    first.paint(&mut display, &mut state, 0xffff0000, 0);
    let mut second = Window::new(&mut display, &mut state);
    second.role.set_title("Terminal".into());
    second.paint(&mut display, &mut state, 0xff0000ff, 0);
    for command in ["layout tabbed", "split vertical", "layout stacked"] {
        state.command(command).unwrap();
    }
    state.render_if_needed().unwrap();
    assert_eq!(state.headers.len(), 3);
    assert_eq!(state.headers[1].0, state.headers[2].0);
    assert_ne!(state.headers[1].1.size.w, state.headers[2].1.size.w);
    assert_eq!(state.tab_labels.len(), 3);
    let labels = |state: &mut ServerState| {
        let mut bytes = Vec::new();
        state
            .screenshot("screenshot 0 0 1280 36")
            .unwrap()
            .png(&mut bytes)
            .unwrap();
        bytes
    };
    let original = labels(&mut state);
    second.role.set_title("Changed".into());
    roundtrip(&mut second.client, &mut display, &mut state);
    assert_ne!(labels(&mut state), original);
    state.command("focus left").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.tab_labels.len(), 2);
}

#[test]
fn region_headers_follow_their_window_and_output_for_drawing_and_clicks() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.command("outputs 2").unwrap();
    state.command("workspace 2").unwrap();
    state.config = toml::from_str(
        r#"
[regions]
notes = [100,80,640,360]
[[rules]]
app_id = "*"
region = "notes"
lock = true
"#,
    )
    .unwrap();
    let mut first = Window::new(&mut display, &mut state);
    first.paint(&mut display, &mut state, 0xff223344, 0);
    let mut second = Window::new(&mut display, &mut state);
    second.paint(&mut display, &mut state, 0xff665544, 0);
    state.command("layout tabbed").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(
        state.headers,
        [
            (1, Rectangle::new((1380, 80).into(), (320, 9).into()), false),
            (2, Rectangle::new((1700, 80).into(), (320, 9).into()), true),
        ]
    );
    assert_eq!(
        state.tiles[0].rect,
        Rectangle::new((1380, 89).into(), (640, 351).into())
    );
    let click = |state: &mut ServerState, x, y| {
        state.pointer_motion((x, y).into(), 1);
        state.pointer_button(0x110, ButtonState::Pressed, 2);
        state.pointer_button(0x110, ButtonState::Released, 3);
        state.render_if_needed().unwrap();
    };
    click(&mut state, 1400., 4.);
    assert_eq!(state.desktop.current().focus, Some(2));
    click(&mut state, 1400., 84.);
    assert_eq!(state.desktop.current().focus, Some(1));
    state.command("layout stacked").unwrap();
    state.command("outputs 1").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(
        state.headers[1].1,
        Rectangle::new((100, 89).into(), (640, 9).into())
    );
    click(&mut state, 110., 93.);
    assert_eq!(state.desktop.current().focus, Some(2));
}

#[test]
fn added_outputs_skip_hidden_workspaces_with_output_locks() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.outputs(1, false).unwrap();
    state.command("workspace 2").unwrap();
    let mut window = Window::new(&mut display, &mut state);
    window.paint(&mut display, &mut state, 0xff224466, 0);
    state.command("lock output").unwrap();
    state.command("workspace 1").unwrap();
    state.command("outputs 3 vertical").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.desktop.assigned[1], 0);
    assert_eq!(state.desktop.visible, [0, 2, 3]);
    assert!(state.tiles.is_empty());
    state.command("workspace 2").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.tiles[0].rect.loc, (0, 0).into());
    assert!(state.command("workspace output 3").is_err());
    state.command("unlock").unwrap();
    state.command("workspace output 3").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.tiles[0].rect.loc, (0, 1440).into());
}

#[test]
fn added_outputs_fail_atomically_without_enough_unlocked_workspaces() {
    let display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.outputs(1, false).unwrap();
    for workspace in 2..=9 {
        state.desktop.switch(workspace - 1);
        state.place_app(workspace as u64, "locked".into(), None, None, None, None);
        state.command("lock output").unwrap();
    }
    state.desktop.switch(0);
    state.command("share start").unwrap();
    let before = state.snapshot();
    assert!(state.command("outputs 3 vertical").is_err());
    assert_eq!(state.snapshot(), before);
    assert!(state.access.enabled);
    assert_eq!(state.globals.len(), 1);
    assert!(!state.desktop.vertical);
    state.command("outputs 2").unwrap();
    assert_eq!(state.desktop.visible, [0, 9]);
}

#[test]
fn raising_a_floating_parent_preserves_dialog_and_unrelated_window_order() {
    let display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.config = toml::from_str("[[rules]]\napp_id='app'\nfloating=true").unwrap();
    for (id, parent) in [
        (1, None),
        (2, Some(1)),
        (3, Some(2)),
        (4, None),
        (5, Some(1)),
        (6, None),
    ] {
        // Windows 4 and 6 share a group with 1 but are not its dialogs.
        state.place_app(id, "app".into(), parent, (id != 1).then_some(1), None, None);
    }
    let order = |s: &ServerState| {
        s.desktop
            .current()
            .scene(Rectangle::from_size(OUTPUT_SIZE.into()))
            .windows
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>()
    };
    state.desktop.select(1);
    assert_eq!(order(&state), [4, 6, 1, 2, 3, 5]);
    state.desktop.select(2);
    assert_eq!(order(&state), [4, 6, 1, 5, 2, 3]);
    state.desktop.select(6);
    state.desktop.select(1);
    assert_eq!(order(&state), [4, 6, 1, 5, 2, 3]);
    state.desktop.select(5);
    state.command("scratchpad hide").unwrap();
    state.desktop.select(1);
    assert_eq!(order(&state), [4, 6, 1, 2, 3]);
    state.desktop.current_mut().set_fullscreen(1, true);
    assert_eq!(order(&state), [1]);
    state.desktop.current_mut().set_fullscreen(1, false);
    state.desktop.transfer(2, 1);
    state.desktop.transfer(2, 0);
    state.desktop.select(1);
    assert_eq!(order(&state), [4, 6, 1, 2, 3]);
    state.desktop.transfer(2, 1);
    state.desktop.unmap(1);
    assert!(state.desktop.spaces[1].transient_for.is_empty());
    assert_eq!(state.desktop.current().transient_for.len(), 1);
    state.desktop.unmap(3);
    assert!(state.desktop.current().transient_for.is_empty());
}

#[test]
fn floating_windows_preserve_the_active_tab_and_maximized_tile() {
    let display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let area = Rectangle::from_size(OUTPUT_SIZE.into());
    state.config = toml::from_str("[[rules]]\napp_id='dialog'\nfloating=true").unwrap();
    state
        .desktop
        .current_mut()
        .set_default_layout(crate::tree::Mode::Tabbed);
    let order = |s: &ServerState| {
        s.desktop
            .scene(&[area], &s.placement)
            .windows
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>()
    };
    for (id, name) in [(1, "editor"), (2, "settings"), (3, "dialog")] {
        state.place_app(id, name.into(), None, None, None, None);
    }
    assert_eq!(order(&state), [2, 3]);
    state.desktop.select(2);
    state.desktop.current_mut().maximized = Some(2);
    state.place_app(4, "dialog".into(), None, None, None, None);
    assert_eq!(state.desktop.current().maximized, Some(2));
    assert_eq!(order(&state), [2, 3, 4]);
    state.desktop.select(3);
    assert_eq!(state.desktop.current().maximized, Some(2));
    assert_eq!(order(&state), [2, 4, 3]);
    state.desktop.current_mut().set_fullscreen(2, true);
    assert_eq!(order(&state), [2]);
    state.desktop.current_mut().set_fullscreen(2, false);
    assert_eq!(order(&state), [2, 4, 3]);
    state.desktop.select(2);
    state.command("layout horizontal").unwrap();
    let group = state.placement.members[&2];
    state.placement.groups.get_mut(&group).unwrap().region =
        Some(Rectangle::new((640, 0).into(), (640, 720).into()));
    assert_eq!(order(&state), [2, 1, 4, 3]);
    state.desktop.select(3);
    state.command("scratchpad hide").unwrap();
    assert_eq!(state.desktop.current().maximized, Some(2));
    assert_eq!(order(&state), [2, 1, 4]);
    state.desktop.select(1);
    assert_eq!(state.desktop.current().maximized, None);
    assert_eq!(order(&state), [1, 2, 4]);
}

#[test]
fn preferences_join_tabs_and_splits_and_can_float_manually() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let profile: crate::config::Config =
        toml::from_str(include_str!("../session/config.toml")).unwrap();
    state
        .desktop
        .current_mut()
        .set_default_layout(profile.default_layout);
    state.desktop.current_mut().tab_height = profile.tab_height;
    state.config.focus_on_map = profile.focus_on_map;
    state.config.rules = profile.rules;
    let mut first = Window::new(&mut display, &mut state);
    first.paint(&mut display, &mut state, 0xff225566, 0);
    let mut settings = Window::new(&mut display, &mut state);
    settings.role.set_app_id("org.picklede.Preferences".into());
    settings.role.set_title("PickleDE Settings".into());
    settings.paint(&mut display, &mut state, 0xff123456, 0);
    assert_eq!(state.desktop.current().focus, Some(2));
    assert!(!state.desktop.current().floating(2));
    assert!(!state.desktop.current().is_maximized(2));
    assert_eq!(state.headers.len(), 2);
    assert_eq!(state.tiles.len(), 1);
    assert_eq!(state.tiles[0].toplevel, state.windows[1].1);

    let rects = |s: &ServerState| s.tiles.iter().map(|tile| tile.rect).collect::<Vec<_>>();
    for split in [false, true] {
        if split {
            state.command("layout horizontal").unwrap();
            state.command("resize left 80").unwrap();
            state.render_if_needed().unwrap();
            assert_eq!(state.tiles.len(), 2);
            assert_ne!(state.tiles[0].rect.size.w, state.tiles[1].rect.size.w);
        }
        let original = rects(&state);
        settings.role.set_maximized();
        roundtrip(&mut settings.client, &mut display, &mut state);
        assert_eq!(settings.client.latest_size(), OUTPUT_SIZE);
        assert!(
            settings
                .client
                .toplevel_states()
                .contains(&(xdg_toplevel::State::Maximized as u32))
        );
        assert_eq!(state.desktop.current().maximized, Some(2));
        assert!(state.headers.is_empty());
        settings.role.unset_maximized();
        roundtrip(&mut settings.client, &mut display, &mut state);
        assert_eq!(state.desktop.current().maximized, None);
        assert_eq!(rects(&state), original);
    }

    state.command("floating").unwrap();
    state.render_if_needed().unwrap();
    assert!(state.desktop.current().floating(2));
    assert!(!state.desktop.current().is_maximized(2));
    settings.role.set_maximized();
    roundtrip(&mut settings.client, &mut display, &mut state);
    assert!(state.desktop.current().is_maximized(2));
    state.command("floating").unwrap();
    state.command("floating").unwrap();
    assert!(state.desktop.current().floating(2));
    assert!(!state.desktop.current().is_maximized(2));
}

#[test]
fn preferences_with_an_explicit_floating_rule_restore_the_saved_size() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let profile: crate::config::Config = toml::from_str(
        "[[rules]]\napp_id='org.picklede.Preferences'\nfloating=true\nfloating_size=[980,680]",
    )
    .unwrap();
    state.config.rules = profile.rules;
    let mut settings = Window::new(&mut display, &mut state);
    settings.role.set_app_id("org.picklede.Preferences".into());
    settings.role.set_title("PickleDE Settings".into());
    settings.paint(&mut display, &mut state, 0xff123456, 0);
    assert_eq!(settings.client.latest_size(), OUTPUT_SIZE);
    assert!(state.desktop.current().is_maximized(1));
    settings.role.unset_maximized();
    roundtrip(&mut settings.client, &mut display, &mut state);
    assert_eq!(settings.client.latest_size(), (980, 680));
    assert!(!state.desktop.current().is_maximized(1));
    settings.role.set_maximized();
    roundtrip(&mut settings.client, &mut display, &mut state);
    assert_eq!(settings.client.latest_size(), OUTPUT_SIZE);
    assert!(state.desktop.current().is_maximized(1));
}

#[test]
fn floating_settings_keep_their_own_maximize_state() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let profile: crate::config::Config = toml::from_str(
        "[[rules]]\napp_id='org.picklede.Preferences'\nfloating=true\nfloating_size=[980,680]",
    )
    .unwrap();
    state.config.rules = profile.rules;
    state.config.focus_on_map = true;
    let mut first = Window::new(&mut display, &mut state);
    let mut second = Window::new(&mut display, &mut state);
    for window in [&mut first, &mut second] {
        window.role.set_app_id("org.picklede.Preferences".into());
        window.role.set_title("PickleDE Settings".into());
        window.paint(&mut display, &mut state, 0xff123456, 0);
    }
    assert!(state.desktop.current().is_maximized(1));
    assert!(state.desktop.current().is_maximized(2));
    second.role.unset_maximized();
    roundtrip(&mut second.client, &mut display, &mut state);
    assert_eq!(second.client.latest_size(), (980, 680));
    assert!(state.desktop.current().is_maximized(1));
    second.role.set_maximized();
    roundtrip(&mut second.client, &mut display, &mut state);
    state.desktop.transfer(2, 1);
    assert!(state.desktop.spaces[1].is_maximized(2));
    state.desktop.transfer(2, 0);
    second.role.destroy();
    roundtrip(&mut second.client, &mut display, &mut state);
    roundtrip(&mut first.client, &mut display, &mut state);
    assert_eq!(first.client.latest_size(), OUTPUT_SIZE);
    assert_eq!(state.desktop.current().focus, Some(1));
    assert!(state.desktop.current().is_maximized(1));
    assert!(!state.desktop.current().is_maximized(2));
}

#[test]
fn preferences_recalls_local_settings_before_switching_workspaces() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut clients = Vec::new();
    for (workspace, app, title) in [
        (1, "org.picklede.Preferences", "About"),
        (1, "other", "PickleDE Settings"),
        (1, "org.picklede.Preferences", "PickleDE Settings"),
        (2, "org.picklede.Preferences", "PickleDE Settings"),
    ] {
        state.command(&format!("workspace {workspace}")).unwrap();
        let mut client = Window::new(&mut display, &mut state);
        client.role.set_app_id(app.into());
        client.role.set_title(title.into());
        client.paint(&mut display, &mut state, 0xff123456, 0);
        clients.push(client);
    }
    state.command("scratchpad hide").unwrap();
    state.command("preferences").unwrap();
    assert_eq!(state.desktop.active, 1);
    assert_eq!(state.desktop.current().focus, Some(4));
    assert!(!state.desktop.current().hidden(4));
    state.command("workspace 3").unwrap();
    state.command("preferences").unwrap();
    assert_eq!(state.desktop.active, 0);
    assert_eq!(state.desktop.current().focus, Some(3));
    assert_eq!(
        state.keyboard.current_focus().as_ref(),
        Some(state.windows[2].1.wl_surface())
    );
    assert!(state.children.is_empty());
    state.isolate();
    assert!(state.command("preferences").is_err());
    assert!(state.keyboard.current_focus().is_none());
}

#[test]
fn focus_by_id_recalls_only_the_target_and_keeps_its_workspace() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut editor = Window::new(&mut display, &mut state);
    editor.paint(&mut display, &mut state, 0xff123456, 0);
    state.command("scratchpad hide").unwrap();
    let mut settings = Window::new(&mut display, &mut state);
    settings.paint(&mut display, &mut state, 0xff392b27, 0);
    state.command("floating").unwrap();
    state.command("lock workspace").unwrap();
    state.command("scratchpad hide").unwrap();
    state.command("workspace 3").unwrap();
    let before = state.snapshot();
    for id in ["0", "-1", "3", "18446744073709551616", "invalid"] {
        assert!(state.command(&format!("focus window {id}")).is_err());
        assert_eq!(state.snapshot(), before);
    }
    state.command("focus window 1").unwrap();
    assert_eq!(state.desktop.active, 0);
    assert_eq!(state.desktop.current().focus, Some(1));
    assert!(state.desktop.current().hidden(2));
    state.command("fullscreen").unwrap();
    state.command("focus window 2").unwrap();
    roundtrip(&mut settings.client, &mut display, &mut state);
    assert_eq!(state.desktop.current().fullscreen, None);
    assert_eq!(state.desktop.current().focus, Some(2));
    assert!(state.desktop.current().floating(2));
    assert!(state.command("scratchpad show").is_err());
    assert!(state.command("move workspace 3").is_err());
    assert_eq!(
        state.keyboard.current_focus().as_ref(),
        Some(state.windows[1].1.wl_surface())
    );
    state.isolate();
    assert!(state.command("focus window 1").is_err());
    assert!(state.keyboard.current_focus().is_none());
}

#[test]
fn group_lock_keeps_a_transferred_scratchpad_hidden_until_recalled() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut launcher = Window::new(&mut display, &mut state);
    launcher.role.set_app_id("Steam".into());
    launcher.paint(&mut display, &mut state, 0xff332255, 0);
    let mut game = Window::new(&mut display, &mut state);
    game.role.set_app_id("steam_app_19".into());
    game.paint(&mut display, &mut state, 0xff668822, 0);
    for action in [
        "move workspace 2",
        "workspace 2",
        "floating",
        "move 21 19",
        "scratchpad hide",
        "workspace 1",
        "lock workspace",
    ] {
        state.command(action).unwrap();
        state.render_if_needed().unwrap();
    }
    assert!(state.desktop.current().hidden(2));
    assert_eq!(state.desktop.locate(2), Some(0));
    assert_eq!(state.tiles.len(), 1);
    assert_eq!(
        state.keyboard.current_focus(),
        Some(state.tiles[0].toplevel.wl_surface().clone())
    );
    state.command("scratchpad show").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.tiles.len(), 2);
    assert_eq!(
        state.tiles[1].rect,
        Rectangle::new((341, 199).into(), (640, 360).into())
    );
    assert_eq!(
        state.keyboard.current_focus(),
        Some(state.tiles[1].toplevel.wl_surface().clone())
    );
    assert!(state.command("move workspace 3").is_err());
    assert!(state.command("scratchpad show").is_err());
}

#[test]
fn surface_output_events_follow_moves_and_visibility_without_duplicates() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.outputs(2, false).unwrap();
    let mut first = Window::new(&mut display, &mut state);
    first.paint(&mut display, &mut state, 0xff446688, 0);
    let mut second = Window::new(&mut display, &mut state);
    second.paint(&mut display, &mut state, 0xff775544, 0);
    let one = "HEADLESS-1".to_string();
    let two = "HEADLESS-2".to_string();
    assert_eq!(first.client.take_output_changes(), [(true, one.clone())]);
    assert_eq!(second.client.take_output_changes(), [(true, one.clone())]);
    state.command("move output 2").unwrap();
    roundtrip(&mut second.client, &mut display, &mut state);
    assert_eq!(
        second.client.take_output_changes(),
        [(false, one.clone()), (true, two.clone())]
    );
    roundtrip(&mut first.client, &mut display, &mut state);
    assert!(first.client.take_output_changes().is_empty());
    state.command("focus output 2").unwrap();
    state.command("outputs 2 vertical").unwrap();
    roundtrip(&mut second.client, &mut display, &mut state);
    assert!(second.client.take_output_changes().is_empty());
    state.command("scratchpad hide").unwrap();
    roundtrip(&mut second.client, &mut display, &mut state);
    assert_eq!(second.client.take_output_changes(), [(false, two.clone())]);
    state.command("scratchpad show").unwrap();
    roundtrip(&mut second.client, &mut display, &mut state);
    assert_eq!(second.client.take_output_changes(), [(true, two.clone())]);
    state.command("outputs 1").unwrap();
    roundtrip(&mut second.client, &mut display, &mut state);
    assert_eq!(
        second.client.take_output_changes(),
        [(false, two), (true, one.clone())]
    );
    roundtrip(&mut first.client, &mut display, &mut state);
    assert_eq!(first.client.take_output_changes(), [(false, one)]);
    assert_eq!(state.surface_outputs.len(), 1);
}

#[test]
fn thin_title_bar_buttons_restore_the_split_and_follow_the_original_client() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.config.title_bar = crate::titlebar::Mode::Thin3d;
    state.desktop.current_mut().title_bar = state.config.title_bar;
    state.desktop.current_mut().tab_height = Some(36);
    state.config.focus_on_map = true;
    let mut first = Window::new(&mut display, &mut state);
    first.role.set_title("First".into());
    first.paint(&mut display, &mut state, 0xff225566, 0);
    let panel = first.client.create_surface();
    let _role = first.client.panel(&panel, false);
    roundtrip(&mut first.client, &mut display, &mut state);
    let buffer = first.client.create_solid_buffer((1280, 30), 0xff559955);
    panel.attach(Some(&buffer), 0, 0);
    panel.commit();
    roundtrip(&mut first.client, &mut display, &mut state);
    let mut second = Window::new(&mut display, &mut state);
    second.role.set_title("Second".into());
    second.paint(&mut display, &mut state, 0xff335577, 0);
    state.command("resize left 80").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.headers.len(), 2);
    assert_eq!(state.headers[0].1.size.h, 24);
    let rects = |s: &ServerState| s.tiles.iter().map(|tile| tile.rect).collect::<Vec<_>>();
    let original = rects(&state);
    assert_eq!(original[0].loc.y, 54);
    assert_ne!(original[0].size.w, original[1].size.w);
    let right = f64::from(original[0].size.w);
    let click = |s: &mut ServerState, x| {
        s.pointer_motion((x, 42.).into(), 1);
        s.pointer_button(0x110, ButtonState::Pressed, 2);
        s.pointer_button(0x110, ButtonState::Released, 3);
        s.render_if_needed().unwrap();
    };
    // The top bevel remains visible. The bottom edge matches the fill.
    let bytes = ServerState::framebuffer_bytes(&mut state.framebuffer, OUTPUT_SIZE).unwrap();
    let luma = |y: usize| {
        let start = 4 * (y * OUTPUT_SIZE.0 as usize + 180);
        bytes[start..start + 3]
            .iter()
            .map(|v| u32::from(*v))
            .sum::<u32>()
    };
    assert!(luma(30) > luma(31) && luma(31) == luma(52) && luma(52) == luma(53));
    state.pointer_motion((right - 15., 42.).into(), 1);
    state.render_if_needed().unwrap();
    state.pointer_button(0x110, ButtonState::Pressed, 2);
    assert!(state.decorations.pressed.is_some());
    state.pointer_motion((right - 40., 42.).into(), 3);
    state.pointer_button(0x110, ButtonState::Released, 4);
    roundtrip(&mut first.client, &mut display, &mut state);
    assert!(!first.client.close_requested());
    assert_eq!(state.desktop.current().focus, Some(2));
    assert_eq!(rects(&state), original);
    click(&mut state, right - 40.);
    roundtrip(&mut first.client, &mut display, &mut state);
    assert_eq!(state.desktop.current().maximized, Some(1));
    assert_eq!(state.headers.len(), 1);
    assert_eq!(
        state.tiles[0].rect,
        Rectangle::new((0, 54).into(), (1280, 666).into())
    );
    assert!(
        first
            .client
            .toplevel_states()
            .contains(&(xdg_toplevel::State::Maximized as u32))
    );
    state.command("fullscreen").unwrap();
    state.render_if_needed().unwrap();
    assert!(state.headers.is_empty() && state.tab_labels.is_empty());
    assert_eq!(
        state.tiles[0].rect,
        Rectangle::from_size(OUTPUT_SIZE.into())
    );
    state.command("fullscreen").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.headers.len(), 1);
    click(&mut state, 1240.);
    roundtrip(&mut first.client, &mut display, &mut state);
    assert!(
        !first
            .client
            .toplevel_states()
            .contains(&(xdg_toplevel::State::Maximized as u32))
    );
    assert_eq!(rects(&state), original);
    click(&mut state, 1265.);
    roundtrip(&mut second.client, &mut display, &mut state);
    roundtrip(&mut first.client, &mut display, &mut state);
    assert!(second.client.close_requested());
    assert!(!first.client.close_requested());
    assert_eq!(state.desktop.current().focus, Some(1));
}

#[test]
fn compact_title_bar_reuses_deck_rows_and_reloads_without_resize_drift() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.config.title_bar = crate::titlebar::Mode::Compact;
    state.desktop.current_mut().title_bar = state.config.title_bar;
    state.desktop.current_mut().tab_height = Some(32);
    let mut first = Window::new(&mut display, &mut state);
    first.paint(&mut display, &mut state, 0xff225566, 0);
    let mut second = Window::new(&mut display, &mut state);
    second.paint(&mut display, &mut state, 0xff123456, 0);
    for (mode, count, top) in [
        ("vertical", 2, 32),
        ("tabbed", 1, 32),
        ("stacked", 1, 64),
        ("horizontal", 2, 32),
    ] {
        state.command(&format!("layout {mode}")).unwrap();
        state.render_if_needed().unwrap();
        assert_eq!(state.headers.len(), 2);
        assert_eq!(state.tab_labels.len(), 2);
        assert_eq!(state.tiles.len(), count);
        assert_eq!(state.tiles[0].rect.loc.y, top);
    }
    state.pointer_motion((1226., 14.).into(), 1);
    state.pointer_button(0x110, ButtonState::Pressed, 2);
    state.pointer_button(0x110, ButtonState::Released, 3);
    state.render_if_needed().unwrap();
    assert_eq!(state.desktop.current().maximized, Some(2));
    let profile = tempfile::NamedTempFile::new().unwrap();
    state.config_path = Some(profile.path().to_owned());
    state.reload(true).unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.desktop.current().maximized, None);
    assert_eq!(state.tiles.len(), 2);
    assert_eq!(state.tiles[0].rect.loc.y, 0);
    assert!(state.headers.is_empty() && state.tab_labels.is_empty());
}

#[test]
fn title_bar_cancels_a_press_on_pointer_leave_lock_and_floating_overlap() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.config.title_bar = crate::titlebar::Mode::Thin3d;
    state.desktop.current_mut().title_bar = state.config.title_bar;
    let mut first = Window::new(&mut display, &mut state);
    first.paint(&mut display, &mut state, 0xff112233, 0);
    let at = (1265., 8.).into();
    state.pointer_motion(at, 1);
    state.pointer_button(0x110, ButtonState::Pressed, 2);
    assert!(state.decorations.pressed.is_some());
    state.pointer_leave();
    // The nested seat clears this flag on pointer re-entry.
    state.pointer_outside = false;
    state.pointer_motion(at, 3);
    state.pointer_button(0x110, ButtonState::Released, 4);
    assert!(state.decorations.pressed.is_none());
    state.pointer_button(0x110, ButtonState::Pressed, 5);
    assert!(state.decorations.pressed.is_some());
    state.shell.locked = true;
    state.pointer_button(0x110, ButtonState::Released, 6);
    state.shell.locked = false;
    let mut second = Window::new(&mut display, &mut state);
    second.paint(&mut display, &mut state, 0xff336699, 0);
    state.command("floating").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.headers.len(), 1);
    assert!(state.title_hit(at).is_some());
    state.command("move 640 -360").unwrap();
    state.render_if_needed().unwrap();
    assert!(
        state
            .tiles
            .iter()
            .any(|tile| tile.rect.to_f64().contains(at))
    );
    assert!(state.title_hit(at).is_none());
    roundtrip(&mut first.client, &mut display, &mut state);
    assert!(!first.client.close_requested());
}

#[test]
fn painted_borders_reuse_their_edges_and_never_resize_on_focus_changes() {
    use crate::{
        config::{BorderStyle, Effects},
        effects::BorderColors,
    };
    use smithay::backend::renderer::element::Element;

    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.config.focus_on_map = true;
    state.config.effects = Effects {
        border: 2,
        border_style: Some(BorderStyle::Thin3d),
        inner_gap: 8,
        outer_gap: 10,
        ..Default::default()
    };
    state.desktop.current_mut().effects = state.config.effects;
    let mut first = Window::new(&mut display, &mut state);
    first.paint(&mut display, &mut state, 0xff101122, 0);
    let mut second = Window::new(&mut display, &mut state);
    second.paint(&mut display, &mut state, 0xff112244, 0);
    first.paint(&mut display, &mut state, 0xff101122, 0);
    let snapshot = |s: &ServerState| {
        s.shell
            .views
            .iter()
            .map(|view| {
                let active = s.decorations.owner.as_ref() == Some(&view.surface);
                let colors = BorderColors::new(None, false, active, BorderStyle::Thin3d);
                view.border
                    .unwrap()
                    .edges(view, &colors)
                    .map(|e| (e.id().clone(), e.current_commit(), e.geometry(1.0.into())))
            })
            .collect::<Vec<_>>()
    };
    let before = snapshot(&state);
    assert_eq!(before.len(), 2);
    assert_eq!(before, snapshot(&state));
    assert!(
        before[0]
            .iter()
            .all(|a| before[1].iter().all(|b| a.0 != b.0))
    );
    state.command("focus window 1").unwrap();
    state.render_if_needed().unwrap();
    let after = snapshot(&state);
    for (old, new) in before.iter().flatten().zip(after.iter().flatten()) {
        assert_eq!(old.0, new.0);
        assert_ne!(old.1, new.1);
        assert_eq!(old.2, new.2);
    }
    state.shell.locked = true;
    state.repaint = true;
    state.render_if_needed().unwrap();
    assert!(state.shell.views.iter().all(|view| view.border.is_none()));
    let pixels = ServerState::framebuffer_bytes(&mut state.framebuffer, OUTPUT_SIZE).unwrap();
    assert!(pixels.chunks_exact(4).all(|p| p[..3] == [0, 0, 0]));
}

#[test]
fn desktop_effects_follow_focus_gaps_and_fullscreen_without_resizing_on_focus() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let effects = crate::config::Effects {
        border: 2,
        inner_gap: 9,
        outer_gap: 12,
        smart_gaps: true,
        ..Default::default()
    };
    state.config.effects = effects;
    state.desktop.current_mut().effects = effects;
    state.config.focus_on_map = true;
    let mut first = Window::new(&mut display, &mut state);
    first.paint(&mut display, &mut state, 0xffff0000, 0);
    assert_eq!(state.tiles[0].rect.loc, (2, 2).into());
    let mut second = Window::new(&mut display, &mut state);
    second.paint(&mut display, &mut state, 0xff0000ff, 0);
    let rects: Vec<_> = state.tiles.iter().map(|t| t.rect).collect();
    assert_eq!(rects[0].loc, (14, 14).into());
    assert_eq!(rects[1].loc.x - rects[0].loc.x - rects[0].size.w, 9 + 4);
    assert_eq!(rects[1].loc.x + rects[1].size.w, OUTPUT_SIZE.0 - 14);
    let pixel = |s: &mut ServerState, x: i32, y: i32| {
        let offset = ((y * OUTPUT_SIZE.0 + x) * 4) as usize;
        let bytes = ServerState::framebuffer_bytes(&mut s.framebuffer, OUTPUT_SIZE).unwrap();
        u32::from_ne_bytes(bytes[offset..offset + 4].try_into().unwrap())
    };
    let accent = pixel(&mut state, rects[1].loc.x - 1, 24);
    assert_ne!(accent, 0xff000000);
    assert_eq!(pixel(&mut state, 13, 24), 0xff000000);
    assert_eq!(pixel(&mut state, 14, 24), 0xffff0000);
    state.command("focus window 1").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.tiles[0].rect, rects[0]);
    assert_eq!(pixel(&mut state, 13, 24), accent);
    assert_eq!(pixel(&mut state, rects[1].loc.x - 1, 24), 0xff000000);
    state.pointer_motion((640., 24.).into(), 1);
    assert!(state.pointer.current_focus().is_none());
    state.pointer_button(0x110, ButtonState::Pressed, 2);
    state.pointer_button(0x110, ButtonState::Released, 3);
    state.render_if_needed().unwrap();
    assert_eq!(pixel(&mut state, 13, 24), 0xff000000);
    state.command("layout tabbed").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.tiles[0].rect.loc.x, 2);
    assert_eq!(state.headers[0].1.loc.x, 0);
    state.command("fullscreen").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(
        state.tiles[0].rect,
        Rectangle::from_size(OUTPUT_SIZE.into())
    );
    assert!(state.shell.views.iter().all(|view| view.border.is_none()));
}

#[test]
fn desktop_effects_reveal_has_one_timer_and_keeps_client_geometry() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut first = Window::new(&mut display, &mut state);
    first.paint(&mut display, &mut state, 0xff112233, 0);
    let mut events = calloop::EventLoop::try_new().unwrap();
    state.frames = Some(crate::frames::FrameClock::new(
        events.handle(),
        events.get_signal(),
    ));
    state.config.effects.animation = crate::config::Animation::Reveal;
    state.begin_reveal(1);
    let (_, clip, _) = state.reveal_clip().unwrap();
    assert!(clip.loc.x > 0 && clip.loc.y > 0);
    assert!(state.decorations.timer);
    state.repaint = true;
    state.render_if_needed().unwrap();
    assert_eq!(state.tiles[0].rect.size, OUTPUT_SIZE.into());
    state.decorations.opening = Some((
        1,
        std::time::Instant::now() - std::time::Duration::from_secs(1),
    ));
    let mut runtime = (display, state);
    events
        .dispatch(std::time::Duration::from_secs(1), &mut runtime)
        .unwrap();
    let state = &mut runtime.1;
    assert!(!state.decorations.timer && state.decorations.opening.is_none());
    assert!(!state.repaint);
    assert_columns(state, &[(OUTPUT_SIZE.0 as usize, 0xff112233)]);
    state.begin_reveal(1);
    state.shell.locked = true;
    assert!(state.reveal_clip().is_none());
    assert!(state.decorations.opening.is_none());
}

#[test]
fn desktop_effects_resize_nested_tiles_by_logical_pixels() {
    use crate::{
        space::{Space, parse},
        tree::Rect,
    };
    let mut space = Space::default();
    space.effects.inner_gap = 11;
    space.effects.outer_gap = 30;
    let area = Rect::new((0, 30).into(), (1280, 690).into());
    let apply = |space: &mut Space, text: &str| {
        space
            .apply(
                parse(&text.split_whitespace().collect::<Vec<_>>()).unwrap(),
                area,
            )
            .unwrap();
    };
    space.insert(1);
    apply(&mut space, "split horizontal");
    space.insert(2);
    apply(&mut space, "split horizontal");
    space.insert(3);
    let before = space.scene(area);
    apply(&mut space, "resize left 80");
    let after = space.scene(area);
    assert_eq!(before.windows[0], after.windows[0]);
    assert_eq!(before.windows[1].1.size.w - after.windows[1].1.size.w, 80);
    assert_eq!(after.windows[2].1.size.w - before.windows[2].1.size.w, 80);
    assert_eq!(after.windows[0].1.loc, (30, 60).into());
    for pair in after.windows.windows(2) {
        assert_eq!(pair[1].1.loc.x - pair[0].1.loc.x - pair[0].1.size.w, 11);
    }
}

#[test]
fn desktop_effects_slide_moves_input_with_pixels_and_stops_when_hidden() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    let mut window = Window::new(&mut display, &mut state);
    window.paint(&mut display, &mut state, 0xff234567, 0);
    let events = calloop::EventLoop::try_new().unwrap();
    state.frames = Some(crate::frames::FrameClock::new(
        events.handle(),
        events.get_signal(),
    ));
    state.config.effects.animation = crate::config::Animation::SlideUp;
    state.config.effects.duration_ms = 180;
    state.begin_reveal(1);
    state.update_views();
    let view = &state.shell.views[0];
    let dy = view.origin.y;
    assert!(dy > 0);
    assert_eq!(view.rect.loc.y, dy);
    assert_eq!(view.rect.size.h + dy, OUTPUT_SIZE.1);
    assert_eq!(state.tiles[0].rect.loc.y, 0);
    state.pointer_motion((50., f64::from(dy) - 1.).into(), 1);
    assert!(state.pointer.current_focus().is_none());
    window.client.take_input_events();
    state.pointer_motion((50., f64::from(dy) + 4.).into(), 2);
    roundtrip(&mut window.client, &mut display, &mut state);
    assert!(
        window
            .client
            .take_input_events()
            .contains(&InputEvent::PointerEnter(window.surface.clone(), 50., 4.,))
    );
    state.command("workspace 2").unwrap();
    state.render_if_needed().unwrap();
    assert!(state.decorations.opening.is_none());
    state.command("workspace 1").unwrap();
    state.render_if_needed().unwrap();
    assert_eq!(state.shell.views[0].origin.y, 0);
    assert_eq!(state.shell.views[0].rect.size, OUTPUT_SIZE.into());
}

mod hard_rules {
    include!("../tests/hard_rules/focus.rs");
}

mod resource_rules {
    include!("../tests/hard_rules/resources.rs");
}

mod wm_rules {
    include!("../tests/hard_rules/wm.rs");
}

#[test]
fn ux03_empty_workspace_clears_previous_titles_on_first_frame() {
    let mut display = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&display.handle()).unwrap();
    state.config.title_bar = crate::titlebar::Mode::Thin3d;
    state.desktop.current_mut().title_bar = state.config.title_bar;
    let pixels = |s: &mut ServerState| {
        ServerState::framebuffer_bytes(&mut s.framebuffer, OUTPUT_SIZE)
            .unwrap()
            .to_vec()
    };
    let mut first = Window::new(&mut display, &mut state);
    first.role.set_title("Private document".into());
    first.paint(&mut display, &mut state, 0xff225566, 0);
    let mut second = Window::new(&mut display, &mut state);
    second.role.set_title("Another document".into());
    second.paint(&mut display, &mut state, 0xff334455, 0);
    for layout in ["layout horizontal", "layout tabbed", "layout stacked"] {
        state.command(layout).unwrap();
        state.render_if_needed().unwrap();
        assert_eq!(state.headers.len(), 2);
        assert!(!state.tab_labels.is_empty());
        let occupied = pixels(&mut state);
        state.command("workspace 2").unwrap();
        assert!(state.headers.is_empty());
        assert!(state.title_hit((30., 10.).into()).is_none());
        state.render_if_needed().unwrap();
        assert!(state.tab_labels.is_empty());
        let empty = pixels(&mut state);
        state.frame_damage = None;
        state.repaint = true;
        state.render_if_needed().unwrap();
        let clean = pixels(&mut state);
        assert!(occupied != clean);
        assert!(
            empty == clean,
            "{layout}: stale pixels on first empty frame"
        );
        state.command("workspace 1").unwrap();
        state.render_if_needed().unwrap();
        assert!(
            pixels(&mut state) == occupied,
            "{layout}: title did not return"
        );
    }
}

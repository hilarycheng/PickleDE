//! On-demand Hong Kong radio controls. The user manager owns background playback.
mod background;
pub(crate) mod bridge;
mod guide;
mod stations;

use crate::{
    App,
    config::{self, Item::Radio},
    display::Point,
    model::{Chip, Glyph, Reading, Target, Tone},
};
use gio::{Subprocess, SubprocessFlags, SubprocessLauncher};
use glib::{ControlFlow, IOCondition};
use stations::STATIONS;
use std::{
    collections::HashMap,
    ffi::OsStr,
    io::{self, Read, Write},
    os::{fd::AsRawFd, unix::net::UnixStream},
    time::Duration,
};

#[derive(Default)]
pub struct State {
    player: Option<(usize, Subprocess, UnixStream)>,
    background: Option<background::Player>,
    starting: Option<background::Start>,
    volume: Option<i32>,
    pub offset: u32,
    animation: Option<glib::SourceId>,
    failed: Option<usize>,
    shows: HashMap<usize, guide::Show>,
    // None means a request is in flight. Stations share the same schedule page.
    refresh: HashMap<&'static str, Option<i64>>,
}

impl Drop for State {
    fn drop(&mut self) {
        // Dropping the panel disconnects its remote control without stopping the service.
        self.stop_local();
    }
}

impl State {
    pub fn stop(&mut self) {
        self.stop_local();
        if let Some(start) = self.starting.take() {
            start.cancel();
        }
        if let Some(player) = self.background.take() {
            player.stop();
        }
    }

    fn stop_local(&mut self) {
        self.failed = None;
        self.cancel_scroll();
        if let Some((_, child, _)) = self.player.take() {
            child.force_exit();
        }
    }

    fn cancel_scroll(&mut self) {
        if let Some(source) = self.animation.take() {
            source.remove();
        }
        self.offset = 0;
    }

    pub fn active(&self) -> Option<usize> {
        self.player
            .as_ref()
            .map(|p| p.0)
            .or_else(|| self.starting.as_ref().map(|s| s.wanted))
            .or_else(|| self.background.as_ref().and_then(|p| p.station))
    }

    pub fn volume(&self) -> i32 {
        self.volume.unwrap_or(100)
    }

    pub fn volume_chip(&self) -> Chip {
        Chip::new(
            Target::RadioVolume,
            format!("Radio volume  {}%", self.volume()),
            "",
            Glyph::None,
            Tone::Accent,
        )
    }

    fn adjust(&mut self, direction: i32) -> io::Result<()> {
        let volume = (self.volume() + 5 * direction.signum()).clamp(0, 130);
        if let Some((_, _, socket)) = &mut self.player {
            socket.write_all(format!("set volume {volume}\n").as_bytes())?;
        }
        if let Some(player) = &mut self.background {
            player.volume(volume)?;
        }
        self.volume = Some(volume);
        Ok(())
    }

    fn label(&self, i: usize) -> String {
        let name = STATIONS[i].name;
        match self.shows.get(&i) {
            Some(show) => format!("{name}  ·  {}", show.title),
            None => name.into(),
        }
    }

    pub fn station(&self, i: usize) -> Chip {
        let mut text = self.label(i);
        let mut tone = Tone::Normal;
        let mut icon = Glyph::Radio;
        if self.active() == Some(i) {
            tone = Tone::Active;
            icon = Glyph::Speaker;
        } else if self.failed == Some(i) {
            text = format!("Retry  ·  {text}");
            tone = Tone::Warning;
        } else if STATIONS[i].stream.is_none() {
            text = format!("Web ↗  ·  {text}");
            icon = Glyph::Display;
        }
        Chip::new(Target::Station(i), text, "", icon, tone)
    }
}

fn website(url: &str) {
    if config::live() {
        gio::AppInfo::launch_default_for_uri_async(
            url,
            None::<&gio::AppLaunchContext>,
            gio::Cancellable::NONE,
            |result| {
                if let Err(e) = result {
                    eprintln!("picklede-panel: cannot open radio website: {e}");
                }
            },
        );
    }
}

// Identical decoder limits for the user service and the session-only fallback.
const AUDIO: &[&str] = &[
    "--no-config",
    "--no-video",
    "--vo=null",
    "--hwdec=no",
    "--audio-display=no",
    "--no-terminal",
    "--no-ytdl",
    "--load-scripts=no",
    "--volume-max=130",
    "--af=lavfi=[volume=4dB,alimiter=limit=0.95:level=0]",
    "--network-timeout=8",
    "--tls-verify=yes",
    "--cache-secs=5",
    "--demuxer-max-bytes=1MiB",
    "--demuxer-max-back-bytes=0",
];

fn play(stream: &str, volume: i32) -> Result<(Subprocess, UnixStream), crate::Error> {
    // Private, per-player control socket. No listener or global mixer changes.
    let (control, input) = UnixStream::pair()?;
    control.set_nonblocking(true)?;
    let mut events = control.try_clone()?;
    let launcher =
        SubprocessLauncher::new(SubprocessFlags::STDOUT_SILENCE | SubprocessFlags::STDERR_SILENCE);
    launcher.take_stdin_fd(Some(input.into()));
    let parent = std::process::id();
    // Only use system calls after fork. Also handle the panel exiting before prctl.
    launcher.set_child_setup(move || unsafe {
        if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0
            || libc::getppid() as u32 != parent
        {
            libc::_exit(1);
        }
    });
    let level = format!("--volume={volume}");
    let mut args = vec!["mpv", "--input-ipc-client=fd://0", &level];
    args.extend_from_slice(AUDIO);
    args.extend(["--", stream]);
    let child = launcher.spawn(&args.into_iter().map(OsStr::new).collect::<Vec<_>>())?;
    // Drain unsolicited mpv events without polling or retaining metadata.
    glib::source::unix_fd_add_local(
        events.as_raw_fd(),
        IOCondition::IN | IOCondition::HUP,
        move |_, _| match events.read(&mut [0; 4096]) {
            Ok(0) => ControlFlow::Break,
            Ok(_) => ControlFlow::Continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => ControlFlow::Continue,
            Err(_) => ControlFlow::Break,
        },
    );
    Ok((child, control))
}

impl App {
    pub fn sync_radio_scroll(&mut self, visible: bool) {
        if !visible || self.radio.active().is_none() {
            self.radio.cancel_scroll();
        } else if self.radio.animation.is_none() {
            let weak = self.weak.clone();
            self.radio.animation = Some(glib::timeout_add_local(
                Duration::from_millis(50),
                move || {
                    let Some(rc) = weak.upgrade() else {
                        return ControlFlow::Break;
                    };
                    let mut app = rc.borrow_mut();
                    let App {
                        radio,
                        screen,
                        model,
                        icons,
                        redraw_pending,
                        ..
                    } = &mut *app;
                    radio.offset = radio.offset.wrapping_add(1);
                    if !model.state.locked && !*redraw_pending {
                        if let Err(e) = screen.scroll_radio(radio.offset, &model.cfg, icons) {
                            eprintln!("picklede-panel: cannot scroll radio: {e}");
                            radio.animation = None;
                            return ControlFlow::Break;
                        }
                        app.flush();
                    }
                    ControlFlow::Continue
                },
            ));
        }
    }

    pub fn open_radio(&mut self, p: Point, serial: u32) {
        if config::live() {
            self.reconnect_radio();
        }
        let now = glib::real_time() / 1_000_000;
        let mut items = vec![self.radio.volume_chip()];
        if let Some(i) = self.radio.active() {
            items.push(Chip::new(
                Target::StopRadio,
                format!("Stop  ·  {}", STATIONS[i].name),
                "",
                Glyph::Mute,
                Tone::Accent,
            ));
        }
        items.extend((0..STATIONS.len()).map(|i| self.radio.station(i)));
        self.screen
            .open_radio_menu(p, &self.model.cfg, serial, items);
        self.radio_tick(now);
    }

    pub fn change_radio_volume(&mut self, direction: i32) {
        if let Err(e) = self.radio.adjust(direction) {
            eprintln!("picklede-panel: cannot adjust radio volume: {e}");
            return;
        }
        self.update_radio();
    }

    pub fn stop_radio(&mut self) {
        self.radio.stop();
        self.model.readings.remove(&Radio);
    }

    pub fn select_radio(&mut self, i: usize, browser: bool) {
        if !config::live() {
            return;
        }
        let station = &STATIONS[i];
        let Some(url) = station.stream.filter(|_| !browser) else {
            self.stop_radio();
            return website(station.web);
        };
        if self.radio.active() == Some(i) {
            return self.stop_radio();
        }
        self.radio.stop_local();
        if self.play_background(i) {
            self.update_radio();
            return;
        }
        let Ok((child, control)) = play(url, self.radio.volume()) else {
            return website(station.web);
        };
        self.radio.player = Some((i, child.clone(), control));
        self.update_radio();
        let weak = self.weak.clone();
        let watched = child.clone();
        child.wait_check_async(gio::Cancellable::NONE, move |result| {
            let Some(rc) = weak.upgrade() else { return };
            let mut app = rc.borrow_mut();
            // A cancelled player can report its exit after a switch back to the same station.
            if app.radio.player.as_ref().is_some_and(|p| p.1 == watched) {
                app.radio.player = None;
                app.radio.failed = result.is_err().then_some(i);
                app.update_radio();
            }
        });
    }

    fn update_radio(&mut self) {
        if let Some(i) = self.radio.active() {
            let status = if self.radio.player.is_some() {
                "Session only · User service unavailable"
            } else if self.radio.starting.is_some() {
                "Starting background radio…"
            } else {
                "Background radio · Logout options in Settings → Panel"
            };
            let text = self.radio.label(i);
            if self
                .model
                .readings
                .get(&Radio)
                .is_none_or(|r| r.label != text)
            {
                self.radio.offset = 0;
            }
            self.model.set(
                Radio,
                Reading::new(
                    &text,
                    format!(
                        "{text}\n{status}\nRadio volume {}% · Scroll to adjust · Right-click to stop",
                        self.radio.volume()
                    ),
                    Glyph::Radio,
                )
                .tone(Tone::Active),
            );
        } else if let Some(i) = self.radio.failed {
            self.model.set(
                Radio,
                Reading::new(
                    "Radio offline",
                    format!(
                        "{} unavailable\nRight-click the station for its website",
                        STATIONS[i].name
                    ),
                    Glyph::Radio,
                )
                .tone(Tone::Warning),
            );
        } else {
            self.model.readings.remove(&Radio);
        }
        if self.screen.radio_open() {
            self.screen.update_radio(&self.radio);
        }
        self.redraw();
    }

    pub fn radio_tick(&mut self, now: i64) {
        if self.radio.background.as_ref().is_some_and(|p| !p.running()) {
            self.radio.background = None;
            self.update_radio();
        }
        let menu = self.screen.radio_open();
        let active = self.radio.active();
        if (!menu && active.is_none()) || !config::live() {
            return;
        }
        let count = self.radio.shows.len();
        self.radio.shows.retain(|_, show| show.end > now);
        if self.radio.shows.len() != count {
            self.update_radio();
        }
        for (i, station) in STATIONS.iter().enumerate() {
            if !menu && active != Some(i) {
                continue;
            }
            let Some((page, _)) = station.guide else {
                continue;
            };
            if self
                .radio
                .refresh
                .get(page)
                .is_some_and(|due| due.is_none_or(|ts| ts > now))
            {
                continue;
            }
            self.radio.refresh.insert(page, None);
            let weak = self.weak.clone();
            glib::spawn_future_local(async move {
                let shows = gio::spawn_blocking(move || guide::fetch(page))
                    .await
                    .unwrap_or_default();
                let Some(rc) = weak.upgrade() else { return };
                let mut app = rc.borrow_mut();
                let now = glib::real_time() / 1_000_000;
                let next = shows
                    .iter()
                    .map(|(_, s)| s.end)
                    .min()
                    .unwrap_or(now + 60)
                    .clamp(now + 5, now + 300);
                app.radio.refresh.insert(page, Some(next));
                if !shows.is_empty() && app.model.cfg.has(Radio) {
                    app.radio.shows.extend(shows);
                    if app.screen.radio_open()
                        || app.radio.active().is_some_and(|i| {
                            STATIONS[i].guide.is_some_and(|(source, _)| source == page)
                        })
                    {
                        app.update_radio();
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, model::Model, paint::Text};
    use serde_json::json;

    #[test]
    fn radio_can_be_moved_or_hidden_without_starting_a_player() {
        let cfg = Config::parse(&json!({"panel":{"positions":{"modules-left":["radio"]}}}));
        let model = Model::new(cfg);
        assert_eq!(model.row(0)[0].target, Target::Widget(Radio));
        assert!(!Config::parse(&json!({"panel":{"radio":false}})).has(Radio));
        assert!(State::default().player.is_none());
    }

    #[test]
    fn volume_stays_with_the_panel_and_respects_limits() {
        let mut radio = State::default();
        assert_eq!(radio.volume(), 100);
        radio.adjust(-1).unwrap();
        radio.stop();
        assert_eq!(radio.volume(), 95);
        for _ in 0..30 {
            radio.adjust(1).unwrap();
        }
        assert_eq!(radio.volume(), 130);
        for _ in 0..30 {
            radio.adjust(-1).unwrap();
        }
        assert_eq!(radio.volume(), 0);
    }

    #[test]
    fn only_overflowing_labels_scroll_and_damage_stays_inside_the_button() {
        let mut model = Model::new(Config::parse(&json!({})));
        let mut text = Text::new().unwrap();
        let button = |scene: &crate::paint::Scene| {
            scene
                .nodes
                .iter()
                .position(|node| node.chip.target == Target::Widget(Radio))
                .unwrap()
        };
        model.set(
            Radio,
            Reading::new("港台", "", Glyph::Radio).tone(Tone::Active),
        );
        let idle = text.bar(&model, 1920, 30);
        assert!(idle.nodes[button(&idle)].scroll.is_none());
        model.set(
            Radio,
            Reading::new("港台第一台 · 晚間新聞天地".repeat(3), "", Glyph::Radio)
                .tone(Tone::Active),
        );
        let original = text.bar(&model, 1920, 30);
        let mut next = original.clone();
        let n = &mut next.nodes[button(&original)];
        assert_eq!(n.scroll, Some(0));
        n.scroll = Some(40);
        let range = (n.x, n.x + n.w);
        assert_eq!(next.damage(Some(&original)), Some(range));
    }

    #[test]
    fn titles_preserve_menu_size_and_station_targets() {
        let mut radio = State::default();
        let cfg = Config::parse(&json!({}));
        let mut text = Text::new().unwrap();
        let menu = |state: &State| (0..STATIONS.len()).map(|i| state.station(i)).collect();
        let mut before = text.menu(&cfg, menu(&radio), 320);
        radio.shows.insert(
            0,
            guide::Show {
                title: "節目".repeat(50),
                end: 1234,
            },
        );
        let mut after = text.menu(&cfg, menu(&radio), 320);
        for scene in [&mut before, &mut after] {
            scene.constrain_menu(260);
            assert!(scene.w <= 320 && scene.h <= 260);
            assert_eq!(scene.nodes[1].chip.target, Target::Station(0));
        }
        assert_eq!((before.w, before.h), (after.w, after.h));
        assert!(after.nodes[1].chip.text.contains("節目"));
    }

    #[test]
    fn only_terrestrial_stations_with_secure_links_and_marked_web_players() {
        let radio = State::default();
        assert_eq!(STATIONS.len(), 14);
        let mut seen = std::collections::HashSet::new();
        for (i, station) in STATIONS.iter().enumerate() {
            assert!(seen.insert(station.name));
            assert!(station.web.starts_with("https://"));
            let row = radio.station(i);
            assert!(row.text.contains(station.name));
            match station.stream {
                Some(url) => assert!(url.starts_with("https://")),
                None => assert!(row.text.contains("Web")),
            }
        }
    }
}

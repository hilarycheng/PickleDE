//! Read-only streams for desktop events and explicitly enabled account feeds.
use crate::{
    WeakApp,
    config::{
        self,
        Item::{self, *},
    },
    model::{Desktop, Glyph, Reading, Tone},
};
use glib::{ControlFlow, IOCondition, SourceId};
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with};
use serde_json::Value;
use std::{
    cell::Cell,
    env,
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{fs::PermissionsExt, net::UnixStream, process::CommandExt},
    },
    path::PathBuf,
    process::{Child, Command, Stdio},
    rc::Rc,
};

fn send(cmd: &str) -> io::Result<UnixStream> {
    let directory = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("set XDG_RUNTIME_DIR"))?;
    let display = env::var("WAYLAND_DISPLAY")
        .ok()
        .filter(|s| !s.is_empty() && !s.contains('/'))
        .ok_or_else(|| io::Error::other("set WAYLAND_DISPLAY"))?;
    let addr = SocketAddrUnix::new(directory.join(format!("{display}.ctl")))?;
    let fd = socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
        None,
    )?;
    connect(&fd, &addr)?;
    let mut stream = UnixStream::from(fd);
    stream.write_all(format!("{cmd}\n").as_bytes())?;
    Ok(stream)
}

pub fn action(cmd: &str) {
    if let Err(e) = send(cmd) {
        eprintln!("picklede-panel: control socket: {e}");
    }
}

pub fn watch(weak: WeakApp) -> io::Result<Watch> {
    let stream = send("watch desktop")?;
    Ok(Watch::read(stream, None, move |value| {
        let Some(rc) = weak.upgrade() else {
            return;
        };
        let mut app = rc.borrow_mut();
        let state = Desktop::read(&value);
        if app.model.state == state {
            return;
        }
        let lock_changed = state.locked != app.model.state.locked;
        let switched = state.active != app.model.state.active;
        app.model.state = state;
        if app.model.state.locked
            || (switched
                && (app.screen.popup() == Some(crate::paint::Kind::Calendar)
                    || app.screen.radio_open()))
        {
            app.clear_popup();
        }
        if lock_changed {
            app.tick();
        }
        app.redraw();
    }))
}

fn program() -> Option<PathBuf> {
    for name in ["picklede-monitor", "waybar-sysmon"] {
        let local = glib::home_dir().join(".local/bin").join(name);
        if local
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        {
            return Some(local);
        }
        if let Some(path) = glib::find_program_in_path(name) {
            return Some(path);
        }
    }
    None
}

pub fn open_latest() {
    if config::live()
        && let Some(path) = program()
    {
        // Spawn directly so paths containing spaces are passed as a single argument.
        // GLib reaps the short-lived action in the default main context.
        let _ = gio::Subprocess::newv(
            &[path.as_os_str(), "tibo-open".as_ref()],
            gio::SubprocessFlags::STDOUT_SILENCE,
        );
    }
}

pub fn optional(item: Item, weak: WeakApp) -> io::Result<Watch> {
    let key = match item {
        Codex => "codex",
        Tibo => "tibo",
        Weather => "weather",
        _ => return Err(io::Error::other("invalid monitor")),
    };
    if !config::live() {
        return Err(io::Error::other("sample mode"));
    }
    let path = program().ok_or_else(|| io::Error::other("no account feed provider"))?;
    let mut cmd = Command::new(path);
    cmd.arg(key)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .process_group(0);
    // SAFETY: Only an async-signal-safe system call runs between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    let stdout = child.stdout.take().expect("piped stdout");
    if let Err(e) = rustix::io::ioctl_fionbio(&stdout, true) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e.into());
    }
    Ok(Watch::read(stdout, Some(child), move |value| {
        let Some(rc) = weak.upgrade() else {
            return;
        };
        let mut app = rc.borrow_mut();
        let reading = from_json(item, &value, app.model.cfg.dense);
        if app.model.set(item, reading) {
            app.redraw();
        } else {
            app.refresh_hover();
        }
    }))
}

pub fn unavailable(item: Item) -> Reading {
    let name = match item {
        Tibo => "Tibo",
        Codex => "Codex",
        Weather => "Weather",
        _ => "Feed",
    };
    Reading::new(
        format!("{name} —"),
        format!("{name} unavailable\nCheck the optional monitor provider."),
        if item == Weather {
            Glyph::Sun
        } else {
            Glyph::None
        },
    )
    .tone(Tone::Muted)
}

pub fn plain(source: &str) -> String {
    let source = source.replace('\0', "");
    if source.contains(['<', '&'])
        && let Ok((_, text, _)) = pangocairo::pango::parse_markup(&source, '\0')
    {
        return text.to_string();
    }
    source
}

fn from_json(item: Item, v: &Value, dense: bool) -> Reading {
    let Some(raw) = v["text"].as_str() else {
        return unavailable(item);
    };
    let label = plain(raw).split_whitespace().collect::<Vec<_>>().join(" ");
    let mut tip = plain(v["tooltip"].as_str().unwrap_or(""));
    let styled = |key: &str| {
        v["class"] == key
            || v["class"]
                .as_array()
                .is_some_and(|items| items.iter().any(|c| c == key))
    };
    let tone = if styled("unread") || styled("warning") {
        Tone::Warning
    } else if styled("expiring") || styled("critical") {
        Tone::Alert
    } else if styled("unavailable") {
        Tone::Muted
    } else {
        Tone::Normal
    };
    let short = match item {
        Codex if dense => label
            .strip_prefix("Codex (")
            .and_then(|rest| rest.split_once(')'))
            .map(|(value, _)| format!("Codex {value}")),
        Tibo if dense && label.starts_with("Tibo ") => {
            let indicator = if styled("unread") || label.contains(['●', '•']) {
                '●'
            } else {
                '○'
            };
            let warn = if label.ends_with('⚠') { " ⚠" } else { "" };
            Some(format!("Tibo {indicator}{warn}"))
        }
        _ => None,
    };
    if tip.trim().is_empty() {
        tip = label.clone();
    }
    let text = short.unwrap_or(label);
    let text = if text.chars().count() > 42 {
        format!("{}…", text.chars().take(41).collect::<String>())
    } else {
        text
    };
    let (text, glyph) = if item == Weather {
        // The provider wraps a private-use icon in font markup. Draw it ourselves.
        let mut chars = text.chars();
        let icon = chars.next();
        let glyph = match icon {
            Some('\u{e33d}' | '\u{e312}' | '\u{e37e}' | '\u{e313}') => Glyph::Cloud,
            Some('\u{e309}' | '\u{e318}' | '\u{e317}') => Glyph::Rain,
            Some('\u{e31d}') => Glyph::Storm,
            Some('\u{e32b}' | '\u{e379}') => Glyph::Moon,
            _ => Glyph::Sun,
        };
        if matches!(icon, Some('\u{e000}'..='\u{f8ff}' | '?')) && !chars.as_str().trim().is_empty()
        {
            (chars.as_str().trim_start().to_string(), glyph)
        } else {
            (text, glyph)
        }
    } else {
        (text, Glyph::None)
    };
    Reading::new(text, tip.chars().take(8192).collect::<String>(), glyph).tone(tone)
}

/// A single nonblocking stream. An EOF removes the event source before the retry timer runs.
pub struct Watch {
    id: Rc<Cell<Option<SourceId>>>,
    child: Option<Child>,
}

impl Watch {
    pub(crate) fn read(
        mut pipe: impl Read + AsRawFd + 'static,
        child: Option<Child>,
        mut deliver: impl FnMut(Value) + 'static,
    ) -> Self {
        let id = Rc::new(Cell::new(None));
        let token = id.clone();
        let mut data = vec![];
        let source = glib::source::unix_fd_add_local(
            pipe.as_raw_fd(),
            IOCondition::IN | IOCondition::ERR | IOCondition::HUP,
            move |_, cond| {
                let mut chunk = [0u8; 4096];
                let mut finished = false;
                for _ in 0..16 {
                    match pipe.read(&mut chunk) {
                        Ok(0) => {
                            finished = true;
                            break;
                        }
                        Ok(n) => {
                            data.extend_from_slice(&chunk[..n]);
                            let mut start = 0;
                            while let Some(offset) = data[start..].iter().position(|&b| b == b'\n')
                            {
                                let end = start + offset;
                                if let Ok(value) = serde_json::from_slice(&data[start..end]) {
                                    deliver(value);
                                }
                                start = end + 1;
                            }
                            if start > 0 {
                                data.drain(..start);
                            }
                            if data.len() > 65536 {
                                finished = true;
                                break;
                            }
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => {
                            finished = true;
                            break;
                        }
                    }
                }
                if finished || cond.intersects(IOCondition::ERR | IOCondition::HUP) {
                    token.take();
                    ControlFlow::Break
                } else {
                    ControlFlow::Continue
                }
            },
        );
        id.set(Some(source));
        Self { id, child }
    }
    pub fn running(&self) -> bool {
        let id = self.id.take();
        let active = id.is_some();
        self.id.set(id);
        active
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(source) = self.id.take() {
            source.remove();
        }
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn weather_uses_native_icons_and_preserves_measurements() {
        for (icon, glyph) in [
            ('\u{e32b}', Glyph::Moon),
            ('\u{e318}', Glyph::Rain),
            ('\u{e30d}', Glyph::Sun),
            ('\u{e33d}', Glyph::Cloud),
            ('\u{e31d}', Glyph::Storm),
        ] {
            let v = json!({"text":format!("<span font_family='Inconsolata Nerd Font'>{icon}</span>  -14.1°C/100%"),"tooltip":"Forecast"});
            let r = from_json(Weather, &v, true);
            assert_eq!(r.label, "-14.1°C/100%");
            assert_eq!(r.glyph, glyph);
            assert_eq!(r.tip, "Forecast");
        }
        assert_eq!(
            from_json(Weather, &json!({"text":"14.1°C/72%"}), false).label,
            "14.1°C/72%"
        );
    }

    #[test]
    fn compact_feed_keeps_details() {
        let sample = json!({"text":"<b>Codex</b> (73%), B: 16:00","tooltip":"Reset <b>16:00</b>\nWeekly 81%","class":["warning","quota"]});
        let r = from_json(Codex, &sample, true);
        assert_eq!(r.label, "Codex 73%");
        assert_eq!(r.tone, Tone::Warning);
        assert!(r.tip.contains("Reset 16:00"));
        assert_eq!(
            from_json(Codex, &sample, false).label,
            "Codex (73%), B: 16:00"
        );
        let sample = json!({"text":"Tibo ● Article title ⚠","class":"unread"});
        let r = from_json(Tibo, &sample, true);
        assert_eq!(r.label, "Tibo ● ⚠");
        assert!(r.tip.contains("Article title"));
        assert_eq!(r.tone, Tone::Warning);
    }
}

#[cfg(test)]
mod providers {
    use super::*;
    use crate::{App, config::Config, display::Screen};
    use serde_json::json;
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        time::{Duration, Instant},
    };

    fn wait_for(condition: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !condition() {
            assert!(Instant::now() < deadline, "private monitor timed out");
            let context = glib::MainContext::default();
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn config(feeds: &[&str]) -> Config {
        Config::parse(
            &json!({"hidden_modules":["network","clock","tray","cpu","memory","pulseaudio","bluetooth"],
            "panel":{"workspace_only":true,"monitors":feeds}}),
        )
    }

    #[test]
    #[ignore = "temporary HOME and empty search path required"]
    fn private_feeds() {
        let home = glib::home_dir();
        assert!(
            home.parent() == Some(std::path::Path::new("/tmp"))
                && home
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("picklede-panel-test.")
        );
        assert_eq!(env::var_os("XDG_RUNTIME_DIR").unwrap(), home);
        let root = home.join(".local/bin");
        fs::create_dir_all(&root).unwrap();
        assert_eq!(env::var_os("PATH").unwrap(), root);
        let stub = r#"#!/bin/sh
printf '%s %s\n' "${0##*/}" "$1" >> "$HOME/provider.log"
case "$1" in
    tibo) printf '%s\n' '{"text":"Tibo ● Sample","class":"unread","tooltip":"Private test post"}' ;;
    codex) printf '%s\n' '{"text":"Codex (73%)","tooltip":"Private quota"}' ;;
    weather) printf '%s\n' '{"text":"24°C 72%","tooltip":"Private weather"}' ;;
    tibo-open) exit 0 ;;
    *) exit 1 ;;
esac
exec /bin/sleep 12
"#;
        let legacy = root.join("waybar-sysmon");
        let preferred = root.join("picklede-monitor");
        for path in [&legacy, &preferred] {
            let _ = fs::remove_file(path);
        }
        let log = home.join("provider.log");
        let _ = fs::remove_file(&log);
        let provider = |path: &PathBuf| {
            fs::write(path, stub).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        };
        provider(&legacy);
        assert_eq!(program(), Some(legacy.clone()));
        let initial = config(&[]);
        let (screen, _queue) = Screen::open(&initial).unwrap();
        let app = App::new(initial, screen, glib::MainLoop::new(None, false), None);
        app.borrow_mut().services();
        assert!(app.borrow().feeds.is_empty() && !log.exists());
        app.borrow_mut().model.reconfigure(config(&["tibo"]));
        app.borrow_mut().services();
        if !config::live() {
            open_latest();
            assert!(app.borrow().feeds.is_empty() && !log.exists());
            return;
        }
        wait_for(|| {
            app.borrow()
                .model
                .readings
                .get(&Tibo)
                .is_some_and(|r| r.tip == "Private test post")
        });
        assert_eq!(app.borrow().feeds.len(), 1);
        assert_eq!(fs::read_to_string(&log).unwrap(), "waybar-sysmon tibo\n");
        provider(&preferred);
        assert_eq!(program(), Some(preferred));
        app.borrow_mut()
            .model
            .reconfigure(config(&["tibo", "codex", "weather"]));
        app.borrow_mut().services();
        app.borrow_mut().services();
        wait_for(|| {
            app.borrow()
                .model
                .readings
                .get(&Codex)
                .is_some_and(|r| r.label == "Codex (73%)")
                && app
                    .borrow()
                    .model
                    .readings
                    .get(&Weather)
                    .is_some_and(|r| r.label == "24°C 72%")
        });
        assert_eq!(app.borrow().feeds.len(), 3);
        open_latest();
        wait_for(|| {
            fs::read_to_string(&log)
                .unwrap()
                .contains("picklede-monitor tibo-open")
        });
        let log = fs::read_to_string(log).unwrap();
        assert!(log.contains("picklede-monitor weather") && log.contains("picklede-monitor codex"));
        assert_eq!(log.lines().count(), 4);
        app.borrow_mut().feeds.clear();
    }
}

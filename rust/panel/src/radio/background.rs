//! mpv itself is the background player. The session keeps only its control socket.
use super::{AUDIO, STATIONS};
use crate::{App, WeakApp, feed::Watch};
use gio::{Subprocess, SubprocessFlags};
use rustix::net::{
    AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with, sockopt,
};
use serde_json::{Value, json};
use std::{
    env,
    ffi::OsStr,
    fs,
    io::{self, Write},
    os::unix::{
        fs::{FileTypeExt, MetadataExt},
        net::UnixStream,
    },
    path::{Path, PathBuf},
    time::Duration,
};

const UNIT: &str = "picklede-radio.service";
const SILENT: SubprocessFlags =
    SubprocessFlags::STDOUT_SILENCE.union(SubprocessFlags::STDERR_SILENCE);

pub(super) struct Start {
    pub wanted: usize,
    request: Subprocess,
}

impl Start {
    pub fn cancel(self) {
        self.request.force_exit();
        // The manager may have accepted the unit before its socket appeared.
        stop_unit();
    }
}

pub(super) struct Player {
    pub station: Option<usize>,
    control: UnixStream,
    watch: Watch,
}

pub(super) fn runtime() -> Option<PathBuf> {
    let path = PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?);
    private(&path).ok()?;
    Some(path)
}

pub(super) fn private(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if !path.is_absolute()
        || !meta.is_dir()
        || meta.mode() & 0o077 != 0
        || meta.uid() != unsafe { libc::geteuid() }
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

pub(super) fn run(directory: &Path, index: usize, volume: i32) -> Result<Subprocess, crate::Error> {
    let socket = format!(
        "--input-ipc-server={}",
        directory.join("picklede-radio/control").display()
    );
    let unit = format!("--unit={UNIT}");
    let title = format!("--force-media-title={}", STATIONS[index].name);
    let level = format!("--volume={volume}");
    let mut args = vec![
        "/usr/bin/systemd-run",
        "--user",
        "--quiet",
        "--collect",
        "--no-ask-password",
        "--no-block",
        "--service-type=exec",
        "--setenv=OPENBLAS_NUM_THREADS=1",
        &unit,
        "--property=RuntimeDirectory=picklede-radio",
        "--property=RuntimeDirectoryMode=0700",
        "--property=UMask=0077",
        "--property=TimeoutStopSec=3s",
        "--property=StandardOutput=null",
        "--property=StandardError=null",
        "--property=UnsetEnvironment=DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET XAUTHORITY",
        "--",
        "/usr/bin/mpv",
        &socket,
        &title,
        &level,
    ];
    args.extend_from_slice(AUDIO);
    args.extend(["--", STATIONS[index].stream.ok_or("Web-only station")?]);
    Ok(Subprocess::newv(
        &args.into_iter().map(OsStr::new).collect::<Vec<_>>(),
        SILENT,
    )?)
}

fn stop_unit() {
    let _ = Subprocess::newv(
        &[
            "/usr/bin/systemctl",
            "--user",
            "--no-block",
            "--no-ask-password",
            "stop",
            UNIT,
        ]
        .map(OsStr::new),
        SILENT,
    );
}

impl Player {
    fn open(weak: WeakApp) -> io::Result<Self> {
        let dir = runtime()
            .ok_or(io::ErrorKind::NotFound)?
            .join("picklede-radio");
        private(&dir)?;
        let address = SocketAddrUnix::new(dir.join("control"))?;
        let fd = socket_with(
            AddressFamily::UNIX,
            SocketType::STREAM,
            SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
            None,
        )?;
        connect(&fd, &address)?;
        if sockopt::socket_peercred(&fd)?.uid.as_raw() != unsafe { libc::geteuid() } {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let control = UnixStream::from(fd);
        let watch = Watch::read(control.try_clone()?, None, move |event| {
            if let Some(rc) = weak.upgrade() {
                rc.borrow_mut().radio_event(&event);
            }
        });
        let mut player = Self {
            station: None,
            control,
            watch,
        };
        player.send(json!(["observe_property", 1, "force-media-title"]))?;
        player.send(json!(["observe_property", 2, "volume"]))?;
        Ok(player)
    }

    pub fn running(&self) -> bool {
        self.watch.running()
    }

    fn send(&mut self, command: Value) -> io::Result<()> {
        let line = format!("{}\n", json!({"command":command}));
        self.control.write_all(line.as_bytes())
    }

    pub fn volume(&mut self, volume: i32) -> io::Result<()> {
        self.send(json!(["set_property", "volume", volume]))
    }

    fn switch(&mut self, i: usize) -> io::Result<()> {
        let stream = STATIONS[i].stream.ok_or(io::ErrorKind::InvalidInput)?;
        self.send(json!(["loadfile", stream, "replace"]))?;
        self.send(json!([
            "set_property",
            "force-media-title",
            STATIONS[i].name
        ]))?;
        self.station = Some(i);
        Ok(())
    }

    pub fn stop(mut self) {
        if self.send(json!(["quit"])).is_err() {
            stop_unit();
        }
    }
}

impl App {
    pub fn reconnect_radio(&mut self) {
        if self.radio.player.is_none()
            && self.radio.starting.is_none()
            && self.radio.background.as_ref().is_none_or(|p| !p.running())
        {
            self.radio.background = Player::open(self.weak.clone()).ok();
        }
    }

    fn radio_event(&mut self, event: &Value) {
        let Some(player) = self.radio.background.as_mut() else {
            return;
        };
        if event["event"] == "end-file" && event["reason"] == "error" {
            self.radio.failed = player.station.take();
        } else if event["event"] == "property-change" {
            match event["name"].as_str() {
                Some("force-media-title") => {
                    let Some(index) = STATIONS
                        .iter()
                        .position(|s| s.stream.is_some() && event["data"].as_str() == Some(s.name))
                    else {
                        return;
                    };
                    player.station = Some(index);
                    self.radio.failed = None;
                }
                Some("volume") => {
                    let Some(value) = event["data"].as_f64() else {
                        return;
                    };
                    self.radio.volume = Some((value.round() as i32).clamp(0, 130));
                }
                _ => return,
            }
        } else {
            return;
        }
        self.update_radio();
    }

    pub(super) fn play_background(&mut self, i: usize) -> bool {
        if let Some(start) = &mut self.radio.starting {
            start.wanted = i;
            return true;
        }
        self.reconnect_radio();
        if let Some(player) = &mut self.radio.background {
            if player.switch(i).is_err() {
                self.radio.failed = Some(i);
            }
            return true;
        }
        let Some(dir) = runtime() else { return false };
        if !dir
            .join("systemd/private")
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_socket())
            || !Path::new("/usr/bin/mpv").is_file()
        {
            return false;
        }
        let Ok(child) = run(&dir, i, self.radio.volume()) else {
            return false;
        };
        self.radio.starting = Some(Start {
            wanted: i,
            request: child.clone(),
        });
        let weak = self.weak.clone();
        glib::spawn_future_local(async move {
            // --no-block only waits for the user manager to queue the unit.
            // Bound that wait separately from opening the player's control socket.
            let queued =
                glib::future_with_timeout(Duration::from_secs(4), child.wait_check_future()).await;
            if queued.is_err() {
                child.force_exit();
            }
            let accepted = matches!(queued, Ok(Ok(())));
            // A second panel may have won the unit name. Allow a short reconnect
            // even if our request failed, without launching a duplicate player.
            let attempts = if accepted { 60 } else { 10 };
            for attempt in 1..=attempts {
                glib::timeout_future(Duration::from_millis(100)).await;
                let Some(rc) = weak.upgrade() else { return };
                let mut app = rc.borrow_mut();
                let Some(start) = &app.radio.starting else {
                    return;
                };
                if start.request != child {
                    return;
                }
                let index = start.wanted;
                match Player::open(weak.clone()) {
                    Ok(mut player) => {
                        let switched = accepted && i == index || player.switch(index).is_ok();
                        if switched && player.volume(app.radio.volume()).is_ok() {
                            player.station = Some(index);
                            app.radio.background = Some(player);
                        } else {
                            app.radio.failed = Some(index);
                            if accepted {
                                stop_unit();
                            }
                        }
                    }
                    Err(_) if attempt < attempts => continue,
                    Err(_) => {
                        app.radio.failed = Some(index);
                        if accepted || queued.is_err() {
                            stop_unit();
                        }
                    }
                }
                app.radio.starting = None;
                app.update_radio();
                return;
            }
        });
        true
    }
}

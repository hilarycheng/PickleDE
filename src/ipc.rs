use crate::{ServerState, output_size};
use calloop::{Interest, LoopHandle, Mode, PostAction, channel, generic::Generic};
use serde_json::json;
use smithay::reexports::wayland_server::Display;
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::fd::AsFd,
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

pub struct Sink {
    replies: SyncSender<Arc<String>>,
    ready: io::PipeWriter,
    desktop_only: bool,
}

// The panel and settings bridge do not need window titles, geometry or plugin metadata.
// Compare a fixed-size key before allocating any JSON on client frame commits.
#[derive(Default, PartialEq, Eq)]
pub struct DesktopStatus {
    locked: bool,
    confirmed: bool,
    blank: bool,
    active: usize,
    sharing: bool,
    vertical: bool,
    visible: [Option<usize>; crate::desktop::MAX_OUTPUTS],
    assigned: [usize; 10],
    focus: [Option<crate::tree::Id>; 10],
    wallpaper: Option<&'static str>,
}

impl DesktopStatus {
    fn read(state: &ServerState) -> Self {
        if state.shell.locked {
            return Self {
                locked: true,
                confirmed: state.shell.lock_confirmed,
                blank: state.shell.blank,
                ..Self::default()
            };
        }
        let d = &state.desktop;
        Self {
            active: d.active,
            sharing: state.access.enabled,
            vertical: d.visible.len() > 1 && d.vertical,
            visible: std::array::from_fn(|i| d.visible.get(i).copied()),
            assigned: d.assigned,
            focus: std::array::from_fn(|i| d.spaces[i].focus),
            wallpaper: state.config.wallpaper,
            ..Self::default()
        }
    }
}

pub struct Control(PathBuf, u64);
impl Drop for Control {
    fn drop(&mut self) {
        if fs::symlink_metadata(&self.0).is_ok_and(|m| m.ino() == self.1) {
            let _ = fs::remove_file(&self.0);
        }
    }
}

fn path(name: &str) -> io::Result<PathBuf> {
    let runtime = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("set XDG_RUNTIME_DIR"))?;
    if name.is_empty() || name.contains('/') {
        return Err(io::Error::other("expected a display name"));
    }
    Ok(runtime.join(format!("{name}.ctl")))
}

pub(crate) fn connect(path: PathBuf, endpoint: &str) -> io::Result<UnixStream> {
    use smithay::reexports::rustix::net::{
        self, AddressFamily, SocketAddrUnix, SocketFlags, SocketType,
    };
    // A full Unix socket backlog can stall connect before the first write.
    let address = SocketAddrUnix::new(path)?;
    let stream = UnixStream::from(net::socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC,
        None,
    )?);
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    if let Err(error) = net::connect(&stream, &address) {
        if error.kind() == io::ErrorKind::WouldBlock {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("{endpoint} connection timed out"),
            ));
        }
        return Err(error.into());
    }
    Ok(stream)
}

// SO_RCVTIMEO covers one read. Fragments must share the same deadline.
struct ControlReader<'a> {
    stream: &'a UnixStream,
    timeout: Duration,
    deadline: Option<Instant>,
}

impl<'a> ControlReader<'a> {
    fn new(stream: &'a UnixStream, timeout: Duration) -> Self {
        Self {
            stream,
            timeout,
            deadline: Some(Instant::now() + timeout),
        }
    }

    fn begin_message(&mut self, started: bool) {
        // A watch can wait indefinitely until the next update starts.
        self.deadline = started.then(|| Instant::now() + self.timeout);
    }
}

impl Read for ControlReader<'_> {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        if data.is_empty() {
            return Ok(0);
        }
        let expired = || io::Error::new(io::ErrorKind::TimedOut, "control message timed out");
        let remaining = self
            .deadline
            .map(|end| end.saturating_duration_since(Instant::now()));
        if remaining == Some(Duration::ZERO) {
            return Err(expired());
        }
        self.stream.set_read_timeout(remaining)?;
        let count = match self.stream.read(data) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Err(expired()),
            result => result?,
        };
        let now = Instant::now();
        if self.deadline.is_some_and(|end| now >= end) {
            return Err(expired());
        }
        if count > 0 && self.deadline.is_none() {
            self.deadline = Some(now + self.timeout);
        }
        Ok(count)
    }
}

// A partial write can use the entire SO_SNDTIMEO budget and still report success.
struct ControlWriter<'a> {
    stream: &'a UnixStream,
    deadline: Instant,
}

impl<'a> ControlWriter<'a> {
    fn new(stream: &'a UnixStream) -> Self {
        Self {
            stream,
            deadline: Instant::now() + Duration::from_secs(2),
        }
    }
}

impl Write for ControlWriter<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let expired = || io::Error::new(io::ErrorKind::TimedOut, "control write timed out");
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(expired());
        }
        self.stream.set_write_timeout(Some(remaining))?;
        match self.stream.write(data) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Err(expired()),
            result => result,
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

fn watch_connected(input: &impl AsFd, peer: &impl AsFd) -> io::Result<bool> {
    use smithay::reexports::rustix::{
        event::{PollFd, PollFlags, poll},
        io::Errno,
    };
    // An empty mask still reports a reader going away, without polling for writability.
    let mut fds = [
        PollFd::new(input, PollFlags::IN),
        PollFd::new(peer, PollFlags::empty()),
    ];
    loop {
        match poll(&mut fds, None) {
            Err(Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
            Ok(_) => return Ok(fds[1].revents().is_empty()),
        }
    }
}

fn waybar_label(message: &str) -> Result<String, serde_json::Error> {
    #[derive(serde::Deserialize)]
    struct Workspace {
        id: u8,
        visible: bool,
        focus: Option<u64>,
    }
    #[derive(serde::Deserialize)]
    struct Status {
        locked: Option<bool>,
        sharing: Option<bool>,
        active: Option<u8>,
        #[serde(default)]
        workspaces: Vec<Workspace>,
    }
    // Skip window titles and other fields that never appear in the panel.
    let state: Status = serde_json::from_str(message)?;
    if state.locked == Some(true) {
        return Ok("Locked".into());
    }
    let mut label = String::new();
    for ws in state.workspaces {
        if ws.visible || ws.focus.is_some() {
            if !label.is_empty() {
                label.push_str("  ");
            }
            if Some(ws.id) == state.active {
                label.push_str(&format!("[{}]", ws.id));
            } else {
                label.push_str(&ws.id.to_string());
            }
        }
    }
    if state.sharing == Some(true) {
        label.push_str("  • Sharing enabled");
    }
    Ok(label)
}

pub fn cli(args: Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    let name = env::var("WAYLAND_DISPLAY")?;
    let waybar = args == ["waybar"];
    let mut request = if waybar {
        "watch desktop".to_owned()
    } else if matches!(args.first().map(String::as_str), Some("exec")) {
        format!(
            "exec {}",
            shlex::try_join(args[1..].iter().map(String::as_str))?
        )
    } else if args.first().is_some_and(|s| s == "launch") {
        let sep = args
            .iter()
            .position(|s| s == "--")
            .ok_or("expected -- PROGRAM")?;
        format!(
            "{} -- {}",
            args[..sep].join(" "),
            shlex::try_join(args[sep + 1..].iter().map(String::as_str))?
        )
    } else {
        args.join(" ")
    };
    if request.is_empty() || request.len() > 8192 || request.contains(['\r', '\n', '\0']) {
        return Err("invalid command".into());
    }
    let mut stream = connect(path(&name)?, "control")?;
    writeln!(ControlWriter::new(&stream), "{request}")?;
    let mut reader = BufReader::new(ControlReader::new(&stream, Duration::from_secs(5)));
    let mut streaming = false;
    let mut previous = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            if streaming {
                return Ok(());
            }
            return Err("lost compositor connection".into());
        }
        if !line.ends_with('\n') {
            return Err("incomplete compositor reply".into());
        }
        if let Some(message) = line.strip_prefix("error ") {
            // The panel can restart after a package update while the old server still runs.
            if !streaming
                && request == "watch desktop"
                && matches!(
                    message.trim_end(),
                    "unknown window command or wrong argument count" | "session locked"
                )
            {
                drop(reader);
                request = "watch".to_owned();
                stream = connect(path(&name)?, "control")?;
                writeln!(ControlWriter::new(&stream), "{request}")?;
                reader = BufReader::new(ControlReader::new(&stream, Duration::from_secs(5)));
                continue;
            }
            return Err(message.trim_end().to_owned().into());
        }
        if line == "png\n" {
            // A socket write timeout also produces EOF. Keep partial images off stdout.
            let mut data = crate::capture::PngBuffer::new()?;
            // The transfer has its own budget after the compositor encodes the image.
            reader.get_mut().begin_message(true);
            io::copy(&mut reader, &mut data)?;
            let data = data.as_slice();
            if !data.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
                || !data.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82")
            {
                return Err("incomplete screenshot".into());
            }
            io::stdout().write_all(data)?;
            return Ok(());
        }
        if waybar {
            let label = waybar_label(&line)?;
            if previous.as_ref() != Some(&label) {
                let mut out = io::stdout().lock();
                writeln!(out, "{}", json!({"text":label}))?;
                out.flush()?;
                previous = Some(label);
            }
        } else {
            io::stdout().write_all(line.as_bytes())?;
            io::stdout().flush()?;
        }
        if !matches!(request.as_str(), "watch" | "watch desktop") {
            return Ok(());
        }
        let buffered = !reader.buffer().is_empty();
        if !buffered && !watch_connected(&stream, &io::stdout())? {
            return Ok(());
        }
        reader.get_mut().begin_message(buffered);
        streaming = true;
    }
}

enum Message {
    Text(
        String,
        SyncSender<Arc<String>>,
        std::sync::Weak<()>,
        Option<io::PipeWriter>,
    ),
    WatchClosed,
    Capture(String, SyncSender<Result<crate::capture::Image, String>>),
    Clipboard(SyncSender<Result<crate::clipboard::Search, &'static str>>),
}
fn serve(stream: UnixStream, tx: channel::SyncSender<Message>) -> io::Result<()> {
    let timeout = Duration::from_secs(2);
    let reply = || ControlWriter::new(&stream);
    let mut msg = String::new();
    BufReader::new(ControlReader::new(&stream, timeout).take(8194)).read_line(&mut msg)?;
    if !msg.ends_with('\n') || msg.len() > 8193 || msg.contains(['\0', '\r']) {
        return writeln!(reply(), "error invalid request");
    }
    msg.pop();
    if msg == "clipboard" || msg.starts_with("clipboard search") {
        let query = msg
            .strip_prefix("clipboard search")
            .unwrap_or("")
            .trim_start();
        let (send, receive) = mpsc::sync_channel(1);
        if tx.try_send(Message::Clipboard(send)).is_err() {
            return writeln!(reply(), "error busy");
        }
        let result = receive
            .recv_timeout(Duration::from_secs(5))
            .map_err(io::Error::other)?
            .and_then(|snapshot| snapshot.run(query));
        return match result {
            Ok(line) => writeln!(reply(), "{line}"),
            Err(e) => writeln!(reply(), "error {e}"),
        };
    }
    if msg.split_whitespace().next() == Some("screenshot") {
        let (send, receive) = mpsc::sync_channel(1);
        if tx.try_send(Message::Capture(msg, send)).is_err() {
            return writeln!(reply(), "error busy");
        }
        let result = receive
            .recv_timeout(Duration::from_secs(5))
            .map_err(io::Error::other)?;
        match result.and_then(crate::capture::Image::encode) {
            Ok(image) => {
                let mut output = reply();
                writeln!(output, "png")?;
                return image.write_to(output);
            }
            Err(e) => return writeln!(reply(), "error {e}"),
        }
    }
    let (mut updates, ready) = if matches!(msg.as_str(), "watch" | "watch desktop") {
        // Poll for a queued update and peer closure together, without idle wakeups.
        let (read, write) = io::pipe()?;
        smithay::reexports::rustix::io::ioctl_fionbio(&write, true)?;
        (Some(read), Some(write))
    } else {
        (None, None)
    };
    let (sender, replies) = mpsc::sync_channel(4);
    let live = Arc::new(());
    if tx
        .try_send(Message::Text(msg, sender, Arc::downgrade(&live), ready))
        .is_err()
    {
        return writeln!(reply(), "error busy");
    }
    let result = (|| {
        while let Ok(line) = replies.recv_timeout(Duration::from_secs(5)) {
            writeln!(reply(), "{line}")?;
            let Some(input) = &mut updates else { break };
            if line.starts_with("error ")
                || !watch_connected(input, &stream)?
                || input.read(&mut [0])? == 0
            {
                break;
            }
        }
        Ok(())
    })();
    if updates.is_some() {
        drop(live);
        let _ = tx.try_send(Message::WatchClosed);
    }
    result
}

pub fn attach(
    handle: &LoopHandle<'static, (Display<ServerState>, ServerState)>,
    name: &str,
) -> Result<Control, Box<dyn std::error::Error>> {
    let path = path(name)?;
    let listener = UnixListener::bind(&path)?;
    let guard = Control(path.clone(), fs::symlink_metadata(&path)?.ino());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    let (tx, rx) = channel::sync_channel::<Message>(32);
    let clients = Arc::new(());
    handle.insert_source(
        Generic::new(listener, Interest::READ, Mode::Level),
        move |_, listener, _| {
            if let Ok((stream, _)) = listener.accept()
                && Arc::strong_count(&clients) <= 32
            {
                let slot = clients.clone();
                let send = tx.clone();
                let _ = thread::Builder::new()
                    .name("control".into())
                    .spawn(move || {
                        let _slot = slot;
                        let _ = serve(stream, send);
                    });
            }
            Ok(PostAction::Continue)
        },
    )?;
    handle.insert_source(rx, |event, _, (display, state)| {
        if let channel::Event::Msg(Message::Capture(cmd, send)) = event {
            let _ = send.try_send(state.screenshot(&cmd));
        } else if let channel::Event::Msg(Message::Clipboard(send)) = event {
            let _ = send.try_send(if state.shell.locked {
                Err("session locked")
            } else {
                state.clipboard.search_snapshot()
            });
        } else if let channel::Event::Msg(Message::WatchClosed) = event {
            state.listeners.retain(|(_, live)| live.strong_count() != 0);
            if !state.listeners.iter().any(|(sink, _)| !sink.desktop_only) {
                state.last_snapshot = None;
            }
            if !state.listeners.iter().any(|(sink, _)| sink.desktop_only) {
                state.last_desktop_status = None;
            }
        } else if let channel::Event::Msg(Message::Text(msg, sink, live, ready)) = event {
            if live.strong_count() == 0 {
                return;
            }
            let result = match msg.as_str() {
                "clipboard usage" if !state.shell.locked => Ok(Arc::new(state.clipboard.usage())),
                "query" | "watch" | "watch desktop" => {
                    let desktop_only = msg == "watch desktop";
                    let snapshot = state.snapshot_for(desktop_only);
                    if let Some(ready) = ready {
                        state.listeners.retain(|(_, live)| live.strong_count() != 0);
                        state.listeners.push((
                            Sink {
                                replies: sink.clone(),
                                ready,
                                desktop_only,
                            },
                            live,
                        ));
                        if desktop_only {
                            state.last_desktop_status = Some(DesktopStatus::read(state));
                        } else {
                            state.last_snapshot = Some(snapshot.clone());
                        }
                    }
                    Ok(snapshot)
                }
                _ => {
                    let mut published = false;
                    let reply = state.command(&msg).and_then(|()| {
                        published = state.render_if_needed().map_err(|e| e.to_string())?;
                        display.flush_clients().map_err(|e| e.to_string())?;
                        Ok(Arc::new("ok".into()))
                    });
                    // Sharing and plugin changes can update a snapshot without a redraw.
                    if !published {
                        state.publish();
                    }
                    reply
                }
            };
            let line = result
                .unwrap_or_else(|e| Arc::new(format!("error {}", e.replace(['\n', '\r'], " "))));
            let _ = sink.try_send(line);
        }
    })?;
    Ok(guard)
}

impl ServerState {
    pub fn snapshot(&self) -> Arc<String> {
        self.snapshot_for(false)
    }

    fn snapshot_for(&self, desktop_only: bool) -> Arc<String> {
        if self.shell.locked {
            return Arc::new(json!({
                "locked": true, "lock_confirmed": self.shell.lock_confirmed, "blank": self.shell.blank
            }).to_string());
        }
        let d = &self.desktop;
        let (width, height) = output_size();
        let outputs: Vec<_> = d
            .visible
            .iter()
            .enumerate()
            .map(|(i, ws)| {
                let (x, y) = d.origin(i);
                json!({"id":i+1,"x":x,"y":y,"width":width,"height":height,"workspace":ws+1})
            })
            .collect();
        let workspaces:Vec<_>=d.spaces.iter().enumerate().map(|(i,s)|json!({
            "id":i+1,"output":d.assigned[i]+1,"visible":d.visible.contains(&i),"focus":s.focus
        })).collect();
        if desktop_only {
            return Arc::new(
                json!({
                    "active":d.active+1, "sharing":self.access.enabled,
                    "outputs":outputs, "workspaces":workspaces, "wallpaper":self.config.wallpaper
                })
                .to_string(),
            );
        }
        let mut windows: Vec<_> = self
            .windows
            .iter()
            .filter_map(|(id, top)| {
                let ws = d.locate(*id)?;
                let rect = self.tiles.iter().find(|t| &t.toplevel == top).map(|t| {
                    let r = t.rect;
                    [r.loc.x, r.loc.y, r.size.w, r.size.h]
                });
                let s = &d.spaces[ws];
                let (app_id,title)=crate::placement::metadata(top);
                Some(
                    json!({"id":id,"app_id":app_id,"title":title,"group":self.placement.members.get(id),
                    "locked":self.placement.group(*id).is_some_and(|g|g.locked),
                    "workspace":ws+1,"rect":rect,"floating":s.floating(*id),
                "fullscreen":s.fullscreen==Some(*id),"scratchpad":s.hidden(*id)}),
                )
            })
            .collect();
        for (id, window) in &self.x11.windows {
            let Some(ws) = d.locate(*id) else { continue };
            let rect = self
                .x11
                .views
                .iter()
                .find(|(i, _)| i == id)
                .map(|(_, v)| [v.rect.loc.x, v.rect.loc.y, v.rect.size.w, v.rect.size.h]);
            let s = &d.spaces[ws];
            windows.push(json!({"id":id,"x11":true,"app_id":window.class(),"title":window.title(),
                "group":self.placement.members.get(id),"locked":self.placement.group(*id).is_some_and(|g|g.locked),
                "workspace":ws+1,"rect":rect,"floating":s.floating(*id),"fullscreen":s.fullscreen==Some(*id),"scratchpad":s.hidden(*id)}));
        }
        Arc::new(
            json!({"active":d.active+1,"default_layout":self.config.default_layout,"sharing":self.access.enabled,
            "xwayland":self.x11.enabled.unwrap_or(false),"x11_display":self.x11.display,
            "xwayland_configured":self.config.xwayland,
            "xwayland_next_login":self.config.xwayland && !self.config.wayland_only,
            "login_size":self.config.login_size,
            "region_extent":self.config.region_extent,
            "windows":windows,"outputs":outputs,
            "theme":self.config.theme.as_ref().map(|t| &t.name),
            "panel":self.config.panel,
            "wallpaper":self.config.wallpaper,
            "hidden_modules":self.config.hidden_modules,
            "tab_height":d.current().tab_height(),
            "workspaces":workspaces,"regions":self.config.regions,"plugins":self.plugins.keys().collect::<Vec<_>>()})
            .to_string(),
        )
    }
    pub fn publish(&mut self) {
        if self.listeners.iter().any(|(sink, _)| sink.desktop_only) {
            let status = DesktopStatus::read(self);
            if self.last_desktop_status.as_ref() != Some(&status) {
                let snapshot = self.snapshot_for(true);
                self.listeners.retain_mut(|(sink, live)| {
                    live.strong_count() != 0
                        && (!sink.desktop_only
                            || (sink.replies.try_send(snapshot.clone()).is_ok()
                                && sink.ready.write_all(&[1]).is_ok()))
                });
                self.last_desktop_status = Some(status);
            }
        } else {
            self.last_desktop_status = None;
        }
        if !self.listeners.iter().any(|(sink, _)| !sink.desktop_only) {
            self.last_snapshot = None;
            return;
        }
        let snapshot = self.snapshot();
        if self.last_snapshot.as_ref() != Some(&snapshot) {
            self.listeners.retain_mut(|(sink, live)| {
                live.strong_count() != 0
                    && (sink.desktop_only
                        || (sink.replies.try_send(snapshot.clone()).is_ok()
                            && sink.ready.write_all(&[1]).is_ok()))
            });
            self.last_snapshot = Some(snapshot);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn waybar_follows_occupied_workspaces_and_hides_details_while_locked() {
        let mut state = serde_json::json!({
            "active":2, "sharing":true,
            "workspaces":[{"id":1,"visible":false,"focus":12},{"id":2,"visible":true},
                {"id":3,"visible":false},{"id":4,"visible":true}]
        });
        assert_eq!(
            super::waybar_label(&state.to_string()).unwrap(),
            "1  [2]  4  • Sharing enabled"
        );
        state["locked"] = true.into();
        assert_eq!(super::waybar_label(&state.to_string()).unwrap(), "Locked");
        assert!(super::waybar_label("{").is_err());
    }

    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn headless_workload_slow_screenshot_reader() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        state.command("outputs 2").unwrap();
        state.render_if_needed().unwrap();
        let small = "screenshot 0 0 1 1";
        let held: Vec<_> = (0..3).map(|_| state.screenshot(small).unwrap()).collect();
        let (mut client, server) = UnixStream::pair().unwrap();
        smithay::reexports::rustix::net::sockopt::set_socket_send_buffer_size(&server, 1024)
            .unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (tx, rx) = channel::sync_channel(1);
        let worker = thread::spawn(move || serve(server, tx));
        writeln!(client, "screenshot").unwrap();
        let Message::Capture(command, send) = rx.recv().unwrap() else {
            panic!("expected a screenshot job");
        };
        let rss = || {
            std::fs::read_to_string("/proc/self/smaps_rollup")
                .ok()?
                .lines()
                .find(|line| line.starts_with("Rss:"))?
                .split_whitespace()
                .nth(1)?
                .parse::<u64>()
                .ok()
        };
        let before = rss();
        assert!(send.send(state.screenshot(&command)).is_ok());
        let mut header = [0; 4];
        client.read_exact(&mut header).unwrap();
        assert_eq!(&header, b"png\n");
        // The reply exceeds the tiny socket buffer. Keep its slot until the last byte is sent.
        assert!(!worker.is_finished());
        assert!(matches!(state.screenshot(small), Err(e) if e == "capture busy"));
        let blocked = rss();
        let mut encoded = Vec::new();
        client.read_to_end(&mut encoded).unwrap();
        worker.join().unwrap().unwrap();
        let image = png::Decoder::new(std::io::Cursor::new(&encoded))
            .read_info()
            .unwrap();
        assert_eq!((image.info().width, image.info().height), (2560, 720));
        assert!(encoded.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82"));
        assert!(state.screenshot(small).is_ok());
        drop(held);
        if let (Some(before), Some(blocked)) = (before, blocked) {
            println!(
                "headless slow PNG reader: {} bytes, blocked RSS increase {} KiB",
                encoded.len(),
                blocked.saturating_sub(before)
            );
        }
    }

    fn listen(
        state: &mut ServerState,
        desktop_only: bool,
    ) -> (Arc<()>, io::PipeReader, mpsc::Receiver<Arc<String>>) {
        let live = Arc::new(());
        let (read, ready) = io::pipe().unwrap();
        let (replies, events) = mpsc::sync_channel(4);
        state.listeners.push((
            Sink {
                replies,
                ready,
                desktop_only,
            },
            Arc::downgrade(&live),
        ));
        (live, read, events)
    }

    #[test]
    fn subscribers_see_rendered_commands_and_idle_sharing_shortcuts() {
        use smithay::{backend::input::KeyState, input::keyboard::Keycode};

        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let (_a, _ar, brief) = listen(&mut state, true);
        let (_b, _br, full) = listen(&mut state, false);
        let check = |sharing: bool| {
            for events in [&brief, &full] {
                let event: serde_json::Value =
                    serde_json::from_str(&events.try_recv().unwrap()).unwrap();
                assert_eq!(event["active"], 2);
                assert_eq!(event["sharing"], sharing);
                assert!(matches!(events.try_recv(), Err(mpsc::TryRecvError::Empty)));
            }
        };
        state.command("share start").unwrap();
        state.command("workspace 2").unwrap();
        assert!(state.render_if_needed().unwrap());
        check(true);
        state
            .config
            .bindings
            .insert("a".into(), "share stop".into());
        for key in [KeyState::Pressed, KeyState::Released] {
            state.keyboard_key(Keycode::from(30u32 + 8), key, 1);
        }
        assert!(!state.render_if_needed().unwrap());
        check(false);
    }

    #[test]
    fn desktop_status_skips_private_changes_and_redacts_both_streams_on_lock() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let (_a, _ar, brief) = listen(&mut state, true);
        let (_b, _br, full) = listen(&mut state, false);
        let check = |state: &mut ServerState| {
            state.publish();
            let compact: serde_json::Value =
                serde_json::from_str(&brief.try_recv().unwrap()).unwrap();
            let complete: serde_json::Value =
                serde_json::from_str(&full.try_recv().unwrap()).unwrap();
            if state.shell.locked {
                assert_eq!(compact, complete);
                assert_eq!(compact.as_object().unwrap().len(), 3);
                assert_eq!(compact["locked"], true);
            } else {
                assert_eq!(compact.as_object().unwrap().len(), 5);
                for key in ["active", "outputs", "workspaces", "sharing", "wallpaper"] {
                    assert_eq!(compact[key], complete[key]);
                }
                assert!(compact.get("windows").is_none());
                assert!(complete.get("windows").is_some());
            }
            state.publish();
            assert!(brief.try_recv().is_err());
            assert!(full.try_recv().is_err());
        };
        check(&mut state);
        state.command("outputs 1 vertical").unwrap();
        state.publish();
        assert!(brief.try_recv().is_err());
        assert!(full.try_recv().is_err());
        state.config.regions.insert("private".into(), [1, 2, 3, 4]);
        state.publish();
        assert!(brief.try_recv().is_err());
        assert!(full.try_recv().unwrap().contains("private"));
        state.command("workspace 2").unwrap();
        check(&mut state);
        state.command("outputs 2 horizontal").unwrap();
        check(&mut state);
        state.command("outputs 2 vertical").unwrap();
        check(&mut state);
        state.desktop.current_mut().insert(47);
        check(&mut state);
        state.access.enabled = true;
        check(&mut state);
        state.config.wallpaper = Some("solid");
        check(&mut state);
        state.isolate();
        check(&mut state);
        state.shell.lock_confirmed = true;
        check(&mut state);
        state.shell.blank = true;
        check(&mut state);
        state.desktop.switch(4);
        state.publish();
        assert!(brief.try_recv().is_err());
        assert!(full.try_recv().is_err());
        state.shell.locked = false;
        state.shell.blank = false;
        check(&mut state);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn headless_workload_unchanged_subscriptions() {
        use smithay::reexports::rustix::time::{ClockId, clock_gettime};
        let thread_ns = || {
            Duration::try_from(clock_gettime(ClockId::ThreadCPUTime))
                .unwrap()
                .as_nanos()
        };
        for desktop_only in [false, true] {
            let display = Display::<ServerState>::new().unwrap();
            let mut state = ServerState::new(&display.handle()).unwrap();
            let (_live, _read, events) = listen(&mut state, desktop_only);
            state.publish();
            events.try_recv().unwrap();
            let start = thread_ns();
            for _ in 0..1024 {
                state.publish();
            }
            let ns = thread_ns() - start;
            assert!(matches!(events.try_recv(), Err(mpsc::TryRecvError::Empty)));
            assert_eq!(state.last_snapshot.is_none(), desktop_only);
            println!(
                "headless watch{}: 1024 unchanged frames, thread CPU {:.1} us total",
                if desktop_only { " desktop" } else { "" },
                ns as f64 / 1000.
            );
        }
    }

    #[test]
    fn partial_writes_do_not_restart_the_reply_deadline() {
        let (stream, mut peer) = UnixStream::pair().unwrap();
        smithay::reexports::rustix::net::sockopt::set_socket_send_buffer_size(&stream, 4096)
            .unwrap();
        let mut reply = ControlWriter::new(&stream);
        let deadline = Instant::now() + Duration::from_millis(30);
        reply.deadline = deadline;
        let bytes = [1; 65536];
        let sent = reply.write(&bytes).unwrap();
        assert!(sent > 0 && sent < bytes.len());
        assert_eq!(reply.deadline, deadline);
        // Even a writable socket cannot resume a message after its deadline.
        peer.read_exact(&mut vec![0; sent]).unwrap();
        thread::sleep(deadline.saturating_duration_since(Instant::now()));
        let err = reply.write_all(&bytes[sent..]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        writeln!(ControlWriter::new(&stream), "ok").unwrap();
        let mut line = [0; 3];
        peer.read_exact(&mut line).unwrap();
        assert_eq!(&line, b"ok\n");
    }

    #[test]
    fn control_fragments_do_not_extend_the_message_deadline() {
        let (stream, mut peer) = UnixStream::pair().unwrap();
        let mut reader = ControlReader::new(&stream, Duration::from_secs(5));
        let deadline = reader.deadline.unwrap();
        peer.write_all(b"qu").unwrap();
        let mut data = [0];
        reader.read_exact(&mut data).unwrap();
        assert_eq!(&data, b"q");
        assert_eq!(reader.deadline, Some(deadline));
        reader.deadline = Some(Instant::now());
        let error = reader.read(&mut data).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn only_an_idle_watch_waits_without_a_deadline() {
        let (stream, mut peer) = UnixStream::pair().unwrap();
        let mut reader = ControlReader::new(&stream, Duration::from_secs(5));
        reader.begin_message(false);
        assert!(reader.deadline.is_none());
        peer.write_all(b"{").unwrap();
        reader.read_exact(&mut [0]).unwrap();
        assert!(reader.deadline.is_some());
        reader.begin_message(false);
        reader.begin_message(true);
        assert!(reader.deadline.is_some());
        let mut stalled = ControlReader::new(&stream, Duration::from_millis(10));
        let error = stalled.read(&mut [0]).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }
}

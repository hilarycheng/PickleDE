use anyhow::{Context, Result, bail, ensure};
use gio::prelude::*;
use glib::{Priority, future_with_timeout, timeout_future};
use serde_json::Value;
use std::{
    cell::Cell,
    env, fs,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::PathBuf,
    time::Duration,
};

const TIMEOUT: Duration = Duration::from_secs(2);
const FRAME_TIMEOUT: Duration = Duration::from_secs(5);
const QUERY_LIMIT: usize = 4 * 1024 * 1024;
const WATCH_LIMIT: usize = 64 * 1024;

pub struct Endpoint {
    path: PathBuf,
    identity: (u64, u64),
    legacy_watch: Cell<bool>,
}

impl Endpoint {
    pub fn from_env() -> Result<Self> {
        let runtime =
            PathBuf::from(env::var_os("XDG_RUNTIME_DIR").context("Missing runtime directory")?);
        let name = env::var("WAYLAND_DISPLAY")?;
        ensure!(
            runtime.is_absolute() && !name.is_empty() && !name.contains('/'),
            "Invalid compositor endpoint"
        );
        let path = runtime.join(format!("{name}.ctl"));
        let stat = fs::symlink_metadata(&path)?;
        ensure!(stat.file_type().is_socket(), "Expected a control socket");
        Ok(Self {
            path,
            identity: (stat.dev(), stat.ino()),
            legacy_watch: Cell::new(false),
        })
    }

    pub fn current(&self) -> bool {
        fs::symlink_metadata(&self.path)
            .is_ok_and(|s| s.file_type().is_socket() && (s.dev(), s.ino()) == self.identity)
    }

    // Stop even when a replacement compositor reuses the display name during an idle watch.
    pub fn monitor(&self, quit: impl Fn() + 'static) -> Result<gio::FileMonitor> {
        let file = gio::File::for_path(&self.path);
        let monitor = file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)?;
        monitor.connect_changed(move |_, _, _, _| quit());
        Ok(monitor)
    }

    async fn open(&self, request: &str) -> Result<Channel> {
        ensure!(self.current(), "Compositor changed");
        ensure!(
            request.len() <= 8192 && !request.contains(['\0', '\r', '\n']),
            "Invalid control request"
        );
        let client = gio::SocketClient::new();
        client.set_enable_proxy(false);
        let connection = client
            .connect_future(&gio::UnixSocketAddress::new(&self.path))
            .await?;
        ensure!(self.current(), "Compositor changed");
        let (_, written, error) = connection
            .output_stream()
            .write_all_future(format!("{request}\n").into_bytes(), Priority::DEFAULT)
            .await
            .map_err(|(_, error)| error)?;
        if let Some(error) = error {
            return Err(error.into());
        }
        ensure!(written == request.len() + 1, "Incomplete control request");
        Ok(Channel {
            connection,
            pending: Vec::new(),
        })
    }

    pub async fn send(&self, request: &str) -> Result<String> {
        future_with_timeout(TIMEOUT, async {
            self.open(request).await?.line(QUERY_LIMIT).await
        })
        .await?
    }

    pub async fn query(&self) -> Result<Value> {
        Ok(serde_json::from_str(&self.send("query").await?)?)
    }

    pub async fn watch(&self, mut event: impl FnMut(Value)) {
        let mut wait = Duration::from_millis(250);
        while self.current() {
            let request = if self.legacy_watch.get() {
                "watch"
            } else {
                "watch desktop"
            };
            let result = self
                .subscribe(request, |snapshot| {
                    wait = Duration::from_millis(250);
                    event(snapshot);
                })
                .await;
            if !self.current() {
                return;
            }
            if let Err(error) = result {
                // After a crash the socket inode may survive without its listener.
                // Leave the replacement session to start its own settings bridge.
                if error
                    .downcast_ref::<glib::Error>()
                    .is_some_and(|e| e.matches(gio::IOErrorEnum::ConnectionRefused))
                {
                    return;
                }
                if request == "watch desktop"
                    && matches!(
                        error.to_string().as_str(),
                        "unknown window command or wrong argument count" | "session locked"
                    )
                {
                    self.legacy_watch.set(true);
                    continue;
                }
                eprintln!("picklede-settings: watch: {error}");
            }
            timeout_future(wait).await;
            wait = (wait * 2).min(Duration::from_secs(4));
        }
    }

    async fn subscribe(&self, request: &str, mut event: impl FnMut(Value)) -> Result<()> {
        let mut channel = future_with_timeout(TIMEOUT, self.open(request)).await??;
        let limit = if request == "watch" {
            QUERY_LIMIT
        } else {
            WATCH_LIMIT
        };
        loop {
            // Each incomplete frame shares a single deadline. An idle subscription has none.
            let line = future_with_timeout(FRAME_TIMEOUT, channel.line(limit)).await??;
            if !self.current() {
                return Ok(());
            }
            let snapshot: Value = serde_json::from_str(&line)?;
            ensure!(snapshot.is_object(), "Invalid desktop snapshot");
            event(snapshot);
            if channel.pending.is_empty() {
                channel.read().await?;
            }
        }
    }
}

struct Channel {
    connection: gio::SocketConnection,
    pending: Vec<u8>,
}

impl Channel {
    async fn read(&mut self) -> Result<()> {
        let block = self
            .connection
            .input_stream()
            .read_bytes_future(8192, Priority::DEFAULT)
            .await?;
        ensure!(!block.is_empty(), "Control socket closed");
        self.pending.extend_from_slice(&block);
        Ok(())
    }

    async fn line(&mut self, limit: usize) -> Result<String> {
        let mut position = 0;
        loop {
            if let Some(offset) = self.pending[position..].iter().position(|&c| c == b'\n') {
                let end = position + offset;
                ensure!(end <= limit, "Control reply too long");
                let line = std::str::from_utf8(&self.pending[..end])?.to_owned();
                self.pending.drain(..=end);
                if let Some(message) = line.strip_prefix("error ") {
                    bail!("{message}");
                }
                return Ok(line);
            }
            position = self.pending.len();
            ensure!(position <= limit, "Control reply too long");
            self.read().await?;
        }
    }
}

//! A private pair of pipes ties the opt-in recorder to this login, even on a crash.
use crate::ServerState;
use std::{
    io::{Read, Write},
    process::{Child, Stdio},
};

#[derive(Default)]
pub(crate) struct Recorder {
    child: Option<Child>,
    status: Option<&'static str>,
    restart: bool,
}

impl Recorder {
    // The compositor never waits for diagnostics. Only state changes use the pipes.
    fn read_status(&mut self) {
        let Some(output) = self.child.as_mut().and_then(|c| c.stdout.as_mut()) else {
            return;
        };
        let mut buf = [0u8; 64];
        if let Ok(n @ 1..) = output.read(&mut buf) {
            self.status = Some(match buf[n - 1] {
                b'T' => "tracing",
                b'J' => "journal-only",
                b'K' => "kernel-unavailable",
                b'N' => "kernel-empty",
                b'W' => "kernel-timeout",
                b'B' => "busy",
                b'D' => "storage-unavailable",
                b'E' => "journal-ended",
                _ => "failed",
            });
        }
    }

    pub(crate) fn status(&mut self) -> &'static str {
        if !self.stopping() {
            self.read_status();
        }
        self.status.unwrap_or("off")
    }

    pub(crate) fn resume_trace(&mut self) {
        if let Some(input) = self.child.as_mut().and_then(|c| c.stdin.as_mut()) {
            let _ = input.write(b"R");
        }
    }

    fn stopping(&self) -> bool {
        self.child.as_ref().is_some_and(|c| c.stdin.is_none())
    }
}

impl ServerState {
    pub(crate) fn set_recording(&mut self, start: bool) {
        let recorder = &mut self.recorder;
        let enabled = self.config.gpu_recording;
        if !start || !enabled {
            recorder.restart = false;
            recorder.status = if let Some(child) = recorder.child.as_mut() {
                // EOF lets the recorder save a pending incident and reap journalctl.
                child.stdin.take();
                Some("stopping")
            } else {
                enabled.then_some("paused")
            };
            return;
        }
        if recorder.child.is_some() {
            recorder.restart = recorder.stopping();
            return;
        }
        let result = self.spawn_recorder();
        match result {
            Ok(child) => {
                self.recorder.child = Some(child);
                self.recorder.status = Some("starting");
            }
            Err(err) => {
                eprintln!("GPU capture unavailable: {err}");
                self.recorder.status = Some("failed");
            }
        }
    }

    fn spawn_recorder(&mut self) -> Result<Child, String> {
        let path = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name("picklede-tools");
        let args = [
            path.into_os_string()
                .into_string()
                .map_err(|_| "invalid tools path")?,
            "gpu-capture".into(),
            "--session".into(),
        ];
        let mut child = self.launch_with_io(&args, Stdio::piped(), Stdio::piped())?;
        use smithay::reexports::rustix::io::ioctl_fionbio as nonblock;
        if nonblock(child.stdin.as_ref().unwrap(), true).is_err()
            || nonblock(child.stdout.as_ref().unwrap(), true).is_err()
        {
            child.stdin.take();
            self.children.push(child);
            return Err("cannot configure diagnostic pipes".into());
        }
        Ok(child)
    }

    pub(crate) fn reap_recorder(&mut self) {
        let r = &mut self.recorder;
        let Some(child) = r.child.as_mut() else {
            return;
        };
        if matches!(child.try_wait(), Ok(None)) {
            return;
        }
        if r.stopping() {
            r.status = self.config.gpu_recording.then_some("paused");
        } else {
            r.read_status();
            if matches!(r.status, Some("starting" | "tracing" | "journal-only")) {
                r.status = Some("failed");
            }
        }
        r.child = None;
        if std::mem::take(&mut r.restart) {
            self.set_recording(true);
        }
    }
}

//! Optional, bounded AMDGPU incident recorder. Never save raw journal messages.
mod observer;
use anyhow::{Context, Result, bail, ensure};
use futures_util::{FutureExt, future::Fuse, select_biased};
use gio::prelude::*;
use observer::Observer;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    ffi::OsStr,
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt},
    path::Path,
    time::Duration,
};

const JOURNAL: &str = "/usr/bin/journalctl";
const BEFORE: i64 = 60_000_000;
const AFTER: i64 = 10_000_000;
const FORMAT: &str = "picklede-amdgpu-v1";
const MAX_BYTES: usize = 128 << 10;
const RETAIN: usize = 8;

fn name(s: &str) -> Option<&str> {
    (!s.is_empty()
        && s.len() <= 48
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.+-".contains(&c)))
    .then_some(s)
}

fn field<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    line.split_once(marker)?.1.split_ascii_whitespace().next()
}

fn event(raw: &[u8]) -> Option<(i64, Value, bool)> {
    let v: Value = serde_json::from_slice(raw).ok()?;
    let us: i64 = v["__MONOTONIC_TIMESTAMP"].as_str()?.parse().ok()?;
    let msg = v["MESSAGE"].as_str()?;
    let m = msg.to_ascii_lowercase();
    let kernel = v["_TRANSPORT"] == "kernel";
    let (kind, trigger) = if kernel && m.contains("amdgpu") {
        if m.contains("reset") && (m.contains("ring") || m.contains("gpu reset")) {
            (
                if m.contains("fail") {
                    "reset-failed"
                } else if m.contains("succeed") || m.contains("recover") {
                    "reset-recovered"
                } else {
                    "reset"
                },
                true,
            )
        } else if m.contains("ring ") && m.contains("timeout") {
            ("ring-timeout", true)
        } else if m.contains("page fault") {
            ("page-fault", true)
        } else if m.contains("protection_fault_status")
            || m.contains("permission_faults")
            || m.contains("utcl2")
        {
            ("fault-detail", false)
        } else if m.contains("process ") && m.contains(" pid ") {
            ("process", false)
        } else if m.contains("devcoredump") || m.contains("coredump") {
            ("device-dump", false)
        } else {
            return None;
        }
    } else if kernel && m.contains("cefuithread[") && m.contains("trap") {
        ("cef-thread-trap", false)
    } else if !kernel && msg.contains("PickleDE:") {
        if m.contains("page flip timed out") {
            ("page-flip-timeout", false)
        } else if m.contains("scanout deferred") {
            ("scanout-deferred", false)
        } else {
            return None;
        }
    } else {
        return None;
    };
    let mut row = json!({"mono_us":us, "event":kind});
    if let Some(ring) = m
        .split_ascii_whitespace()
        .find(|x| x.starts_with("gfx_"))
        .and_then(name)
    {
        row["ring"] = json!(ring);
    }
    if kind == "fault-detail" {
        for (key, marker) in [
            ("status", "protection_fault_status:"),
            ("permission", "permission_faults:"),
        ] {
            if let Some(n) = field(&m, marker).and_then(|n| n.strip_prefix("0x"))
                && n.len() <= 8
                && u32::from_str_radix(n, 16).is_ok()
            {
                row[key] = json!(format!("0x{n}"));
            }
        }
        if m.contains("utcl2") && m.contains("tcp") {
            row["client"] = json!("TCP");
        }
    }
    if kind == "process" {
        if let Some(pid) = field(&m, " pid ").and_then(|p| p.parse::<u32>().ok()) {
            row["pid"] = json!(pid);
            if let Some(comm) = m
                .split_ascii_whitespace()
                .collect::<Vec<_>>()
                .windows(3)
                .find(|w| w[0] == "process" && w[2] == "pid")
                .and_then(|w| name(w[1]))
            {
                row["comm"] = json!(comm);
                // An executable is only a hint. The PID can exit or be reused.
                let p = format!("/proc/{pid}");
                if fs::metadata(&p)
                    .ok()
                    .zip(fs::metadata("/proc/self").ok())
                    .is_some_and(|(a, b)| a.uid() == b.uid())
                    && let Ok(link) = fs::read_link(format!("{p}/exe"))
                    && let Some(exe) = link.file_name().and_then(OsStr::to_str).and_then(name)
                    && exe.to_ascii_lowercase().starts_with(comm)
                {
                    row["exe_hint"] = json!(exe);
                }
            }
        }
    } else if !kernel && v["_COMM"] == "picklede" {
        row["pid"] = json!(v["_PID"].as_str().and_then(|p| p.parse::<u32>().ok()));
        row["comm"] = json!("picklede");
    }
    if kind == "scanout-deferred" {
        row["busy"] = json!(m.contains("busy"));
    }
    Some((us, row, trigger))
}

// A raw device dump may contain VRAM. Inspect only sysfs metadata, never data bytes.
fn device_dump() -> &'static str {
    let Ok(items) = fs::read_dir("/sys/class/devcoredump") else {
        return "unavailable";
    };
    let mut status = "not-present";
    for item in items.take(64) {
        let Ok(item) = item else {
            status = "unavailable";
            continue;
        };
        let Ok(driver) = fs::read_link(item.path().join("failing_device/driver")) else {
            status = "unknown-driver";
            continue;
        };
        if driver.ends_with("amdgpu") {
            return if item.path().join("data").try_exists().unwrap_or(false) {
                "present-metadata-only"
            } else {
                "unavailable"
            };
        }
    }
    status
}

struct Incident {
    first: i64,
    until: i64,
    dump: &'static str,
    before: Vec<Value>,
    after: VecDeque<Value>,
    lost: usize,
}

impl Incident {
    fn save(self, dir: &Path, end: &str, trace: Option<&Observer>) -> Result<()> {
        let stamp = glib::real_time();
        let mut report = json!({
            "format":FORMAT, "trigger_mono_us":self.first, "until_mono_us":self.until,
            "saved_unix_us":stamp, "end":end, "dump_at_trigger":self.dump, "dump_at_end":device_dump(),
            "before":self.before, "after":self.after, "post_dropped":self.lost
        });
        if let Some(trace) = trace {
            report["compositor"] = trace.summary(self.first, self.until);
        }
        let mut data = serde_json::to_vec(&report)?;
        // Preserve the journal report even when a full trace would exceed its quota.
        if data.len() > MAX_BYTES && trace.is_some() {
            report["compositor"]["samples"] = json!([]);
            data = serde_json::to_vec(&report)?;
            if data.len() > MAX_BYTES {
                report.as_object_mut().unwrap().remove("compositor");
                data = serde_json::to_vec(&report)?;
            }
        }
        ensure!(data.len() <= MAX_BYTES, "GPU report exceeds 128 KiB");
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&data)?;
        tmp.as_file().sync_all()?;
        let path = dir.join(format!("{FORMAT}-{stamp}.json"));
        tmp.persist_noclobber(&path)?;
        eprintln!("Saved {} ({end})", path.display());
        // Rotate only reports produced by this recorder in its private directory.
        let mut own = Vec::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let file = entry.file_name();
            let Some(id) = file
                .to_str()
                .and_then(|s| s.strip_prefix("picklede-amdgpu-v1-"))
                .and_then(|s| s.strip_suffix(".json"))
                .and_then(|s| s.parse::<i64>().ok())
            else {
                continue;
            };
            if !entry.file_type()?.is_file() || entry.metadata()?.len() > MAX_BYTES as u64 {
                continue;
            }
            let Ok(report) = serde_json::from_slice::<Value>(&fs::read(entry.path())?) else {
                continue;
            };
            if report["format"] == FORMAT && report["saved_unix_us"] == id {
                own.push((id, entry.path()));
            }
        }
        own.sort_unstable_by_key(|p| p.0);
        for (_, old) in own.iter().rev().skip(RETAIN) {
            fs::remove_file(old)?;
        }
        Ok(())
    }
}

async fn collect(
    input: gio::DataInputStream,
    dir: &Path,
    start: i64,
    mut trace: Option<Observer>,
    parent: Option<gio::UnixInputStream>,
) -> Result<()> {
    let mut history: VecDeque<(i64, Value)> = VecDeque::new();
    let mut current: Option<Incident> = None;
    let mut timer = Fuse::terminated();
    let mut interrupt = glib::unix_signal_future(libc::SIGINT).fuse();
    let mut terminate = glib::unix_signal_future(libc::SIGTERM).fuse();
    let mut hangup = glib::unix_signal_future(libc::SIGHUP).fuse();
    let mut line = input.read_line_future(glib::Priority::DEFAULT).fuse();
    let mut command = Fuse::terminated();
    let session = parent.is_some();
    if let Some(parent) = &parent {
        command = parent.read_future([0; 1], glib::Priority::HIGH).fuse();
        notify(true, if trace.is_some() { b'T' } else { b'J' });
    } else {
        eprintln!("GPU capture active. Stop with Ctrl+C. Only filtered incidents are saved.");
    }
    let end = loop {
        let data = select_biased! {
            _ = interrupt => break "stopped",
            _ = terminate => break "stopped",
            _ = hangup => break "stopped",
            message = command => {
                if !matches!(message, Ok(([b'R'],1))) {break "stopped"}
                // An unlock starts a fresh metadata window. No trace through the lock.
                drop(trace.take());
                trace = Observer::attach(true).ok();
                notify(true, if trace.is_some() { b'T' } else { b'J' });
                command = parent.as_ref().unwrap().read_future([0;1],glib::Priority::HIGH).fuse();
                continue;
            },
            _ = timer => {
                if let Some(c) = current.take() { c.save(dir,"complete",trace.as_ref()).inspect_err(|_|notify(session,b'D'))?; }
                continue;
            },
            result = line => match result {
                Ok(Some(data)) => data,
                _ => break "journal-ended",
            },
        };
        line = input.read_line_future(glib::Priority::DEFAULT).fuse();
        let Some((us, row, trigger)) = event(&data) else {
            continue;
        };
        let now = glib::monotonic_time();
        if us < now - BEFORE || us > now || history.back().is_some_and(|(t, _)| *t > us) {
            continue;
        }
        while history.front().is_some_and(|(t, _)| *t < us - BEFORE) {
            history.pop_front();
        }
        if current.as_ref().is_some_and(|c| us > c.until) {
            if let Some(c) = current.take() {
                c.save(dir, "complete", trace.as_ref())
                    .inspect_err(|_| notify(session, b'D'))?;
            }
            timer = Fuse::terminated();
        }
        if trigger && us >= start {
            let c = current.get_or_insert_with(|| Incident {
                first: us,
                until: us + AFTER,
                dump: device_dump(),
                before: history.iter().map(|(_, r)| r.clone()).collect(),
                after: VecDeque::new(),
                lost: 0,
            });
            // Group a recovery burst without letting a fault storm postpone the report forever.
            c.until = (us + AFTER).min(c.first + 30_000_000);
            timer =
                glib::timeout_future(Duration::from_micros((c.until - now).max(0) as u64)).fuse();
        }
        if let Some(c) = &mut current {
            if c.after.len() == 128 {
                c.after.remove(1);
                c.lost += 1;
            }
            c.after.push_back(row.clone());
        }
        if history.len() == 384 {
            history.pop_front();
        }
        history.push_back((us, row));
    };
    if let Some(c) = current {
        c.save(dir, end, trace.as_ref())
            .inspect_err(|_| notify(session, b'D'))?;
    }
    if end == "journal-ended" {
        notify(session, b'E');
        bail!("GPU capture stopped because the journal stream ended")
    }
    Ok(())
}

// Only the managed mode writes one-byte status changes to the login process.
fn notify(session: bool, byte: u8) {
    if session {
        let _ = std::io::stdout().lock().write_all(&[byte]);
        let _ = std::io::stdout().flush();
    }
}

// Only a managed login may retry an empty or timed-out probe. Watch pipe
// hangup without consuming a resume command or starting a polling timer.
async fn check_journal(session: bool) -> Result<bool> {
    let mut stopped = Fuse::terminated();
    if session {
        stopped = glib::SourceFuture::new(|sender| {
            let mut sender = Some(sender);
            glib::source::unix_fd_source_new(
                libc::STDIN_FILENO,
                glib::IOCondition::HUP | glib::IOCondition::ERR,
                None,
                glib::Priority::HIGH,
                move |_, _| {
                    if let Some(tx) = sender.take() {
                        let _ = tx.send(());
                    }
                    glib::ControlFlow::Break
                },
            )
        })
        .fuse();
    }
    let args = [
        JOURNAL,
        "--quiet",
        "--no-pager",
        "--boot=0",
        "--dmesg",
        "--lines=1",
        "--output=json",
        "--output-fields=_TRANSPORT",
    ];
    let mut retry = session;
    loop {
        let probe = gio::Subprocess::newv(&args.map(OsStr::new), gio::SubprocessFlags::STDOUT_PIPE)
            .inspect_err(|_| notify(session, b'K'))
            .context("GPU capture needs journalctl")?;
        let mut result = probe.communicate_future(None).fuse();
        // Include the retry and delay inside the Settings startup status window.
        let limit = if session && !retry { 1700 } else { 3000 };
        let mut timeout = glib::timeout_future(Duration::from_millis(limit)).fuse();
        let stop = || {
            probe.force_exit();
            let _ = probe.wait(gio::Cancellable::NONE);
        };
        let (status, reason) = select_biased! {
            _ = stopped => {
                stop();
                return Ok(false);
            },
            data = result => match data {
                Ok((data, _)) if probe.is_successful() => {
                    if data.is_some_and(|s| serde_json::from_slice::<Value>(&s)
                        .is_ok_and(|row| row["_TRANSPORT"] == "kernel")) {
                        return Ok(true);
                    }
                    (b'N', "No readable kernel entry in the current boot.")
                }
                other => {
                    if other.is_err() {
                        stop();
                    }
                    (b'K', "Cannot read the kernel journal.")
                }
            },
            _ = timeout => {
                stop();
                (b'W', "Kernel journal check timed out.")
            },
        };
        if !retry || status == b'K' {
            notify(session, status);
            bail!("{reason} GPU capture is off. No access changes were made.");
        }
        retry = false;
        let mut delay = glib::timeout_future(Duration::from_millis(500)).fuse();
        select_biased! {
            _ = stopped => return Ok(false),
            _ = delay => {}
        }
    }
}

fn report_dir() -> Result<(std::path::PathBuf, fs::File)> {
    let dir = std::env::var_os("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| glib::home_dir().join(".local/state"))
        .join("picklede/gpu-capture");
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&dir)?;
    let meta = dir.symlink_metadata()?;
    ensure!(
        meta.is_dir()
            && meta.mode() & 0o077 == 0
            && meta.uid() == fs::metadata("/proc/self")?.uid(),
        "GPU capture needs a private, user-owned directory"
    );
    let lock = fs::File::open(&dir)?;
    Ok((dir, lock))
}

pub fn run(compositor: bool, session: bool) -> Result<()> {
    use std::os::fd::AsFd;
    let start = glib::monotonic_time();
    let parent = if session {
        ensure!(
            std::env::var("PICKLEDE_SESSION").as_deref() == Ok("1")
                && std::env::var_os("PICKLEDE_PREVIEW_DIR").is_none()
                && ["/proc/self/fd/0", "/proc/self/fd/1"]
                    .iter()
                    .all(|p| fs::metadata(p).is_ok_and(|s| s.file_type().is_fifo())),
            "Start automatic GPU recording from PickleDE Settings."
        );
        Some(gio::UnixInputStream::take_fd(
            std::io::stdin().as_fd().try_clone_to_owned()?,
        ))
    } else {
        None
    };
    if !glib::MainContext::default().block_on(check_journal(session))? {
        return Ok(());
    }
    let (dir, lock) = report_dir().inspect_err(|_| notify(session, b'D'))?;
    lock.try_lock()
        .inspect_err(|_| notify(session, b'B'))
        .context("Another GPU capture may be running")?;
    let trace = if session {
        // A missing or occupied trace socket must not disable journal diagnostics.
        Observer::attach(true).ok()
    } else {
        compositor
            .then(|| Observer::attach(false))
            .transpose()
            .context("Cannot start compositor trace")?
    };
    let args = [
        JOURNAL,
        "--quiet",
        "--no-pager",
        "--boot=0",
        "--since=-60s",
        "--follow",
        "--no-tail",
        "--output=json",
        "--output-fields=_TRANSPORT,_PID,_COMM,MESSAGE",
        "--grep=(?i)amdgpu|CefUIThread\\[|PickleDE:.*(page flip|scanout)",
        "_TRANSPORT=kernel",
        "+",
        "_COMM=picklede",
        "+",
        "SYSLOG_IDENTIFIER=picklede",
        "+",
        "_COMM=gdm-wayland-ses",
    ];
    let child = gio::Subprocess::newv(&args.map(OsStr::new), gio::SubprocessFlags::STDOUT_PIPE)
        .inspect_err(|_| notify(session, b'E'))?;
    let input = gio::DataInputStream::new(&child.stdout_pipe().context("Missing journal stream")?);
    let result = glib::MainContext::default().block_on(collect(input, &dir, start, trace, parent));
    child.force_exit();
    child.wait(gio::Cancellable::NONE)?;
    result
}

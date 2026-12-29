//! Foreground-only, bounded AMDGPU incident recorder. Never save raw journal messages.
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
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::Path,
    process::Command,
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
            ("page-fault", false)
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
    trace: Option<&Observer>,
) -> Result<()> {
    let mut history: VecDeque<(i64, Value)> = VecDeque::new();
    let mut current: Option<Incident> = None;
    let mut timer = Fuse::terminated();
    let mut interrupt = glib::unix_signal_future(libc::SIGINT).fuse();
    let mut terminate = glib::unix_signal_future(libc::SIGTERM).fuse();
    let mut hangup = glib::unix_signal_future(libc::SIGHUP).fuse();
    let mut line = input.read_line_future(glib::Priority::DEFAULT).fuse();
    eprintln!("GPU capture active. Stop with Ctrl+C. Only filtered incidents are saved.");
    let end = loop {
        let data = select_biased! {
            _ = interrupt => break "stopped",
            _ = terminate => break "stopped",
            _ = hangup => break "stopped",
            _ = timer => {
                if let Some(c) = current.take() { c.save(dir,"complete",trace)?; }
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
                c.save(dir, "complete", trace)?;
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
        c.save(dir, end, trace)?;
    }
    if end == "journal-ended" {
        bail!("GPU capture stopped because the journal stream ended")
    }
    Ok(())
}

pub fn run(compositor: bool) -> Result<()> {
    let probe = Command::new(JOURNAL)
        .args([
            "--quiet",
            "--no-pager",
            "--boot=0",
            "--dmesg",
            "--lines=1",
            "--output=json",
            "--output-fields=_TRANSPORT",
        ])
        .output()
        .context("GPU capture needs journalctl")?;
    ensure!(
        probe.status.success()
            && serde_json::from_slice::<Value>(&probe.stdout)
                .is_ok_and(|row| row["_TRANSPORT"] == "kernel"),
        "Kernel journal unavailable or empty. GPU capture is off. No access changes were made."
    );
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
    lock.try_lock()
        .context("Another GPU capture may be running")?;
    let trace = compositor
        .then(Observer::attach)
        .transpose()
        .context("Cannot start compositor trace")?;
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
    let start = glib::monotonic_time();
    let child = gio::Subprocess::newv(&args.map(OsStr::new), gio::SubprocessFlags::STDOUT_PIPE)?;
    let input = gio::DataInputStream::new(&child.stdout_pipe().context("Missing journal stream")?);
    let result = glib::MainContext::default().block_on(collect(input, &dir, start, trace.as_ref()));
    child.force_exit();
    child.wait(gio::Cancellable::NONE)?;
    result
}

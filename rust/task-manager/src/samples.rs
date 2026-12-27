//! Bounded Linux counters. No process arguments, environment or network directory lookups.
use rustix::{
    fs::{self as sys, Mode, OFlags},
    process::{self, Pid, PidfdFlags, Signal},
};
use std::{collections::HashMap, ffi::CStr, fs, io, os::fd::OwnedFd, path::Path, time::Instant};

pub const HISTORY: usize = 60;
const UNAVAILABLE: f64 = -1.;
type Pair = [u64; 2];

fn rate(after: u64, before: u64, seconds: f64) -> f64 {
    if seconds > 0. && after >= before {
        (after - before) as f64 / seconds
    } else {
        UNAVAILABLE
    }
}

fn rates(after: Option<Pair>, before: Option<Pair>, seconds: f64) -> [f64; 2] {
    match (after, before) {
        (Some(now), Some(old)) => std::array::from_fn(|i| rate(now[i], old[i], seconds)),
        _ => [UNAVAILABLE; 2],
    }
}

fn cpu_totals(line: &str) -> Option<(u64, u64)> {
    let mut values = line.strip_prefix("cpu ")?.split_ascii_whitespace();
    let mut ticks = [0_u64; 8];
    for (i, tick) in ticks.iter_mut().enumerate() {
        match values.next() {
            Some(value) => *tick = value.parse().ok()?,
            None if i < 4 => return None,
            None => break,
        }
    }
    // Guest time is included in user and nice.
    Some((ticks.iter().sum(), ticks[3] + ticks[4]))
}

fn transfer(input: &str, disk: bool) -> Option<Pair> {
    let mut totals = None;
    for line in input.lines() {
        let mut fields = if disk {
            let mut parts = line.split_ascii_whitespace();
            let Some(drive) = parts.nth(2) else { continue };
            if !Path::new("/sys/block").join(drive).join("device").exists() {
                continue;
            }
            parts
        } else {
            let Some((name, values)) = line.split_once(':') else {
                continue;
            };
            if name.trim() == "lo" {
                continue;
            }
            values.split_ascii_whitespace()
        };
        let mut next = |skip| fields.nth(skip)?.parse::<u64>().ok();
        let Some(receive) = next(if disk { 2 } else { 0 }) else {
            continue;
        };
        let Some(send) = next(if disk { 3 } else { 7 }) else {
            continue;
        };
        let scale = if disk { 512 } else { 1 };
        let pair = totals.get_or_insert([0; 2]);
        pair[0] += receive * scale;
        pair[1] += send * scale;
    }
    totals
}

fn meminfo(data: &str, key: &str) -> Option<u64> {
    data.lines()
        .find_map(|line| line.strip_prefix(key))?
        .split_ascii_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?
        .checked_mul(1024)
}

pub struct System {
    at: Instant,
    ticks: u64,
    idle: u64,
    disk: Option<Pair>,
    network: Option<Pair>,
    pub cores: usize,
    pub total: u64,
    pub available: u64,
    pub swap: u64,
    pub free_swap: u64,
    pub metrics: [[f64; 2]; 4],
}

impl System {
    pub fn sample(previous: Option<&Self>) -> Self {
        let at = Instant::now();
        let stat = fs::read_to_string("/proc/stat").unwrap_or_default();
        let mut lines = stat.lines();
        let (ticks, idle) = lines.next().and_then(cpu_totals).unwrap_or_default();
        let cores = lines.take_while(|s| s.starts_with("cpu")).count();
        let mem = fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let total = meminfo(&mem, "MemTotal:").unwrap_or(0);
        let available = meminfo(&mem, "MemAvailable:").unwrap_or(u64::MAX);
        let swap = meminfo(&mem, "SwapTotal:").unwrap_or(0);
        let free_swap = meminfo(&mem, "SwapFree:").unwrap_or(0);
        let disk = transfer(
            &fs::read_to_string("/proc/diskstats").unwrap_or_default(),
            true,
        );
        let network = transfer(
            &fs::read_to_string("/proc/net/dev").unwrap_or_default(),
            false,
        );
        let mut metrics = [[UNAVAILABLE; 2]; 4];
        if available <= total && total > 0 {
            metrics[1][0] = 100. * (total - available) as f64 / total as f64;
        }
        if let Some(prev) = previous {
            let seconds = at.duration_since(prev.at).as_secs_f64();
            if prev.ticks > 0 && ticks > prev.ticks && idle >= prev.idle {
                let delta = ticks - prev.ticks;
                metrics[0][0] = 100. * delta.saturating_sub(idle - prev.idle) as f64 / delta as f64;
            }
            metrics[2] = rates(disk, prev.disk, seconds);
            metrics[3] = rates(network, prev.network, seconds);
        }
        Self {
            at,
            ticks,
            idle,
            disk,
            network,
            cores,
            total,
            available,
            swap,
            free_swap,
            metrics,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Task {
    pub pid: i32,
    pub parent: i32,
    pub uid: u32,
    pub start: u64,
    pub name: String,
    pub state: u8,
    pub rss: u64,
    pub cpu: f64,
    pub rates: [f64; 2],
    ticks: u64,
    io: Option<Pair>,
    current: bool,
}

fn read_at(dir: &OwnedFd, file: &CStr, buf: &mut [u8]) -> Option<usize> {
    let fd = sys::openat(
        dir,
        file,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    rustix::io::read(&fd, buf).ok()
}

impl Task {
    fn parse(stat: &[u8], uid: u32) -> Option<Self> {
        let begin = stat.iter().position(|b| *b == b'(')?;
        let end = stat.iter().rposition(|b| *b == b')')?;
        let pid = std::str::from_utf8(&stat[..begin])
            .ok()?
            .trim()
            .parse()
            .ok()?;
        let raw = String::from_utf8_lossy(stat.get(begin + 1..end)?);
        let name = raw[..raw.floor_char_boundary(95)].replace(|c: char| c.is_ascii_control(), " ");
        let mut fields = std::str::from_utf8(&stat[end + 1..])
            .ok()?
            .strip_prefix(' ')?
            .split_ascii_whitespace();
        let state = *fields.next()?.as_bytes().first()?;
        let parent = fields.next()?.parse().ok()?;
        // stat fields 14, 15, 22 and 24. The process name can contain ')' and newlines.
        let user = fields.nth(9)?.parse::<u64>().ok()?;
        let kernel = fields.next()?.parse::<u64>().ok()?;
        let start = fields.nth(6)?.parse().ok()?;
        let pages = fields.nth(1)?.parse::<i64>().ok()?.max(0) as u64;
        Some(Self {
            pid,
            parent,
            uid,
            start,
            name,
            state,
            ticks: user.checked_add(kernel)?,
            rss: pages.saturating_mul(rustix::param::page_size() as u64),
            cpu: UNAVAILABLE,
            io: None,
            rates: [UNAVAILABLE; 2],
            current: true,
        })
    }

    fn read(pid: i32, io: bool) -> Option<Self> {
        let dir = sys::open(
            format!("/proc/{pid}"),
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::DIRECTORY,
            Mode::empty(),
        )
        .ok()?;
        let mut bytes = [0_u8; 2048];
        let size = read_at(&dir, c"stat", &mut bytes)?;
        let mut task = Self::parse(&bytes[..size], sys::fstat(&dir).ok()?.st_uid)?;
        if task.pid != pid {
            return None;
        }
        if io
            && let Some(n) = read_at(&dir, c"io", &mut bytes)
            && let Ok(data) = std::str::from_utf8(&bytes[..n])
        {
            let get = |key: &str| {
                data.lines()
                    .find_map(|line| line.strip_prefix(key))?
                    .trim()
                    .parse::<u64>()
                    .ok()
            };
            if let (Some(read), Some(write)) = (get("read_bytes:"), get("write_bytes:")) {
                task.io = Some([read, write]);
            }
        }
        Some(task)
    }

    fn delta(&mut self, prev: &Self, ticks: u64, seconds: f64) {
        if prev.start != self.start {
            return;
        }
        if ticks > 0 && self.ticks >= prev.ticks {
            self.cpu = (100. * (self.ticks - prev.ticks) as f64 / ticks as f64).min(100.);
        }
        self.rates = rates(self.io, prev.io, seconds);
    }

    pub fn state_name(&self) -> &'static str {
        match self.state {
            b'R' => "Running",
            b'S' => "Sleeping",
            b'D' => "I/O wait",
            b'I' => "Idle",
            b'T' | b't' => "Stopped",
            b'Z' => "Zombie",
            b'X' => "Exited",
            _ => "Other",
        }
    }

    pub fn display_name(&self) -> &str {
        if self.pid == std::process::id() as i32 {
            "PickleDE Task Manager"
        } else {
            &self.name
        }
    }

    pub fn can_end(&self) -> bool {
        self.pid > 1
            && self.pid != std::process::id() as i32
            && Pid::from_raw(self.pid) != process::getppid()
            && self.uid != 0
            && self.uid == process::getuid().as_raw()
            && !matches!(self.state, b'Z' | b'X')
            && std::env::var_os("PICKLEDE_PREVIEW_DIR").is_none()
            && !matches!(
                self.name.as_str(),
                "picklede"
                    | "picklede-sessio"
                    | "picklede-task-m"
                    | "picklede-settin"
                    | "picklede-panel"
                    | "picklede-lock"
                    | "sway"
                    | "swaylock"
                    | "systemd"
                    | "dbus-daemon"
                    | "dbus-broker"
                    | "Xwayland"
            )
    }

    fn check(&self) -> io::Result<()> {
        let now = Self::read(self.pid, false).ok_or(io::ErrorKind::NotFound)?;
        if self.start != now.start || self.name != now.name {
            return Err(io::ErrorKind::NotFound.into());
        }
        if !now.can_end() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}

pub struct EndRequest {
    handle: OwnedFd,
    task: Task,
}

impl EndRequest {
    pub fn open(task: &Task) -> io::Result<Self> {
        if !task.can_end() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let pid = Pid::from_raw(task.pid).ok_or(io::ErrorKind::NotFound)?;
        let handle = process::pidfd_open(pid, PidfdFlags::empty())?;
        task.check()?;
        Ok(Self {
            handle,
            task: task.clone(),
        })
    }
    pub fn confirm(&self) -> io::Result<()> {
        // A reused numeric PID can never receive the signal.
        self.task.check()?;
        Ok(process::pidfd_send_signal(&self.handle, Signal::TERM)?)
    }
}

#[derive(Default)]
pub struct Tasks {
    pub rows: HashMap<i32, Task>,
    at: Option<Instant>,
    ticks: u64,
}

impl Tasks {
    pub fn sample(&mut self, now: &System) -> io::Result<()> {
        let seconds = self
            .at
            .map_or(0., |then| now.at.duration_since(then).as_secs_f64());
        let ticks = if self.ticks > 0 {
            now.ticks.saturating_sub(self.ticks)
        } else {
            0
        };
        for entry in fs::read_dir("/proc")?.flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<i32>().ok())
            else {
                continue;
            };
            let Some(mut task) = Task::read(pid, true) else {
                continue;
            };
            if let Some(old) = self.rows.get(&pid) {
                task.delta(old, ticks, seconds);
            }
            self.rows.insert(pid, task);
        }
        self.rows.retain(|_, t| std::mem::take(&mut t.current));
        self.at = Some(now.at);
        self.ticks = now.ticks;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::process::Command;

    fn fixture(name: &str) -> Task {
        let data =
            format!("100 ({name}) S 103 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24");
        Task::parse(data.as_bytes(), 77).unwrap()
    }

    #[test]
    fn counter_deltas_and_pid_reuse() {
        assert_eq!(
            cpu_totals("cpu  55 3 12 100 20 4 1 5 123 456"),
            Some((200, 120))
        );
        assert_eq!(rate(900, 300, 2.), 300.);
        assert_eq!(rate(20, 10, 0.), UNAVAILABLE);
        assert_eq!(rate(5, 10, 1.), UNAVAILABLE);
        assert_eq!(
            transfer("lo: 50 0 0 0 0 0 0 0 50\neth: 9 0 0 0 0 0 0 0 15", false),
            Some([9, 15])
        );
        let mut old = fixture("job");
        old.io = Some([110, 90]);
        let mut next = old.clone();
        next.ticks += 12;
        next.io = Some([150, 89]);
        next.delta(&old, 200, 2.);
        assert_eq!(next.cpu, 6.);
        assert_eq!(next.rates, [20., UNAVAILABLE]);
        let mut reused = fixture("other");
        reused.start += 1;
        reused.delta(&old, 100, 1.);
        assert_eq!(reused.cpu, UNAVAILABLE);
    }

    #[test]
    fn names_and_fields() {
        let t = fixture("A ) name\n(b");
        assert_eq!(t.name, "A ) name (b");
        assert_eq!((t.start, t.ticks, t.parent), (22, 29, 103));
        assert_eq!(t.rss, 24 * rustix::param::page_size() as u64);
        assert!(Task::parse(b"10 (truncated) R 1", 20).is_none());
        assert_eq!(fixture(&format!("{}€", "A".repeat(94))).name.len(), 94);
        let data = b"100 (\xff) S 103 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24";
        assert_eq!(Task::parse(data, 77).unwrap().name, "�");
    }

    #[test]
    fn live_counters_and_protected_self() {
        let mut list = Tasks::default();
        let first = System::sample(None);
        assert!(first.total > 0 && first.cores > 0);
        assert_eq!(first.metrics[0][0], UNAVAILABLE);
        assert!((0.0..=100.).contains(&first.metrics[1][0]));
        list.sample(&first).unwrap();
        let me = std::process::id() as i32;
        let task = &list.rows[&me];
        assert!(!task.can_end() && EndRequest::open(task).is_err());
        assert_eq!(Pid::from_raw(task.parent), process::getppid());
        list.rows.insert(-1, task.clone());
        std::thread::sleep(std::time::Duration::from_millis(40));
        let second = System::sample(Some(&first));
        list.sample(&second).unwrap();
        assert!(!list.rows.contains_key(&-1));
        if second.ticks > first.ticks {
            assert!(list.rows[&me].cpu >= 0.);
        }
    }

    #[test]
    fn end_only_a_disposable_child() {
        if process::getuid().is_root() || std::env::var_os("PICKLEDE_PREVIEW_DIR").is_some() {
            return;
        }
        let mut child = Command::new("/usr/bin/sleep").arg("4").spawn().unwrap();
        let mut task = Task::read(child.id() as i32, false).unwrap();
        assert!(task.can_end());
        let mut denied = task.clone();
        denied.uid = 0;
        assert!(!denied.can_end());
        denied = task.clone();
        denied.name = "picklede".into();
        assert!(!denied.can_end());
        task.start += 1;
        assert!(EndRequest::open(&task).is_err());
        task.start -= 1;
        let mut request = EndRequest::open(&task).unwrap();
        request.task.start += 1;
        assert!(request.confirm().is_err());
        assert!(child.try_wait().unwrap().is_none());
        request.task.start -= 1;
        request.confirm().unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(15));
        assert!(request.confirm().is_err());
    }
}

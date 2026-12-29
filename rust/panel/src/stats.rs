//! Local counters sampled away from the UI thread. No per-reading helper processes.
use crate::{
    config::{
        self, Config,
        Item::{self, *},
    },
    model::{Glyph, Reading, Tone},
};
use std::{
    collections::VecDeque,
    fs,
    io::{BufRead, BufReader},
    net::Ipv4Addr,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::Path,
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Sampler {
    cpu: Option<[u64; 8]>,
    io: Option<(u64, u64, Instant)>,
    net: Option<(String, u64, u64, Instant)>,
    last_ping: Option<(String, Ipv4Addr)>,
    delays: VecDeque<Option<f64>>,
    slow: Option<Instant>,
    fans: Option<String>,
}
pub fn interval(cfg: &Config) -> Option<i64> {
    cfg.rows
        .iter()
        .flatten()
        .filter_map(|item| match item {
            Cpu | Load | Ram | Memory | Storage | Backlight | Network | Traffic | Temp | Gpu => {
                Some(2000)
            }
            Disk | Battery | Ping => Some(6000),
            _ => None,
        })
        .min()
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path)
        .unwrap_or_default()
        .trim()
        .to_owned()
}
fn scalar(path: impl AsRef<Path>) -> Option<u64> {
    read(path).parse().ok()
}
fn percent(value: u64, total: u64) -> u8 {
    if total == 0 {
        0
    } else {
        (value as f64 * 100. / total as f64).round().clamp(0., 100.) as u8
    }
}
fn rate(bytes: u64, elapsed: f64) -> String {
    let mut n = bytes as f64 / elapsed.max(0.001);
    for unit in ['B', 'K', 'M', 'G', 'T'] {
        if n < 999.5 || unit == 'T' {
            return if n < 9.95 && unit != 'B' && (unit != 'K' || n.fract() >= 0.05) {
                format!("{n:.1}{unit}")
            } else {
                format!("{n:.0}{unit}")
            };
        }
        n /= 1024.;
    }
    unreachable!()
}
fn gib(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1_073_741_824.)
}
fn compact_gib(bytes: u64) -> String {
    let n = bytes as f64 / 1_073_741_824.;
    if n < 9.95 {
        format!("{n:.1}")
    } else {
        format!("{n:.0}")
    }
}
fn amount_pair(a: u64, b: u64, separation: Duration) -> String {
    let dt = separation.as_secs_f64();
    format!("↓{} ↑{}", rate(a, dt), rate(b, dt))
}

fn cpu(text: &str) -> Option<[u64; 8]> {
    let mut tokens = text.lines().next()?.split_whitespace();
    if tokens.next()? != "cpu" {
        return None;
    }
    let mut fields = [0; 8];
    for dest in &mut fields {
        *dest = tokens.next()?.parse().ok()?;
    }
    Some(fields)
}

fn meminfo(text: &str) -> Option<(u64, u64, u64, u64)> {
    let field = |key: &str| {
        text.lines().find_map(|line| {
            line.strip_prefix(key)?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()?
                .checked_mul(1024)
        })
    };
    let total = field("MemTotal:")?;
    let used = total.saturating_sub(field("MemAvailable:")?);
    let swap = field("SwapTotal:").unwrap_or_default();
    Some((
        used,
        total,
        swap.saturating_sub(field("SwapFree:").unwrap_or_default()),
        swap,
    ))
}

fn filesystem() -> Option<Reading> {
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: The path is terminated and success initializes the complete out parameter.
    let value = unsafe {
        if libc::statvfs(c"/".as_ptr(), stat.as_mut_ptr()) != 0 {
            return None;
        }
        stat.assume_init()
    };
    let used = value.f_blocks.saturating_sub(value.f_bfree);
    let pct = percent(used, value.f_blocks);
    let avail = gib(value.f_bavail.saturating_mul(value.f_frsize));
    let total = gib(value.f_blocks.saturating_mul(value.f_frsize));
    Some(
        Reading::new(
            format!("Disk {pct}%"),
            format!("Root filesystem · {avail} GiB available of {total} GiB"),
            Glyph::Disk,
        )
        .level(pct),
    )
}

fn block_io(text: &str) -> Option<(u64, u64)> {
    let mut all = (0u64, 0u64);
    let mut md = (0u64, 0u64);
    let mut raid = false;
    for line in text.lines() {
        let mut fields = line.split_ascii_whitespace();
        let Some(name) = fields.nth(2) else {
            continue;
        };
        if name.starts_with("dm-")
            || name.starts_with("loop")
            || name.starts_with("ram")
            || name.starts_with("zram")
            || !Path::new("/sys/block").join(name).exists()
        {
            continue;
        }
        let Some(rd) = fields.nth(2).and_then(|n| n.parse::<u64>().ok()) else {
            continue;
        };
        let Some(wr) = fields.nth(3).and_then(|n| n.parse::<u64>().ok()) else {
            continue;
        };
        let target = if name.starts_with("md") {
            raid = true;
            &mut md
        } else {
            &mut all
        };
        target.0 = target.0.saturating_add(rd.saturating_mul(512));
        target.1 = target.1.saturating_add(wr.saturating_mul(512));
    }
    let result = if raid { md } else { all };
    (result != (0, 0)).then_some(result)
}

fn device_temp() -> Option<Reading> {
    let mut readings = vec![];
    for dev in fs::read_dir("/sys/class/hwmon").ok()?.flatten().take(40) {
        let name = read(dev.path().join("name"));
        if !matches!(
            name.as_str(),
            "k10temp" | "zenpower" | "coretemp" | "cpu_thermal" | "acpitz"
        ) {
            continue;
        }
        for i in 1..=16 {
            if let Some(raw) =
                scalar(dev.path().join(format!("temp{i}_input"))).filter(|t| *t < 200_000)
            {
                let label = read(dev.path().join(format!("temp{i}_label")));
                readings.push((
                    raw / 1000,
                    if label.is_empty() {
                        name.clone()
                    } else {
                        label
                    },
                ));
            }
        }
    }
    readings.sort_unstable_by_key(|b| std::cmp::Reverse(b.0));
    let max = readings.first()?.0;
    let tip = readings
        .iter()
        .take(12)
        .map(|(t, label)| format!("{label}   {t}°C"))
        .collect::<Vec<_>>()
        .join("\n");
    let tone = if max >= 85 {
        Tone::Alert
    } else if max >= 70 {
        Tone::Warning
    } else {
        Tone::Good
    };
    Some(Reading::new(format!("{max}°C"), tip, Glyph::Thermometer).tone(tone))
}

fn graphics() -> Option<Reading> {
    let mut devices = Vec::new();
    for entry in fs::read_dir("/sys/class/drm").ok()?.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if !name
            .strip_prefix("card")
            .is_some_and(|id| id.parse::<u32>().is_ok())
        {
            continue;
        }
        let device = path.join("device");
        // A sleeping dGPU should stay asleep while the desktop uses an integrated GPU.
        if matches!(
            read(device.join("power/runtime_status")).as_str(),
            "suspended" | "suspending" | "resuming"
        ) {
            continue;
        }
        let Some(value) = scalar(device.join("gpu_busy_percent")) else {
            continue;
        };
        let mut details = format!("{name}    GPU {value}%");
        if let (Some(used), Some(total)) = (
            scalar(device.join("mem_info_vram_used")),
            scalar(device.join("mem_info_vram_total")),
        ) {
            details.push_str(&format!("\nVRAM    {} / {} GiB", gib(used), gib(total)));
        }
        for path in fs::read_dir(device.join("hwmon"))
            .into_iter()
            .flatten()
            .flatten()
            .take(1)
        {
            if let Some(temp) = scalar(path.path().join("temp1_input")) {
                details.push_str(&format!("\nTemperature   {}°C", temp / 1000));
            }
            if let Some(fan) = scalar(path.path().join("fan1_input")) {
                details.push_str(&format!("\nFan   {fan} RPM"));
            }
            if let Some(power) = scalar(path.path().join("power1_average")) {
                details.push_str(&format!("\nPower   {} W", power / 1_000_000));
            }
        }
        devices.push((value.min(100) as u8, details));
    }
    let high = devices.iter().map(|d| d.0).max()?;
    let tip = devices
        .into_iter()
        .map(|d| d.1)
        .collect::<Vec<_>>()
        .join("\n\n");
    Some(Reading::new(format!("GPU {high}%"), tip, Glyph::Display).level(high))
}

fn route(table: &str, choice: &str) -> Option<(String, Option<Ipv4Addr>)> {
    table
        .lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let name = f.next()?;
            if choice != "auto" && choice != name || name == "lo" || f.next()? != "00000000" {
                return None;
            }
            let addr = Ipv4Addr::from(u32::from_str_radix(f.next()?, 16).ok()?.to_le_bytes());
            if u32::from_str_radix(f.next()?, 16).ok()? & 1 == 0 {
                return None;
            }
            let metric = f.nth(2)?.parse::<u32>().ok()?;
            if f.next()? != "00000000" {
                return None;
            }
            Some((
                metric,
                name.to_owned(),
                (!addr.is_unspecified()).then_some(addr),
            ))
        })
        .min_by_key(|e| e.0)
        .map(|(_, name, addr)| (name, addr))
}

fn network(choice: &str) -> (String, Option<Ipv4Addr>) {
    if let Some(device) = route(&read("/proc/net/route"), choice) {
        return device;
    }
    if choice != "auto" {
        return (choice.to_owned(), None);
    }
    let v6 = read("/proc/net/ipv6_route").lines().find_map(|row| {
        let mut f = row.split_whitespace();
        if f.next()? != "00000000000000000000000000000000" || f.next()? != "00" {
            return None;
        }
        f.next_back().filter(|dev| *dev != "lo").map(str::to_owned)
    });
    (v6.unwrap_or_default(), None)
}

fn status(dev: &str) -> Reading {
    let base = Path::new("/sys/class/net").join(dev);
    if dev.is_empty()
        || !base.exists()
        || matches!(
            read(base.join("operstate")).as_str(),
            "down" | "notpresent" | "lowerlayerdown"
        )
    {
        return Reading::new("", "Network offline", Glyph::Offline).tone(Tone::Muted);
    }
    if base.join("wireless").exists() {
        let strength = read("/proc/net/wireless").lines().find_map(|line| {
            let (id, rest) = line.split_once(':')?;
            if id.trim() != dev {
                return None;
            }
            Some(percent(
                rest.split_whitespace()
                    .nth(1)?
                    .trim_end_matches('.')
                    .parse()
                    .ok()?,
                70,
            ))
        });
        let label = strength
            .map(|n| format!("{n}%"))
            .unwrap_or_else(|| dev.into());
        Reading::new(
            label,
            format!("Wireless · {dev}\nClick for network settings"),
            Glyph::Wifi,
        )
    } else {
        let mut tip = format!("Connected · {dev}");
        if let Some(speed) = scalar(base.join("speed")).filter(|n| *n > 0) {
            tip.push_str(&format!(" · {speed} Mb/s"));
        }
        Reading::new(dev, tip, Glyph::Wired)
    }
}

fn ping_reply(output: &str) -> Option<f64> {
    let time = output.lines().find_map(|line| line.split_once("time="))?.1;
    let ms = time.split_whitespace().next()?.parse::<f64>().ok()?;
    (ms.is_finite() && ms >= 0.).then_some(ms)
}

// Some hosts prohibit unprivileged ICMP sockets but grant iputils its own capability.
fn system_echo(dev: &str, ip: Ipv4Addr) -> Option<f64> {
    let output = std::process::Command::new("/usr/bin/ping")
        .env_clear()
        .env("LC_ALL", "C")
        .args(["-n", "-c", "1", "-w", "1", "-I", dev])
        .arg(ip.to_string())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    ping_reply(std::str::from_utf8(&output.stdout).ok()?)
}

fn ping_label(value: Option<f64>) -> String {
    match value {
        Some(ms) if ms < 0.1 => "<1ms".into(),
        Some(ms) if ms < 9.95 => format!("{ms:.1}ms"),
        Some(ms) if ms < 999.5 => format!("{ms:.0}ms"),
        // Treat a result beyond the one-second deadline as a timeout.
        Some(ms) if ms < 1000. => "999ms".into(),
        _ => "— ms".into(),
    }
}

// Bind the datagram ICMP socket to the selected interface. Only probe its configured gateway.
fn echo(dev: &str, ip: Ipv4Addr) -> Option<f64> {
    use std::ffi::CString;
    let interface = CString::new(dev).ok()?;
    let to = libc::sockaddr_in {
        sin_family: libc::AF_INET as _,
        sin_port: 0,
        sin_addr: libc::in_addr {
            s_addr: u32::from_ne_bytes(ip.octets()),
        },
        sin_zero: [0; 8],
    };
    let token = [8u8, 0, 0, 0, 0, 0, 0, 1, 0x50, 0x44, 0x45];
    let mut data = [0; 32];
    // SAFETY: All lengths match the local arrays and socket address. The owned FD closes on every exit.
    unsafe {
        let fd = libc::socket(
            libc::AF_INET,
            libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            libc::IPPROTO_ICMP,
        );
        if fd < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::PermissionDenied {
                return system_echo(dev, ip);
            }
            return None;
        }
        let owned = OwnedFd::from_raw_fd(fd);
        if libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_BINDTODEVICE,
            interface.as_ptr().cast(),
            interface.as_bytes_with_nul().len() as _,
        ) != 0
        {
            return None;
        }
        if libc::connect(
            fd,
            (&to as *const libc::sockaddr_in).cast(),
            size_of::<libc::sockaddr_in>() as _,
        ) != 0
        {
            return None;
        }
        let now = Instant::now();
        if libc::send(fd, token.as_ptr().cast(), token.len(), 0) != token.len() as isize {
            return None;
        }
        let mut wait = libc::pollfd {
            fd: owned.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        if libc::poll(&mut wait, 1, 950) == 1
            && libc::recv(fd, data.as_mut_ptr().cast(), data.len(), 0) == token.len() as isize
            && data[0] == 0
            && data[6..11] == token[6..]
        {
            Some(now.elapsed().as_secs_f64() * 1000.)
        } else {
            None
        }
    }
}

fn battery() -> Option<Reading> {
    for dev in fs::read_dir("/sys/class/power_supply").ok()?.flatten() {
        if read(dev.path().join("type")) == "Battery"
            && let Some(pct) = scalar(dev.path().join("capacity"))
        {
            let status = read(dev.path().join("status"));
            let tone = if pct <= 15 && status == "Discharging" {
                Tone::Alert
            } else {
                Tone::Normal
            };
            return Some(
                Reading::new(
                    format!("{pct}%"),
                    format!("Battery · {status}"),
                    Glyph::Battery,
                )
                .tone(tone),
            );
        }
    }
    None
}

fn backlight() -> Option<Reading> {
    let dev = fs::read_dir("/sys/class/backlight")
        .ok()?
        .flatten()
        .next()?
        .path();
    let value = percent(
        scalar(dev.join("brightness"))?,
        scalar(dev.join("max_brightness"))?,
    );
    Some(Reading::new(
        format!("{value}%"),
        format!("Display brightness · {value}%"),
        Glyph::Sun,
    ))
}

fn unavailable(name: &str) -> Reading {
    Reading::new(
        format!("{name} —"),
        format!("{name} data unavailable"),
        match name {
            "CPU" => Glyph::Processor,
            "RAM" => Glyph::Ram,
            "GPU" => Glyph::Display,
            "Disk" | "I/O" => Glyph::Disk,
            "Network" => Glyph::Wired,
            "CPU °C" => Glyph::Thermometer,
            "Battery" => Glyph::Battery,
            "Brightness" => Glyph::Sun,
            _ => Glyph::None,
        },
    )
    .tone(Tone::Muted)
}

impl Sampler {
    fn cpu(&mut self) -> Option<Reading> {
        // CPU totals are always first. Do not copy every per-core and IRQ counter.
        let mut first = String::with_capacity(144);
        BufReader::with_capacity(512, fs::File::open("/proc/stat").ok()?)
            .read_line(&mut first)
            .ok()?;
        let fields = cpu(&first)?;
        let previous = self.cpu.replace(fields);
        let Some(prev) = previous else {
            return Some(Reading::new(
                "CPU —",
                "Sampling CPU activity",
                Glyph::Processor,
            ));
        };
        let delta = std::array::from_fn::<_, 8, _>(|i| fields[i].saturating_sub(prev[i]));
        let total = delta.iter().sum::<u64>();
        let busy = percent(total.saturating_sub(delta[3] + delta[4]), total);
        let wait = percent(delta[4], total);
        let mut tip = format!("CPU   {busy}%\nI/O wait   {wait}%");
        let pressure = read("/proc/pressure/cpu");
        if let Some(value) = pressure
            .split_whitespace()
            .find_map(|v| v.strip_prefix("avg10="))
        {
            tip.push_str(&format!("\nPressure   {value}% (10 s)"));
        }
        tip.push_str("\nClick for Task Manager");
        Some(Reading::new(format!("CPU {busy}%"), tip, Glyph::Processor).level(busy))
    }

    fn memory(&self, detailed: bool) -> Option<Reading> {
        let (used, total, swap, limit) = meminfo(&read("/proc/meminfo"))?;
        let pct = percent(used, total);
        let label = if detailed {
            format!("{}/{}G", compact_gib(used), compact_gib(total))
        } else {
            format!("RAM {pct}%")
        };
        let tip = format!(
            "Memory    {} / {} GiB · {pct}%\nSwap    {} / {} GiB\nClick for Task Manager",
            gib(used),
            gib(total),
            gib(swap),
            gib(limit)
        );
        Some(Reading::new(label, tip, Glyph::Ram).level(pct))
    }

    fn storage(&mut self) -> Option<Reading> {
        let (r, w) = block_io(&read("/proc/diskstats"))?;
        let now = Instant::now();
        let text = self
            .io
            .replace((r, w, now))
            .map(|(a, b, t)| amount_pair(r.saturating_sub(a), w.saturating_sub(b), now - t))
            .unwrap_or_else(|| "Disk ···".into());
        Some(Reading::new(
            text,
            format!(
                "Disk read ↓ / write ↑ per second\nRead   {} GiB\nWritten   {} GiB",
                gib(r),
                gib(w)
            ),
            Glyph::Disk,
        ))
    }

    fn traffic(&mut self, dev: &str) -> Option<Reading> {
        if dev.is_empty() {
            return None;
        }
        let base = Path::new("/sys/class/net").join(dev).join("statistics");
        let r = scalar(base.join("rx_bytes"))?;
        let w = scalar(base.join("tx_bytes"))?;
        let now = Instant::now();
        let text = self
            .net
            .replace((dev.into(), r, w, now))
            .filter(|(old, ..)| old == dev)
            .map(|(_, a, b, t)| amount_pair(r.saturating_sub(a), w.saturating_sub(b), now - t))
            .unwrap_or_else(|| dev.into());
        Some(Reading::new(
            text,
            format!(
                "{dev} · Download ↓ / upload ↑ per second\nReceived   {} GiB\nSent   {} GiB",
                gib(r),
                gib(w)
            ),
            Glyph::Wired,
        ))
    }

    fn ping(&mut self, dev: &str, gw: Option<Ipv4Addr>) -> Reading {
        let Some(ip) = gw else {
            return Reading::new("— ms", "No IPv4 gateway", Glyph::Speed).tone(Tone::Muted);
        };
        if !self
            .last_ping
            .as_ref()
            .is_some_and(|(d, i)| d == dev && *i == ip)
        {
            self.delays.clear();
            self.last_ping = Some((dev.into(), ip));
        }
        let value = echo(dev, ip);
        if self.delays.len() == 20 {
            self.delays.pop_front();
        }
        self.delays.push_back(value);
        let readings: Vec<_> = self.delays.iter().flatten().collect();
        let loss = (self.delays.len() - readings.len()) * 100 / self.delays.len();
        let jitter = readings
            .windows(2)
            .map(|p| (p[1] - p[0]).abs())
            .sum::<f64>()
            / readings.len().saturating_sub(1).max(1) as f64;
        let label = ping_label(value);
        let detail = value
            .map(|ms| format!("{ms:.2} ms"))
            .unwrap_or_else(|| "No reply".into());
        let tone = if loss >= 25 {
            Tone::Alert
        } else if value.is_none_or(|ms| ms > 40.) {
            Tone::Warning
        } else {
            Tone::Good
        };
        Reading::new(
            label,
            format!("{dev} · Gateway {ip} · {detail}\nJitter {jitter:.1} ms · Loss {loss}%"),
            Glyph::Speed,
        )
        .tone(tone)
    }

    pub fn sample(&mut self, cfg: &Config) -> Vec<(Item, Reading)> {
        let mut out = Vec::new();
        let slow = self
            .slow
            .is_none_or(|when| when.elapsed() >= Duration::from_secs(5));
        if slow {
            self.slow = Some(Instant::now());
        }
        let (device, gateway) = if cfg.has(Network) || cfg.has(Traffic) || cfg.has(Ping) {
            network(&cfg.interface)
        } else {
            Default::default()
        };
        if cfg.has(Temp) && (slow || self.fans.is_none()) {
            self.fans = Some(crate::fans::current());
        } else if !cfg.has(Temp) {
            self.fans.take();
        }
        for &item in cfg.rows.iter().flatten() {
            let result = match item {
                Cpu | Load => self.cpu().unwrap_or_else(|| unavailable("CPU")),
                Memory | Ram => self
                    .memory(item == Memory)
                    .unwrap_or_else(|| unavailable("RAM")),
                Disk if slow => filesystem().unwrap_or_else(|| unavailable("Disk")),
                Network => status(&device),
                Traffic => self
                    .traffic(&device)
                    .unwrap_or_else(|| unavailable("Network")),
                Storage => self.storage().unwrap_or_else(|| unavailable("I/O")),
                Temp => {
                    let mut data = device_temp().unwrap_or_else(|| unavailable("CPU °C"));
                    if let Some(readings) = &self.fans {
                        data.tip.push_str("\n\nFan speeds\n");
                        data.tip.push_str(readings);
                    }
                    data
                }
                Gpu => graphics().unwrap_or_else(|| unavailable("GPU")),
                Battery if slow => battery().unwrap_or_else(|| unavailable("Battery")),
                Backlight => backlight().unwrap_or_else(|| unavailable("Brightness")),
                Ping if slow && config::live() => self.ping(&device, gateway),
                _ => continue,
            };
            out.push((item, result));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_monitor_units() {
        assert_eq!(
            ping_reply("64 bytes from gateway: icmp_seq=1 ttl=64 time=0.352 ms"),
            Some(0.352)
        );
        assert_eq!(
            ping_reply("1 packets transmitted, 0 received, 100% packet loss, time 0ms"),
            None
        );
        for (ms, label) in [
            (Some(3.2), "3.2ms"),
            (Some(98.1), "98ms"),
            (Some(120.4), "120ms"),
            (None, "— ms"),
        ] {
            assert_eq!(ping_label(ms), label);
        }
        assert_eq!(rate(128 * 1024 * 1024, 1.), "128M");
        assert_eq!(rate(1024 * 1024 * 1024, 1.), "1.0G");
        assert_eq!(compact_gib(32 << 30), "32");
    }
    #[test]
    #[ignore = "requires loopback and iputils-ping"]
    fn ping_loopback() {
        let value = system_echo("lo", Ipv4Addr::LOCALHOST).expect("iputils loopback reply");
        assert!(ping_label(Some(value)).ends_with("ms"));
        let mut sampler = Sampler::default();
        let result = sampler.ping("lo", Some(Ipv4Addr::LOCALHOST));
        assert!(result.label.ends_with("ms") && !result.label.contains('—'));
        assert!(result.tip.contains("Loss 0%"));
    }
    #[test]
    fn route_chosen_by_metric_and_interface() {
        let routes = "eth1 00000000 0100A8C0 0003 0 0 30 00000000\neth2 00000000 01010A0A 0003 0 0 10 00000000";
        assert_eq!(
            route(routes, "auto"),
            Some(("eth2".into(), Some(Ipv4Addr::new(10, 10, 1, 1))))
        );
        assert_eq!(route(routes, "eth1").unwrap().0, "eth1");
        assert!(route(routes, "missing").is_none());
    }
    #[test]
    fn no_cache_as_used_memory() {
        assert_eq!(
            meminfo("MemTotal: 100 kB\nMemFree: 60 kB\nMemAvailable: 85 kB\n"),
            Some((15 * 1024, 100 * 1024, 0, 0))
        );
        assert_eq!(cpu("cpu 1 2 3 4 5 6 7 8 9"), Some([1, 2, 3, 4, 5, 6, 7, 8]));
        assert_eq!(rate(1024, 1.), "1K");
    }
}

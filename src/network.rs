//! Opt-in panel counters. Resolve the route on every sample so hotplug needs no restart.
use serde_json::json;
use std::{
    fs,
    io::{self, Write},
    net::Ipv4Addr,
    process::Command,
    time::{Duration, Instant},
};

pub fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 15
        && !name.starts_with(['.', '-'])
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

fn route(text: &str, choice: &str) -> Option<(String, Ipv4Addr)> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let name = fields.next()?;
            if !valid(name) || (choice != "auto" && name != choice) || fields.next()? != "00000000"
            {
                return None;
            }
            let gateway = u32::from_str_radix(fields.next()?, 16).ok()?;
            let flags = u32::from_str_radix(fields.next()?, 16).ok()?;
            let metric = fields.nth(2)?.parse::<u32>().ok()?;
            if flags & 1 == 0 || fields.next()? != "00000000" {
                return None;
            }
            Some((
                metric,
                name.to_owned(),
                Ipv4Addr::from(gateway.to_le_bytes()),
            ))
        })
        .min_by_key(|r| r.0)
        .map(|(_, dev, gw)| (dev, gw))
}

fn device(choice: &str) -> (String, Option<Ipv4Addr>) {
    if let Some((dev, gw)) = route(
        &fs::read_to_string("/proc/net/route").unwrap_or_default(),
        choice,
    ) {
        return (dev, (!gw.is_unspecified()).then_some(gw));
    }
    if choice != "auto" {
        return (choice.into(), None);
    }
    let v6 = fs::read_to_string("/proc/net/ipv6_route").unwrap_or_default();
    if let Some(dev) = v6
        .lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            if f.next()? != "00000000000000000000000000000000" || f.next()? != "00" {
                return None;
            }
            let name = f.next_back()?;
            (valid(name) && name != "lo").then_some(name)
        })
        .next()
    {
        return (dev.into(), None);
    }
    ("offline".into(), None)
}

fn counter(dev: &str, direction: &str) -> Option<u64> {
    fs::read_to_string(format!("/sys/class/net/{dev}/statistics/{direction}_bytes"))
        .ok()?
        .trim()
        .parse()
        .ok()
}
fn rate(bytes: f64) -> String {
    if bytes >= 1048576. {
        format!("{:.1}M", bytes / 1048576.)
    } else if bytes >= 1024. {
        format!("{:.0}K", bytes / 1024.)
    } else {
        format!("{bytes:.0}B")
    }
}

pub fn monitor(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let [kind, choice] = args else {
        return Err("expected network or ping and interface".into());
    };
    if !valid(choice) || !matches!(kind.as_str(), "network" | "ping") {
        return Err("invalid network monitor".into());
    }
    let mut prev: Option<(String, u64, u64, Instant)> = None;
    let ping = kind == "ping";
    if ping
        && (std::env::var_os("PICKLEDE_PREVIEW_DIR").is_some()
            || std::env::var("PICKLEDE_SESSION").as_deref() != Ok("1"))
    {
        return Err("gateway checks require a login session".into());
    }
    let mut history = std::collections::VecDeque::<Option<f64>>::new();
    let mut target = None;
    let mut out = io::stdout().lock();
    loop {
        let (dev, gw) = device(choice);
        let (text, tooltip) = if ping {
            if target.as_ref() != Some(&(dev.clone(), gw)) {
                history.clear();
                target = Some((dev.clone(), gw));
            }
            if let Some(address) = gw {
                let ms = Command::new("ping")
                    .env("LC_ALL", "C")
                    .args(["-n", "-c", "1", "-W", "1", "-I", &dev, &address.to_string()])
                    .output()
                    .ok()
                    .and_then(|o| String::from_utf8(o.stdout).ok())
                    .and_then(|s| {
                        s.split_once("time=")?
                            .1
                            .split_whitespace()
                            .next()?
                            .parse::<f64>()
                            .ok()
                    });
                if history.len() >= 20 {
                    history.pop_front();
                }
                history.push_back(ms);
                let samples: Vec<_> = history.iter().flatten().collect();
                let loss = (history.len() - samples.len()) * 100 / history.len();
                let jitter = samples.windows(2).map(|v| (v[0] - v[1]).abs()).sum::<f64>()
                    / samples.len().saturating_sub(1).max(1) as f64;
                (
                    ms.map_or_else(|| "— ms".into(), |n| format!("{n:.1} ms")),
                    format!("{dev} · Gateway {address}\nJitter {jitter:.1} ms · Loss {loss}%"),
                )
            } else {
                ("— ms".into(), format!("{dev} · No IPv4 gateway"))
            }
        } else if let (Some(rx), Some(tx)) = (counter(&dev, "rx"), counter(&dev, "tx")) {
            let now = Instant::now();
            let text = if let Some((old, a, b, t)) = prev.replace((dev.clone(), rx, tx, now))
                && dev == old
            {
                let interval = now.duration_since(t).as_secs_f64().max(0.01);
                format!(
                    "↓ {} ↑ {}",
                    rate(rx.saturating_sub(a) as f64 / interval),
                    rate(tx.saturating_sub(b) as f64 / interval)
                )
            } else {
                dev.clone()
            };
            (
                text,
                format!(
                    "{dev} · Transfer per second\nReceived {:.2} GiB\nSent {:.2} GiB",
                    rx as f64 / 1073741824.,
                    tx as f64 / 1073741824.
                ),
            )
        } else {
            prev = None;
            ("Offline".into(), format!("{dev} · No active connection"))
        };
        if writeln!(out, "{}", json!({"text":text,"tooltip":tooltip})).is_err()
            || out.flush().is_err()
        {
            break;
        }
        std::thread::sleep(Duration::from_secs(if ping { 5 } else { 2 }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn routes_follow_metric_and_pinned_devices() {
        let rows = "eth0 00000000 0101A8C0 0003 0 0 100 00000000\nwlan0 00000000 0100000A 0003 0 0 20 00000000";
        assert_eq!(
            route(rows, "auto"),
            Some(("wlan0".into(), Ipv4Addr::new(10, 0, 0, 1)))
        );
        assert_eq!(route(rows, "eth0").unwrap().0, "eth0");
        assert!(route(rows, "eno1").is_none());
        for invalid in [
            "",
            "-h",
            "a b",
            "../x",
            "x;y",
            "$(date)",
            "1234567890123456",
        ] {
            assert!(!valid(invalid))
        }
    }
}

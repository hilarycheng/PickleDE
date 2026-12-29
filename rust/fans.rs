//! Read-only Linux hardware monitoring. Call only from a visible page or an enabled monitor.
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

fn text(path: &Path) -> io::Result<String> {
    let mut raw = String::new();
    fs::File::open(path)?.take(512).read_to_string(&mut raw)?;
    Ok(raw.trim().to_owned())
}

fn failure(error: &io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::PermissionDenied => "permission denied",
        io::ErrorKind::NotFound => "disconnected",
        io::ErrorKind::InvalidData => "invalid reading",
        _ => "unavailable",
    }
}

fn clean(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .take(44)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn number(file: &str, prefix: &str, suffix: &str) -> Option<u32> {
    let id = file.strip_prefix(prefix)?.strip_suffix(suffix)?;
    if !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    id.parse().ok()
}

fn power(path: &Path, read: &impl Fn(&Path) -> io::Result<String>) -> Result<(), &'static str> {
    match read(&path.join("device/power/runtime_status")) {
        Ok(state) => match state.as_str() {
            "active" | "unsupported" => Ok(()),
            "suspended" | "suspending" | "resuming" => Err("device asleep"),
            _ => Err("power status unavailable"),
        },
        // Motherboard monitoring chips need not implement runtime power management.
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(failure(&e)),
    }
}

fn channel(
    path: &Path,
    name: &str,
    id: u32,
    read: &impl Fn(&Path) -> io::Result<String>,
) -> String {
    let title = format!("{name} fan{id}");
    // Recheck immediately before each live reading. Labels can touch hardware too.
    if let Err(reason) = power(path, read) {
        return format!("{title}   {reason}");
    }
    let label = read(&path.join(format!("fan{id}_label")))
        .map(|v| clean(&v))
        .unwrap_or_default();
    let name = if label.is_empty() {
        title
    } else {
        format!("{title} ({label})")
    };
    let value = match power(path, read) {
        Err(reason) => reason.to_owned(),
        Ok(()) => match read(&path.join(format!("fan{id}_input"))) {
            Ok(raw) => raw
                .parse::<u32>()
                .ok()
                .filter(|_| raw.bytes().all(|b| b.is_ascii_digit()))
                .map(|rpm| format!("{rpm} RPM"))
                .unwrap_or_else(|| "invalid reading".into()),
            Err(e) => failure(&e).to_owned(),
        },
    };
    format!("{name}   {value}")
}

fn scan(root: &Path, read: impl Fn(&Path) -> io::Result<String>) -> String {
    let entries = match fs::read_dir(root) {
        Ok(dirs) => dirs,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return "Hardware monitoring unavailable".into();
        }
        Err(e) => return format!("Hardware monitoring {}", failure(&e)),
    };
    let mut chips = Vec::new();
    let mut lines = Vec::new();
    for entry in entries.take(128) {
        match entry {
            Ok(chip) => {
                if let Some(index) = number(&chip.file_name().to_string_lossy(), "hwmon", "") {
                    chips.push((index, chip.path()));
                }
            }
            Err(e) => lines.push(format!("Fan sensors {}", failure(&e))),
        }
    }
    chips.sort_unstable();
    for (index, path) in chips {
        let entries = match fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(e) => {
                lines.push(format!("hwmon{index}   {}", failure(&e)));
                continue;
            }
        };
        let mut channels = Vec::new();
        for entry in entries.take(2048) {
            match entry {
                Ok(file) => {
                    if let Some(id) = number(&file.file_name().to_string_lossy(), "fan", "_input") {
                        channels.push(id);
                    }
                }
                Err(e) => lines.push(format!("hwmon{index}   {}", failure(&e))),
            }
        }
        if channels.is_empty() {
            continue;
        }
        channels.sort_unstable();
        let name = power(&path, &read)
            .ok()
            .and_then(|_| read(&path.join("name")).ok())
            .map(|s| clean(&s))
            .unwrap_or_default();
        let source = if name.is_empty() {
            format!("hwmon{index}")
        } else {
            name
        };
        for id in channels {
            if lines.len() >= 64 {
                lines.push("Additional fan sensors omitted".into());
                return lines.join("\n");
            }
            lines.push(channel(&path, &source, id, &read));
        }
    }
    if lines.is_empty() {
        "No fan speed sensors detected".into()
    } else {
        lines.join("\n")
    }
}

pub fn current() -> String {
    scan(Path::new("/sys/class/hwmon"), text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_valid_zero_invalid_values_permission_denial_and_unplug() {
        let base = Path::new("hwmon3");
        let read = |path: &Path| match path.file_name().unwrap().to_str().unwrap() {
            "fan1_label" => Ok("CPU".into()),
            "fan1_input" => Ok("0".into()),
            "fan2_input" => Ok("optional".into()),
            "fan3_input" => Err(io::ErrorKind::PermissionDenied.into()),
            "fan5_input" => Ok("-12".into()),
            "fan6_input" => Ok("1216".into()),
            _ => Err(io::ErrorKind::NotFound.into()),
        };
        for (id, result) in [
            (1, "(CPU)   0 RPM"),
            (2, "invalid reading"),
            (3, "permission denied"),
            (4, "disconnected"),
            (5, "invalid reading"),
            (6, "1216 RPM"),
        ] {
            assert!(channel(base, "nct", id, &read).ends_with(result));
        }
        assert_eq!(number("fan10_input", "fan", "_input"), Some(10));
        assert_eq!(number("fan2_target", "fan", "_input"), None);
        assert_eq!(number("fan+2_input", "fan", "_input"), None);
    }

    #[test]
    fn suspended_or_transitioning_devices_are_not_queried() {
        for state in ["suspended", "suspending", "resuming"] {
            let result = channel(Path::new("device"), "gpu", 1, &|p| {
                assert!(
                    p.ends_with("device/power/runtime_status"),
                    "read attempted: {p:?}"
                );
                Ok(state.into())
            });
            assert!(result.ends_with("device asleep"));
        }
    }

    #[test]
    #[ignore = "Read-only observation of local hwmon, without model-specific expectations"]
    fn local_fan_readings() {
        println!("{}", current());
    }
}

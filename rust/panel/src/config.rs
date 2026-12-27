//! Read only the panel data. Widget commands are fixed actions, never shell fragments.
use serde_json::Value;
use std::{
    env, fs,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    Start,
    Spaces,
    Picker,
    Clock,
    Cpu,
    Ram,
    Disk,
    Battery,
    Backlight,
    Media,
    Radio,
    Tray,
    Network,
    Bluetooth,
    Audio,
    Settings,
    Power,
    Tibo,
    Codex,
    Traffic,
    Storage,
    Gpu,
    Load,
    Temp,
    Memory,
    Ping,
    Volume,
    Weather,
}
use Item::*;

impl Item {
    fn parse(key: &str) -> Option<Self> {
        Some(match key {
            "custom/start" | "start" => Start,
            "sway/workspaces" | "workspaces" => Spaces,
            "custom/workspace" | "workspace" => Picker,
            "clock" => Clock,
            "cpu" => Cpu,
            "memory" => Ram,
            "disk" => Disk,
            "battery" => Battery,
            "backlight" => Backlight,
            "mpris" => Media,
            "radio" => Radio,
            "tray" => Tray,
            "network" => Network,
            "bluetooth" => Bluetooth,
            "pulseaudio" => Audio,
            "custom/settings" | "settings" => Settings,
            "custom/power" | "power" => Power,
            "custom/tibo" | "tibo" => Tibo,
            "custom/codex" | "codex" => Codex,
            "custom/eno1_io" | "traffic" => Traffic,
            "custom/md_io" | "storage" => Storage,
            "custom/amdgpu" | "gpu" => Gpu,
            "custom/cpu_stats" | "load" => Load,
            "custom/cpu_temp" | "temperature" => Temp,
            "custom/memory_info" | "memory_info" => Memory,
            "custom/ping" | "ping" => Ping,
            "custom/volume" | "volume" => Volume,
            "custom/weather" | "weather" => Weather,
            _ => return None,
        })
    }

    fn monitor(key: &str) -> Option<Self> {
        match key {
            "cpu" => Some(Load),
            "memory" => Some(Memory),
            "disk" => Some(Storage),
            "network" => Some(Traffic),
            _ => Self::parse(key)
                .filter(|i| matches!(i, Tibo | Codex | Gpu | Temp | Ping | Volume | Weather)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Studio,
    Compact,
    Classic,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icons {
    Actions,
    Text,
    Both,
    Only,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Border {
    None,
    Solid,
    Double,
    Dotted,
    Dashed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub rows: [Vec<Item>; 3],
    pub style: Style,
    pub icons: Icons,
    pub launcher_icon: String,
    pub height: i32,
    pub font: i32,
    pub icon: i32,
    pub tray_spacing: i32,
    pub step: i32,
    pub delay: u64,
    pub radius: i32,
    pub border: Border,
    pub stroke: i32,
    pub clock: String,
    pub hk_holidays: bool,
    pub interface: String,
    pub dock: Option<bool>,
    pub charts: bool,
    pub dense: bool,
    pub palette: [u32; 4],
}

pub fn path() -> PathBuf {
    glib::user_config_dir().join("picklede/desktop.json")
}

pub fn live() -> bool {
    env::var_os("PICKLEDE_PREVIEW_DIR").is_none()
        && env::var("PICKLEDE_SESSION").as_deref() == Ok("1")
}

fn read(path: &Path) -> io::Result<Value> {
    let mut bytes = Vec::new();
    let file = fs::File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("expected a regular panel profile"));
    }
    file.take(65537).read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return Err(io::Error::other("panel settings exceed 64 KiB"));
    }
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

fn names(v: &Value) -> impl Iterator<Item = &str> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str)
}

fn palette(v: &Value) -> Option<[u32; 4]> {
    let mut colors = [0; 4];
    for (i, dst) in colors.iter_mut().enumerate() {
        let text = v[i].as_str()?;
        if text.len() != 6 {
            return None;
        }
        *dst = u32::from_str_radix(text, 16).ok()?;
    }
    Some(colors)
}

const SECTIONS: [&str; 3] = ["modules-left", "modules-center", "modules-right"];

// Disabled widgets retain their saved position. Newly enabled ones join their default section.
pub fn order(opts: &Value) -> [Vec<Item>; 3] {
    let panel = &opts["panel"];
    let hidden = |key: &str| names(&opts["hidden_modules"]).any(|id| id == key);
    let mut rows: [Vec<Item>; 3] = Default::default();
    let [left, center, right] = &mut rows;
    if panel["workspace_buttons"] == true || panel["workspace_only"] == true {
        left.push(Spaces);
    }
    if panel["workspace_only"] != true {
        left.extend([Start, Picker]);
    }
    for item in names(&panel["monitors"]).filter_map(Item::monitor) {
        if !right.contains(&item) {
            right.push(item);
        }
    }
    if !hidden("clock") {
        if panel["monitor_style"] == "compact" || (panel["style"] == "compact" && !right.is_empty())
        {
            right.push(Clock);
        } else {
            center.push(Clock);
        }
    }
    for (key, item, default) in [
        ("cpu", Cpu, true),
        ("memory", Ram, true),
        ("disk", Disk, false),
        ("battery", Battery, false),
        ("backlight", Backlight, false),
        ("mpris", Media, false),
        ("radio", Radio, true),
        ("tray", Tray, true),
        ("network", Network, true),
        ("bluetooth", Bluetooth, true),
        ("pulseaudio", Audio, true),
    ] {
        let replaced = matches!(item, Cpu) && right.contains(&Load)
            || item == Ram && right.contains(&Memory)
            || item == Disk && right.contains(&Storage)
            || item == Network && right.contains(&Traffic)
            || item == Audio && right.contains(&Volume);
        if !replaced && !hidden(key) && panel[key].as_bool().unwrap_or(default) {
            right.push(item);
        }
    }
    right.extend([Settings, Power]);
    let mut ordered: [Vec<Item>; 3] = Default::default();
    for (i, section) in SECTIONS.iter().enumerate() {
        for item in names(&panel["positions"][section]).filter_map(Item::parse) {
            if rows.iter().any(|row| row.contains(&item))
                && !ordered.iter().any(|row| row.contains(&item))
            {
                ordered[i].push(item)
            }
        }
    }
    for (i, row) in rows.into_iter().enumerate() {
        for item in row {
            if !ordered.iter().any(|row| row.contains(&item)) {
                ordered[i].push(item);
            }
        }
    }
    ordered
}

impl Config {
    pub fn load(profile: Option<&Path>) -> io::Result<Self> {
        let opts = match read(&path()) {
            Ok(opts) if opts.is_object() => opts,
            Ok(_) => return Err(io::Error::other("expected desktop settings object")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Value::Null,
            Err(e) => return Err(e),
        };
        let profile = profile.map(read).transpose()?;
        let mut config = Self::parse(&opts);
        if let Some(file) = profile {
            let root = if file.is_array() { &file[0] } else { &file };
            if SECTIONS.iter().any(|key| root[*key].is_array()) {
                let mut seen = std::collections::HashSet::new();
                config.rows = SECTIONS.map(|s| {
                    names(&root[s])
                        .filter_map(Item::parse)
                        .filter(|item| seen.insert(*item))
                        .collect()
                });
                config.dense = config.style != Style::Classic
                    && seen
                        .iter()
                        .filter(|item| {
                            matches!(
                                item,
                                Tibo | Codex
                                    | Traffic
                                    | Storage
                                    | Gpu
                                    | Load
                                    | Temp
                                    | Memory
                                    | Ping
                                    | Volume
                                    | Weather
                            )
                        })
                        .count()
                        >= 8;
                if let Some(height) = root["height"].as_i64() {
                    config.height = height.clamp(20, 80) as i32;
                }
                if let Some(size) = root["tray"]["icon-size"].as_i64() {
                    config.icon = size.clamp(10, 48) as i32;
                }
                if let Some(spacing) = root["tray"]["spacing"].as_i64() {
                    config.tray_spacing = spacing.clamp(0, 24) as i32;
                }
                if let Some(step) = root["pulseaudio"]["scroll-step"].as_i64() {
                    config.step = step.clamp(1, 10) as i32;
                }
            } else if root["panel"].is_object() {
                let hk_holidays = config.hk_holidays;
                config = Self::parse(root);
                // A separate panel profile cannot opt the user into a network request.
                config.hk_holidays = hk_holidays;
            } else if root["positions"].is_object() {
                let mut merged = opts;
                merged["panel"] = root.clone();
                config = Self::parse(&merged);
            }
        }
        Ok(config)
    }

    pub fn parse(opts: &Value) -> Self {
        let p = &opts["panel"];
        let rows = order(opts);
        let style = match p["style"].as_str() {
            Some("compact") => Style::Compact,
            Some("classic") => Style::Classic,
            _ => Style::Studio,
        };
        let icons = match p["icons"].as_str() {
            Some("text") => Icons::Text,
            Some("both") => Icons::Both,
            Some("icons") => Icons::Only,
            _ => Icons::Actions,
        };
        let number = |key: &str, def, i, j| p[key].as_i64().unwrap_or(def).clamp(i, j) as i32;
        let border = match p["border"].as_str() {
            Some("solid") => Border::Solid,
            Some("dotted") => Border::Dotted,
            Some("dashed") => Border::Dashed,
            Some("double") => Border::Double,
            _ => Border::None,
        };
        let stroke = if border == Border::None {
            0
        } else {
            number(
                "border_width",
                1,
                if border == Border::Double { 3 } else { 1 },
                6,
            )
        };
        let font = number("font_size", 13, 9, 28);
        let icon = number("icon_size", 16, 10, 48);
        let content = ((font * 4 + 2) / 3 + 6).max(if icons != Icons::Text {
            (icon * 5 + 3) / 4 + 6
        } else if rows.iter().any(|row| row.contains(&Tray)) {
            icon + 4
        } else {
            0
        });
        let height = number("height", 30, 20, 80).max(content + stroke * 2);
        let name = p["theme"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| opts["theme"].as_str())
            .unwrap_or("Cinder");
        let compact = p["monitor_style"] == "compact";
        let palette = if compact {
            [0x020304, 0xe5e9f0, 0xffffff, 0x39414d]
        } else {
            let themes: Value = serde_json::from_str(include_str!("../../../session/themes.json"))
                .expect("built-in palette");
            palette(&opts["custom_themes"][name])
                .or_else(|| palette(&themes[name]))
                .unwrap_or([0x1c1a19, 0xf6f1e9, 0xe6b786, 0x39322e])
        };
        let clock = match p["clock_format"].as_str() {
            Some("short") => "%H:%M",
            Some("date") => "%a %Y-%m-%d   %H:%M",
            _ => "%a %Y-%m-%d   %H:%M:%S",
        };
        let device = p["interface"]
            .as_str()
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 15
                    && !s.starts_with(['-', '.'])
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
            })
            .unwrap_or("auto");
        let dock = match p["shortcuts"].as_str() {
            Some("color") => Some(true),
            Some("symbolic") => Some(false),
            _ => None,
        };
        Self {
            rows,
            style,
            icons,
            height,
            font,
            icon,
            palette,
            border,
            stroke,
            dock,
            clock: clock.into(),
            hk_holidays: opts["hk_holidays"] == true,
            interface: device.into(),
            launcher_icon: p["launcher_icon"].as_str().unwrap_or("grid").to_owned(),
            tray_spacing: number("tray_spacing", 7, 0, 24),
            step: number("volume_step", 5, 1, 10),
            delay: number("tooltip_delay", 200, 0, 2000) as u64,
            radius: number("radius", 0, 0, (height / 2).into()),
            charts: p["charts"] != false,
            dense: style != Style::Classic && names(&p["monitors"]).count() >= 8,
        }
    }

    pub fn has(&self, item: Item) -> bool {
        self.rows.iter().any(|row| row.contains(&item))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn holiday_downloads_need_explicit_consent() {
        for opts in [
            json!({}),
            json!({"hk_holidays": false}),
            json!({"hk_holidays": "true"}),
            json!({"panel": {"hk_holidays": true}}),
        ] {
            assert!(!Config::parse(&opts).hk_holidays);
        }
        assert!(Config::parse(&json!({"hk_holidays": true})).hk_holidays);
    }

    #[test]
    fn disabled_widgets_do_not_activate_or_duplicate() {
        let cfg = Config::parse(&json!({"hidden_modules":["tray"],"panel":{"cpu":false,
            "positions":{"modules-left":["clock","tray","cpu","custom/codex"],"modules-right":["clock"]}}}));
        assert_eq!(cfg.rows[0], vec![Clock, Start, Picker]);
        assert!(cfg.rows[1].is_empty());
        assert!(
            !cfg.has(Cpu) && !cfg.has(Tray) && !cfg.has(Codex) && !cfg.rows[2].contains(&Clock)
        );
    }
    #[test]
    fn legacy_positions_are_data_only() {
        let preset = json!({
            "style":"compact","workspace_only":true,
            "monitors":["tibo","codex","network","disk","gpu","cpu","temperature","memory","ping","volume","weather"],
            "positions":{"modules-left":["sway/workspaces"],"modules-center":[],
                "modules-right":["custom/tibo","custom/codex","custom/eno1_io","custom/md_io","custom/amdgpu",
                    "custom/cpu_stats","custom/cpu_temp","custom/memory_info","custom/ping","custom/volume",
                    "custom/weather","clock","tray","custom/settings","custom/power"]}
        });
        let cfg = Config::parse(&json!({"panel":preset,"hidden_modules":["bluetooth"]}));
        assert_eq!(cfg.rows[0], vec![Spaces]);
        assert!(cfg.rows[1].is_empty());
        assert_eq!(
            cfg.rows[2],
            vec![
                Tibo, Codex, Traffic, Storage, Gpu, Load, Temp, Memory, Ping, Volume, Weather,
                Clock, Tray, Settings, Power, Radio
            ]
        );
    }
    #[test]
    fn honors_custom_palette_and_height_limits() {
        let cfg = Config::parse(
            &json!({"panel":{"icon_size":48,"border":"double","height":20},"theme":"Custom",
            "custom_themes":{"Custom":["112233","556677","abcdef","123456"]}}),
        );
        assert_eq!(cfg.palette[2], 0xabcdef);
        assert_eq!(cfg.height, 72);
    }
}

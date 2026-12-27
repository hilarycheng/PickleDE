//! Apply the desktop palette and notification preferences without restarting the service.
use serde_json::Value;
use std::{
    fs,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub align: Align,
    pub bottom: bool,
    pub timeout: u64,
    pub font: i32,
    pub width: i32,
    pub radius: i32,
    pub top: i32,
    pub palette: [u32; 4],
}

pub fn path() -> PathBuf {
    glib::user_config_dir().join("picklede/desktop.json")
}

fn colors(v: &Value) -> Option<[u32; 4]> {
    let mut palette = [0; 4];
    for (index, dest) in palette.iter_mut().enumerate() {
        let hex = v[index].as_str()?;
        if hex.len() != 6 {
            return None;
        }
        *dest = u32::from_str_radix(hex, 16).ok()?;
    }
    Some(palette)
}
impl Config {
    pub fn load() -> io::Result<Self> {
        let mut bytes = Vec::new();
        let file = match fs::File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(path())
        {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::parse(&Value::Null)),
            other => other?,
        };
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("expected a regular desktop profile"));
        }
        file.take(65537).read_to_end(&mut bytes)?;
        if bytes.len() > 65536 {
            return Err(io::Error::other("desktop profile exceeds 64 KiB"));
        }
        let profile: Value = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        if !profile.is_object() {
            return Err(io::Error::other("expected desktop settings object"));
        }
        Ok(Self::parse(&profile))
    }

    pub fn parse(profile: &Value) -> Self {
        let prefs = &profile["notifications"];
        let position = prefs["position"].as_str().unwrap_or("top-right");
        let align = match position.split_once('-') {
            Some((_, "center")) => Align::Center,
            Some((_, "left")) => Align::Left,
            _ => Align::Right,
        };
        let bottom = position.starts_with("bottom-");
        let font = prefs["font"].as_i64().unwrap_or(11).clamp(10, 14) as i32;
        let timeout = prefs["timeout"]
            .as_u64()
            .filter(|v| matches!(v, 0 | 3000 | 5000 | 8000 | 12000))
            .unwrap_or(5000);
        let width = prefs["width"]
            .as_i64()
            .filter(|v| matches!(v, 300 | 364 | 420))
            .unwrap_or(364) as i32;
        let radius = prefs["radius"]
            .as_i64()
            .filter(|v| matches!(v, 0 | 6 | 10 | 16))
            .unwrap_or(10) as i32;
        let name = profile["theme"].as_str().unwrap_or("Cinder");
        let themes: Value = serde_json::from_str(include_str!("../../../session/themes.json"))
            .expect("built-in palette");
        let palette = colors(&profile["custom_themes"][name])
            .or_else(|| colors(&themes[name]))
            .unwrap_or([0x1c1a19, 0xf6f1e9, 0xe6b786, 0x39322e]);
        // All stacked cards must start below the same work area, even during a panel restart.
        let panel = &profile["panel"];
        let size = |key: &str, fallback, lo, hi| {
            panel[key].as_i64().unwrap_or(fallback).clamp(lo, hi) as i32
        };
        let icon = size("icon_size", 16, 10, 48);
        let text = size("font_size", 13, 9, 28);
        let stroke = match panel["border"].as_str() {
            Some("double") => size("border_width", 3, 3, 6),
            Some("solid" | "dotted" | "dashed") => size("border_width", 1, 1, 6),
            _ => 0,
        };
        let content = ((text * 4 + 2) / 3 + 6).max(if panel["icons"] == "text" {
            0
        } else {
            (icon * 5 + 3) / 4 + 6
        });
        let top = size("height", 30, 20, 80).max(content + stroke * 2) + 10;
        Self {
            align,
            bottom,
            timeout,
            font,
            width,
            radius,
            top,
            palette,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn defaults_and_desktop_theme() {
        let c = Config::parse(&Value::Null);
        assert_eq!(
            (c.align, c.bottom, c.timeout, c.width, c.top),
            (Align::Right, false, 5000, 364, 40)
        );
        let c = Config::parse(
            &json!({"theme":"Midnight","notifications":{"position":"bottom-center","timeout":0,"width":420,"font":14,"radius":16}}),
        );
        assert_eq!(c.palette[0], 0x121827);
        assert_eq!(
            (c.align, c.bottom, c.timeout, c.width, c.font, c.radius),
            (Align::Center, true, 0, 420, 14, 16)
        );
    }
}

use crate::config::{
    Config, Icons,
    Item::{self, *},
    Style,
};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Normal,
    Accent,
    Active,
    Alert,
    Good,
    Warning,
    Muted,
    Launch,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Glyph {
    #[default]
    None,
    Grid,
    Diamond,
    Menu,
    Cog,
    Power,
    Clock,
    Processor,
    Ram,
    Disk,
    Wifi,
    Wired,
    Offline,
    Bluetooth,
    Speaker,
    Mute,
    Battery,
    Sun,
    Cloud,
    Rain,
    Moon,
    Storm,
    Music,
    Radio,
    Thermometer,
    Display,
    Speed,
    Terminal,
    Folder,
    Brush,
    Editor,
    Picker,
    Share,
    Tray(u32, u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Widget(Item),
    Workspace(u8),
    Tray(u32),
    Shortcut(usize),
    Share,
    More,
    Resize,
    Page(i32),
    Option(usize),
    Station(usize),
    StopRadio,
    RadioVolume,
    Month(i8),
    CalendarLabel,
    Holiday(i32),
    HolidayHeading,
    HolidayName,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reading {
    pub label: String,
    pub tip: String,
    pub tone: Tone,
    pub glyph: Glyph,
    pub level: Option<u8>,
}

impl Reading {
    pub fn new(text: impl Into<String>, tip: impl Into<String>, glyph: Glyph) -> Self {
        Self {
            label: text.into(),
            tip: tip.into(),
            glyph,
            ..Self::default()
        }
    }
    pub fn level(mut self, value: u8) -> Self {
        self.level = Some(value);
        if value >= 90 {
            self.tone = Tone::Alert;
        }
        self
    }
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chip {
    pub target: Target,
    pub text: String,
    pub tip: String,
    pub glyph: Glyph,
    pub tone: Tone,
    pub chart: Vec<u8>,
}

impl Chip {
    pub fn new(
        target: Target,
        text: impl Into<String>,
        tip: impl Into<String>,
        glyph: Glyph,
        tone: Tone,
    ) -> Self {
        Self {
            target,
            text: text.into(),
            tip: tip.into(),
            glyph,
            tone,
            chart: Vec::new(),
        }
    }
}

#[derive(Default, PartialEq, Eq)]
pub struct Desktop {
    pub active: u8,
    pub locked: bool,
    pub sharing: bool,
    pub resize: bool,
    spaces: Vec<(u8, Tone)>,
}
impl Desktop {
    pub fn read(state: &Value) -> Self {
        let active = state["active"].as_u64().unwrap_or(1).clamp(1, 10) as u8;
        let mut spaces = Vec::new();
        for ws in state["workspaces"]
            .as_array()
            .into_iter()
            .flatten()
            .take(10)
        {
            let Some(id @ 1..=10) = ws["id"].as_u64() else {
                continue;
            };
            let tone = if ws["urgent"] == true {
                Tone::Alert
            } else if id as u8 == active {
                Tone::Active
            } else if ws["visible"] == true {
                Tone::Accent
            } else if ws["focus"].is_null() {
                continue;
            } else {
                Tone::Normal
            };
            spaces.push((id as u8, tone));
        }
        if spaces.is_empty() {
            spaces.push((active, Tone::Active));
        }
        Self {
            active,
            spaces,
            locked: state["locked"] == true,
            sharing: state["sharing"] == true,
            resize: state["resize_mode"] == true,
        }
    }
}

pub struct Model {
    pub cfg: Config,
    pub state: Desktop,
    pub readings: HashMap<Item, Reading>,
    pub tray: Vec<Chip>,
    history: HashMap<Item, VecDeque<u8>>,
}

impl Model {
    /// Previewing a theme must never open an account, network socket or audio connection.
    pub fn samples(&mut self) {
        for (item, text, tip, icon) in [
            (Audio, "50%", "Audio", Glyph::Speaker),
            (Volume, "50%", "Volume", Glyph::Speaker),
            (Bluetooth, "", "Bluetooth", Glyph::Bluetooth),
            (Network, "Wired", "Network", Glyph::Wired),
            (Disk, "42%", "Disk", Glyph::Disk),
            (Backlight, "72%", "Brightness", Glyph::Sun),
            (Battery, "86%", "Battery", Glyph::Battery),
            (Media, "Playing", "Media", Glyph::Music),
            (
                Tibo,
                if self.cfg.dense {
                    "Tibo ●"
                } else {
                    "Tibo ● 1"
                },
                "Latest post",
                Glyph::None,
            ),
            (
                Codex,
                if self.cfg.dense {
                    "Codex 82%"
                } else {
                    "Codex (82%), B: 16:00"
                },
                "Codex Usage",
                Glyph::None,
            ),
            (Traffic, "↓2.4M ↑96K", "Network I/O", Glyph::Wired),
            (Storage, "↓8.2M ↑4.1M", "Disk I/O", Glyph::Disk),
            (Gpu, "GPU 34%", "GPU · 51°C", Glyph::Display),
            (Temp, "46°C", "CPU temperature", Glyph::Thermometer),
            (Ping, "4.0ms", "Gateway ping", Glyph::Speed),
            (Weather, "24°C 72%", "Weather", Glyph::Sun),
        ] {
            let tone = if item == Tibo {
                Tone::Warning
            } else {
                Tone::Normal
            };
            self.set(
                item,
                Reading::new(text, format!("{tip} · Sample"), icon).tone(tone),
            );
        }
        for (item, label, icon, series) in [
            (
                Cpu,
                "12%",
                Glyph::Processor,
                &[
                    15, 27, 22, 12, 32, 41, 23, 70, 13, 18, 17, 32, 33, 14, 12, 21, 32, 65, 42, 27,
                    14, 30, 16, 12,
                ],
            ),
            (
                Load,
                "CPU 12%",
                Glyph::Processor,
                &[
                    15, 27, 22, 12, 32, 41, 23, 70, 13, 18, 17, 32, 33, 14, 12, 21, 32, 65, 42, 27,
                    14, 30, 16, 12,
                ],
            ),
            (
                Ram,
                "26%",
                Glyph::Ram,
                &[
                    32, 32, 27, 32, 32, 28, 27, 28, 31, 35, 36, 41, 44, 44, 45, 45, 47, 32, 27, 29,
                    28, 27, 27, 26,
                ],
            ),
            (
                Memory,
                "8.2/32G",
                Glyph::Ram,
                &[
                    32, 32, 27, 32, 32, 28, 27, 28, 31, 35, 36, 41, 44, 44, 45, 45, 47, 32, 27, 29,
                    28, 27, 27, 26,
                ],
            ),
        ] {
            if self.cfg.has(item) {
                for &value in series {
                    self.set(
                        item,
                        Reading::new(label, format!("{label} · Sample"), icon).level(value),
                    );
                }
            }
        }
    }
    pub fn new(cfg: Config) -> Self {
        Self {
            cfg,
            state: Desktop::read(&Value::Null),
            readings: HashMap::new(),
            tray: vec![],
            history: HashMap::new(),
        }
    }

    pub fn set(&mut self, item: Item, reading: Reading) -> bool {
        if !self.cfg.has(item) {
            return false;
        }
        let mut changed = self.readings.get(&item).is_none_or(|old| {
            old.label != reading.label || old.glyph != reading.glyph || old.tone != reading.tone
        });
        if self.cfg.charts
            && let Some(level) = reading.level
        {
            let samples = self.history.entry(item).or_default();
            let level = level.min(100);
            // An unchanged last sample still slides old peaks out of the chart.
            // Skip only when the whole ring is full and completely flat.
            if samples.len() != 24 || samples.iter().any(|v| *v != level) {
                if samples.len() == 24 {
                    samples.pop_front();
                }
                samples.push_back(level);
                changed = true;
            }
        }
        self.readings.insert(item, reading);
        changed
    }

    pub fn detail<'a>(&'a self, chip: &'a Chip) -> &'a str {
        // Tooltip data can change without invalidating any visible panel pixels.
        if let Target::Widget(item) = chip.target
            && let Some(value) = self.readings.get(&item)
        {
            return &value.tip;
        }
        &chip.tip
    }
    pub fn reconfigure(&mut self, cfg: Config) {
        self.readings.retain(|key, _| cfg.has(*key));
        self.history.retain(|key, _| cfg.charts && cfg.has(*key));
        self.cfg = cfg;
    }

    pub fn update_clock(&mut self) -> bool {
        if !self.cfg.has(Clock) {
            return false;
        }
        let Ok(now) = glib::DateTime::now_local() else {
            return false;
        };
        let fmt = |f: &str| now.format(f).map(|s| s.to_string()).unwrap_or_default();
        self.set(
            Clock,
            Reading::new(
                fmt(&self.cfg.clock),
                fmt("%A, %B %-d, %Y\n%H:%M · %Z\nClick for calendar · Right-click for panel settings"),
                Glyph::Clock,
            ),
        )
    }

    pub fn row(&self, index: usize) -> Vec<Chip> {
        let cfg = &self.cfg;
        let mut chips = vec![];
        if self.state.locked {
            return chips;
        }
        for &item in &cfg.rows[index] {
            let target = Target::Widget(item);
            match item {
                Radio if !self.readings.contains_key(&Radio) => {
                    chips.push(Chip::new(
                        target,
                        if matches!(cfg.icons, Icons::Text | Icons::Both) {
                            "Radio"
                        } else {
                            ""
                        },
                        "Hong Kong radio · Click for stations",
                        if cfg.icons == Icons::Text {
                            Glyph::None
                        } else {
                            Glyph::Radio
                        },
                        Tone::Normal,
                    ));
                }
                Start | Settings | Power => {
                    let (icon, text, tip, tone) = match item {
                        Start => (
                            match cfg.launcher_icon.as_str() {
                                "menu" => Glyph::Menu,
                                "diamond" => Glyph::Diamond,
                                _ => Glyph::Grid,
                            },
                            "Apps",
                            "Applications · Right-click for placement",
                            Tone::Launch,
                        ),
                        Settings => (
                            Glyph::Cog,
                            "Settings",
                            "Settings · Right-click for session health",
                            Tone::Normal,
                        ),
                        _ => (Glyph::Power, "Session", "Session", Tone::Accent),
                    };
                    let icon = if cfg.icons == Icons::Text {
                        Glyph::None
                    } else {
                        icon
                    };
                    let label = if matches!(cfg.icons, Icons::Text | Icons::Both) {
                        text
                    } else {
                        ""
                    };
                    chips.push(Chip::new(target, label, tip, icon, tone));
                }
                Spaces | Picker => {
                    if item == Picker {
                        let label = if !cfg.has(Spaces) {
                            (self.state.active % 10).to_string()
                        } else if cfg.icons == Icons::Text {
                            "Switch".into()
                        } else {
                            String::new()
                        };
                        chips.push(Chip::new(
                            target,
                            label,
                            "Switch workspace · Right-click to find a window",
                            if cfg.icons == Icons::Text {
                                Glyph::None
                            } else {
                                Glyph::Picker
                            },
                            Tone::Accent,
                        ));
                    } else {
                        for &(id, tone) in &self.state.spaces {
                            let tip =
                                format!("Workspace {} · Right-click to find a window", id % 10);
                            chips.push(Chip::new(
                                Target::Workspace(id),
                                (id % 10).to_string(),
                                tip,
                                Glyph::None,
                                tone,
                            ));
                        }
                    }
                }
                Tray => chips.extend(self.tray.iter().cloned()),
                _ => {
                    let Some(reading) = self.readings.get(&item) else {
                        continue;
                    };
                    let mut icon = reading.glyph;
                    let mut text = reading.label.clone();
                    let hardware = matches!(item, Audio | Volume | Bluetooth | Network | Radio);
                    if cfg.icons == Icons::Text
                        || (cfg.style != Style::Studio
                            && !hardware
                            && !text.is_empty()
                            && cfg.icons != Icons::Both)
                    {
                        icon = Glyph::None;
                    }
                    if hardware && matches!(cfg.icons, Icons::Both | Icons::Text) {
                        text = match item {
                            Audio => format!("Audio {text}"),
                            Bluetooth => {
                                let status = if !text.is_empty() {
                                    &text
                                } else if reading.tone == Tone::Muted {
                                    "Off"
                                } else {
                                    "On"
                                };
                                format!("BT {status}")
                            }
                            Network if text.is_empty() => "Offline".into(),
                            _ => text,
                        }
                    }
                    if cfg.icons == Icons::Only
                        && matches!(item, Network | Bluetooth | Audio | Radio)
                        && icon != Glyph::None
                    {
                        text.clear();
                    }
                    if text.is_empty() && icon == Glyph::None {
                        continue;
                    }
                    let mut chip = Chip::new(target, text, &reading.tip, icon, reading.tone);
                    if cfg.charts
                        && let Some(history) = self.history.get(&item)
                    {
                        chip.chart = history.iter().copied().collect();
                    }
                    chips.push(chip);
                }
            }
        }
        if index == 0 {
            if self.state.resize {
                chips.push(Chip::new(
                    Target::Resize,
                    "Resize · Esc",
                    "Click or press Esc to leave resize mode",
                    Glyph::None,
                    Tone::Warning,
                ));
            }
            if self.state.sharing {
                chips.push(Chip::new(
                    Target::Share,
                    "Sharing",
                    "Stop sharing",
                    Glyph::Share,
                    Tone::Alert,
                ));
            }
        }
        chips
    }

    pub fn shortcuts(&self) -> Vec<Chip> {
        let files = if std::env::var_os("PICKLEDE_PREVIEW_DIR").is_some() {
            ("Text Editor", Glyph::Editor)
        } else {
            ("Files", Glyph::Folder)
        };
        [
            ("Applications", Glyph::Grid),
            ("Terminal", Glyph::Terminal),
            files,
            ("Themes", Glyph::Brush),
            ("Settings", Glyph::Cog),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (label, icon))| Chip::new(Target::Shortcut(i), "", label, icon, Tone::Normal))
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn chart_skips_only_completely_flat_history_and_refreshes_metadata() {
        let mut model = Model::new(Config::parse(&Value::Null));
        let read = |level, tip| Reading::new("12%", tip, Glyph::Processor).level(level);
        assert!(model.set(Cpu, read(65, "first")));
        for _ in 0..24 {
            assert!(model.set(Cpu, read(12, "steady")));
        }
        let chip = model
            .row(2)
            .into_iter()
            .find(|c| c.target == Target::Widget(Cpu))
            .unwrap();
        assert!(!model.set(Cpu, read(12, "new pressure value")));
        assert_eq!(model.detail(&chip), "new pressure value");
        assert!(model.set(Cpu, read(13, "updated")));
        model.reconfigure(Config::parse(&json!({"panel":{"charts":false}})));
        assert!(model.history.is_empty());
        assert!(!model.set(Cpu, read(14, "metadata only")));
    }
    #[test]
    fn occupied_and_urgent_spaces_map_zero_to_ten() {
        let mut model = Model::new(Config::parse(&json!({"panel":{"workspace_only":true}})));
        model.state = Desktop::read(
            &json!({"active":10,"workspaces":[{"id":1,"focus":1},{"id":2},{"id":4,"urgent":true},{"id":10,"visible":true}]}),
        );
        let chips = model.row(0);
        assert_eq!(chips.len(), 3);
        assert_eq!(chips[1].tone, Tone::Alert);
        assert_eq!(chips[2].target, Target::Workspace(10));
        assert_eq!(chips[2].text, "0");
        model.state = Desktop::read(&json!({"locked":true}));
        assert!(model.row(0).is_empty());
    }
    #[test]
    fn charts_never_exceed_history_and_disabled_readings_are_ignored() {
        let mut model = Model::new(Config::parse(&Value::Null));
        for i in 0..100 {
            model.set(Cpu, Reading::default().level(i));
        }
        assert_eq!(model.history[&Cpu].len(), 24);
        assert!(!model.set(Gpu, Reading::new("Busy", "", Glyph::Display).level(90)));
    }
}

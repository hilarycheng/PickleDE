#[path = "../rust/workspace_defaults.rs"]
mod workspace_defaults;
pub(crate) use workspace_defaults::FocusPolicy;

use crate::{
    ServerState,
    desktop::{MAX_OUTPUTS, number},
    space,
};
use serde::{Deserialize, Serialize};
use smithay::input::keyboard::{ModifiersState, xkb};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    #[serde(skip)]
    pub theme: Option<Theme>,
    #[serde(skip)]
    pub hidden_modules: Option<BTreeSet<String>>,
    #[serde(skip)]
    pub panel: Option<PanelOptions>,
    #[serde(skip)]
    pub effects: Effects,
    #[serde(skip)]
    pub gaming_mode: bool,
    #[serde(skip)]
    pub notification_motion: bool,
    #[serde(skip)]
    pub software_renderer: bool,
    #[serde(skip)]
    pub gpu_recording: bool,
    #[serde(skip)]
    pub title_bar: crate::titlebar::Mode,
    #[serde(skip)]
    pub wallpaper: Option<&'static str>,
    #[serde(skip)]
    pub startup: bool,
    #[serde(skip)]
    pub keymap: crate::shortcuts::Overrides,
    #[serde(skip)]
    pub wayland_only: bool,
    #[serde(skip)]
    pub login_size: Option<[i32; 2]>,
    #[serde(skip)]
    pub region_extent: [i32; 2],
    #[serde(skip)]
    pub clipboard_mib: Option<u8>,
    #[serde(skip)]
    pub clipboard_items: Option<u16>,
    #[serde(skip)]
    pub clipboard_text_only: bool,
    pub default_layout: crate::tree::Mode,
    pub tab_height: Option<i32>,
    pub focus_on_map: bool,
    pub sway_shortcuts: bool,
    #[serde(skip)]
    pub managed_input_method: bool,
    pub xwayland: bool,
    pub idle_lock: u64,
    pub idle_blank: u64,
    pub rules: Vec<crate::placement::Rule>,
    pub half_screen_regions: bool,
    pub regions: BTreeMap<String, [i32; 4]>,
    pub bindings: BTreeMap<String, String>,
    pub plugins: BTreeMap<String, String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct DesktopOptions {
    app_workspaces: BTreeMap<String, serde_json::Value>,
    notifications: Notices,
    software_renderer: bool,
    gpu_recording: bool,
    wayland_only: bool,
    sway_shortcuts: Option<bool>,
    input_method: Option<String>,
    login_size: Option<[i32; 2]>,
    #[serde(deserialize_with = "clipboard_limit")]
    clipboard_mib: Option<u8>,
    #[serde(deserialize_with = "history_count")]
    clipboard_items: Option<u16>,
    #[serde(deserialize_with = "history_count")]
    pic_undo: Option<u16>,
    clipboard_text_only: bool,
    default_layout: Option<crate::tree::Mode>,
    tab_height: Option<i32>,
    title_bar: crate::titlebar::Mode,
    theme: Option<String>,
    wallpaper: Option<Wallpaper>,
    custom_themes: BTreeMap<String, [String; 4]>,
    appearance_slot: u8,
    #[serde(rename = "gtk_follow")]
    _gtk_follow: bool,
    panel: Option<PanelOptions>,
    effects: Effects,
    gaming_mode: bool,
    hidden_modules: BTreeSet<String>,
    applets: Vec<String>,
    applet_apps: Vec<String>,
    applications: Vec<String>,
    keyboard_shortcuts: BTreeMap<String, String>,
}

// Only an absent limit uses the default. Reject an explicit null like the GTK editor.
fn clipboard_limit<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<u8>, D::Error> {
    u8::deserialize(value).map(Some)
}

fn history_count<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<u16>, D::Error> {
    u16::deserialize(value).map(Some)
}

const PANEL_MODULES: [&str; 5] = ["clock", "tray", "network", "bluetooth", "pulseaudio"];

// Only this exact pair of rule and plugin sections identifies the old packaged
// Task Manager placement. Compare TOML values so comments and spacing do not matter.
const LOGIN_V5: &str = r#"
[[rules]]
app_id = "org.picklede.TaskManager"
floating = true
floating_size = [1040, 680]

[[rules]]
app_id = "org.picklede.Welcome"
floating = true
floating_size = [800, 560]

[plugins]
bar = "waybar -c /opt/PickleDE/config/waybar.json -s /opt/PickleDE/config/style.css"
notifications = "mako --background-color '#1c1a19' --text-color '#f6f1e9' --border-color '#e6b786'"
authentication = "/usr/libexec/polkit-mate-authentication-agent-1"
settings = "picklede-settings"
rfkill = "/usr/libexec/gsd-rfkill"
screencast = "/usr/libexec/xdg-desktop-portal-wlr"
input-method = "auto"
"#;

const MONITORS: [&str; 11] = [
    "tibo",
    "codex",
    "network",
    "disk",
    "gpu",
    "cpu",
    "temperature",
    "memory",
    "ping",
    "volume",
    "weather",
];

fn valid_panel_positions(positions: &BTreeMap<String, Vec<String>>) -> bool {
    let mut seen = BTreeSet::new();
    positions.iter().all(|(section, members)| {
        matches!(
            section.as_str(),
            "modules-left" | "modules-center" | "modules-right"
        ) && members.iter().all(|id| {
            seen.insert(id)
                && (PANEL_MODULES.contains(&id.as_str())
                    || matches!(
                        id.as_str(),
                        "custom/start"
                            | "custom/workspace"
                            | "sway/workspaces"
                            | "custom/settings"
                            | "custom/power"
                            | "cpu"
                            | "memory"
                            | "disk"
                            | "battery"
                            | "backlight"
                            | "mpris"
                            | "radio"
                            | "custom/tibo"
                            | "custom/codex"
                            | "custom/eno1_io"
                            | "custom/md_io"
                            | "custom/amdgpu"
                            | "custom/cpu_stats"
                            | "custom/cpu_temp"
                            | "custom/memory_info"
                            | "custom/ping"
                            | "custom/volume"
                            | "custom/weather"
                    ))
        })
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Wallpaper {
    Follow,
    Solid,
    Daybreak,
    Nightfall,
    Starlight,
    MilkyWay,
    Aurora,
    Moonlight,
    ChillHills,
    OceanBreeze,
}

impl Wallpaper {
    fn name(&self, theme: Option<&Theme>) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Daybreak => "daybreak",
            Self::Nightfall => "nightfall",
            Self::Starlight => "starlight",
            Self::MilkyWay => "milkyway",
            Self::Aurora => "aurora",
            Self::Moonlight => "moonlight",
            Self::ChillHills => "chillhills",
            Self::OceanBreeze => "oceanbreeze",
            Self::Follow => {
                let [r, g, b] = theme.map_or([0; 3], |t| t.base).map(u32::from);
                if 299 * r + 587 * g + 114 * b < 128000 {
                    "nightfall"
                } else {
                    "daybreak"
                }
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Animation {
    #[default]
    Off,
    Reveal,
    SlideUp,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BorderStyle {
    None,
    Focused,
    All,
    #[serde(rename = "thin_3d")]
    Thin3d,
}

// Only a missing style uses the old numeric setting. Match the editor's strict field validation.
fn border_style<'de, D: serde::Deserializer<'de>>(
    value: D,
) -> Result<Option<BorderStyle>, D::Error> {
    BorderStyle::deserialize(value).map(Some)
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Effects {
    pub border: u8,
    #[serde(
        deserialize_with = "border_style",
        skip_serializing_if = "Option::is_none"
    )]
    pub border_style: Option<BorderStyle>,
    pub inner_gap: u8,
    pub outer_gap: u8,
    pub smart_gaps: bool,
    pub animation: Animation,
    pub duration_ms: u16,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            border: 0,
            border_style: None,
            inner_gap: 0,
            outer_gap: 0,
            smart_gaps: false,
            animation: Animation::Off,
            duration_ms: 120,
        }
    }
}

impl Effects {
    // Width-only profiles used zero to disable borders and a positive width for the active frame.
    pub fn style(self) -> BorderStyle {
        self.border_style.unwrap_or(if self.border == 0 {
            BorderStyle::None
        } else {
            BorderStyle::Focused
        })
    }

    pub fn border_width(self) -> i32 {
        match self.style() {
            BorderStyle::None => 0,
            _ => i32::from(self.border.max(1)),
        }
    }
}

#[derive(Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct PanelOptions {
    style: String,
    height: u8,
    font_size: u8,
    icon_size: u8,
    tray_spacing: u8,
    tooltip_delay: u16,
    volume_step: u8,
    charts: bool,
    icons: String,
    shortcuts: String,
    cpu: bool,
    memory: bool,
    disk: bool,
    battery: bool,
    backlight: bool,
    mpris: bool,
    radio: bool,
    monitors: Vec<String>,
    monitor_style: String,
    workspace_buttons: bool,
    workspace_only: bool,
    clock_format: String,
    interface: String,
    positions: BTreeMap<String, Vec<String>>,
    launcher_icon: String,
    theme: String,
    border: String,
    border_width: u8,
    radius: u8,
}

impl Default for PanelOptions {
    fn default() -> Self {
        Self {
            style: "studio".into(),
            height: 30,
            font_size: 13,
            icon_size: 16,
            tray_spacing: 7,
            tooltip_delay: 200,
            volume_step: 5,
            charts: true,
            icons: "actions".into(),
            shortcuts: "off".into(),
            cpu: true,
            memory: true,
            disk: false,
            battery: false,
            backlight: false,
            mpris: false,
            radio: true,
            monitors: Vec::new(),
            monitor_style: "theme".into(),
            workspace_buttons: false,
            workspace_only: false,
            clock_format: "long".into(),
            interface: "auto".into(),
            positions: BTreeMap::new(),
            launcher_icon: "grid".into(),
            theme: String::new(),
            border: "none".into(),
            border_width: 1,
            radius: 0,
        }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Notices {
    position: String,
    font: u8,
    width: u16,
    timeout: u16,
    radius: u8,
    motion: bool,
}
impl Default for Notices {
    fn default() -> Self {
        Self {
            position: "top-right".into(),
            font: 11,
            width: 364,
            timeout: 5000,
            radius: 10,
            motion: true,
        }
    }
}

fn validate_tab_height(height: Option<i32>) -> Result<(), String> {
    if height.is_some_and(|h| !(18..=48).contains(&h)) {
        return Err("tab_height must be between 18 and 48 pixels".into());
    }
    Ok(())
}

impl DesktopOptions {
    fn has_startup(&self) -> bool {
        !self.applets.is_empty() || !self.applet_apps.is_empty() || !self.applications.is_empty()
    }

    fn validate(self) -> Result<Self, String> {
        validate_tab_height(self.tab_height)?;
        if self.app_workspaces.len() > workspace_defaults::LIMIT
            || self.app_workspaces.iter().any(|(app, ws)| {
                !workspace_defaults::valid_id(app)
                    || workspace_defaults::AppRule::parse(ws).is_none()
            })
        {
            return Err("invalid application workspace defaults".into());
        }
        let n = &self.notifications;
        if !matches!(
            n.position.as_str(),
            "top-right"
                | "top-center"
                | "top-left"
                | "bottom-left"
                | "bottom-center"
                | "bottom-right"
        ) || !matches!(n.font, 10..=14)
            || !matches!(n.width, 300 | 364 | 420)
            || !matches!(n.timeout, 0 | 3000 | 5000 | 8000 | 12000)
            || !matches!(n.radius, 0 | 6 | 10 | 16)
        {
            return Err("invalid notification settings".into());
        }
        if !matches!(
            self.input_method.as_deref(),
            None | Some("auto" | "off" | "fcitx5")
        ) {
            return Err("invalid input method".into());
        }
        if !matches!(self.effects.duration_ms, 80 | 120 | 180) {
            return Err("window animations require 80, 120 or 180 ms".into());
        }
        if self.effects.border > 6 || self.effects.inner_gap > 48 || self.effects.outer_gap > 48 {
            return Err("window borders must be 0–6 px and gaps 0–48 px".into());
        }
        if let Some([w, h]) = self.login_size
            && (!(800..=3840).contains(&w) || !(600..=2160).contains(&h))
        {
            return Err("invalid login resolution".into());
        }
        if self
            .clipboard_mib
            .is_some_and(|n| n > crate::clipboard::MAX_MIB)
        {
            return Err("invalid clipboard history limit".into());
        }
        if self
            .clipboard_items
            .is_some_and(|n| !(1..=crate::clipboard::MAX_ITEMS).contains(&n))
            || self.pic_undo.is_some_and(|n| !(1..=1024).contains(&n))
        {
            return Err("invalid history count".into());
        }
        if self.appearance_slot > 1 || self.custom_themes.len() > 32 {
            return Err("invalid appearance preferences".into());
        }
        if !self.custom_themes.is_empty() {
            let mut names: BTreeSet<_> = built_in_themes()?
                .keys()
                .map(|s| s.to_lowercase())
                .collect();
            names.insert("profile default".into());
            for (name, palette) in &self.custom_themes {
                if name.trim() != name
                    || !(1..=40).contains(&name.chars().count())
                    || !name
                        .chars()
                        .all(|c| c.is_alphanumeric() || " _-".contains(c))
                    || !names.insert(name.to_lowercase())
                    || palette
                        .iter()
                        .any(|s| s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    return Err("invalid custom theme".into());
                }
            }
        }
        for entries in [&self.applets, &self.applications] {
            if entries.len() > 64
                || entries
                    .iter()
                    .any(|s| s.is_empty() || s.contains(['/', '\0']))
            {
                return Err("invalid startup list".into());
            }
        }
        if self.applet_apps.len() > 32
            || self.applet_apps.iter().any(|id| {
                !id.ends_with(".desktop")
                    || id.len() <= ".desktop".len()
                    || id.len() > 255
                    || id.contains('/')
                    || id.chars().any(char::is_control)
            })
        {
            return Err("invalid tray application list".into());
        }
        if self
            .hidden_modules
            .iter()
            .any(|s| !PANEL_MODULES.contains(&s.as_str()))
        {
            return Err("unknown panel module".into());
        }
        if let Some(panel) = &self.panel
            && (!matches!(panel.style.as_str(), "studio" | "compact" | "classic")
                || !(20..=80).contains(&panel.height)
                || !(9..=28).contains(&panel.font_size)
                || !(10..=48).contains(&panel.icon_size)
                || panel.tray_spacing > 24
                || !matches!(panel.clock_format.as_str(), "long" | "date" | "short")
                || !crate::network::valid(&panel.interface)
                || !matches!(panel.volume_step, 1 | 2 | 5 | 10)
                || !matches!(panel.tooltip_delay, 0 | 100 | 200 | 400 | 700)
                || !(1..=6).contains(&panel.border_width)
                || panel.radius > 24
                || !valid_panel_positions(&panel.positions)
                || !matches!(panel.monitor_style.as_str(), "theme" | "compact")
                || panel.monitors.len() > MONITORS.len()
                || panel.monitors.iter().enumerate().any(|(i, name)| {
                    !MONITORS.contains(&name.as_str()) || panel.monitors[..i].contains(name)
                })
                || !matches!(panel.icons.as_str(), "actions" | "text" | "both" | "icons")
                || !matches!(panel.shortcuts.as_str(), "off" | "color" | "symbolic")
                || !matches!(panel.launcher_icon.as_str(), "grid" | "diamond" | "menu")
                || !matches!(
                    panel.border.as_str(),
                    "none" | "solid" | "dashed" | "dotted" | "double"
                )
                || (!panel.theme.is_empty()
                    && !self.custom_themes.contains_key(&panel.theme)
                    && !built_in_themes()?.contains_key(&panel.theme)))
        {
            return Err("invalid panel preferences".into());
        }
        Ok(self)
    }
}

fn built_in_themes() -> Result<BTreeMap<String, [String; 4]>, String> {
    serde_json::from_str(include_str!("../session/themes.json")).map_err(|e| e.to_string())
}

#[derive(Clone, PartialEq)]
pub struct Theme {
    pub name: String,
    pub base: [u8; 3],
    pub text: [u8; 3],
    pub accent: [u8; 3],
}

pub fn desktop_options() -> Option<PathBuf> {
    if env::var("PICKLEDE_SESSION").as_deref() == Ok("1")
        || env::var_os("PICKLEDE_PREVIEW_DIR").is_some()
    {
        path().map(|p| p.with_file_name("desktop.json"))
    } else {
        None
    }
}

// The first framebuffer and advertised mode must agree before any client connects.
// Explicit placement regions take precedence if the profile changed between logins.
pub fn login_size(profile: Option<&Path>, nested: bool) -> Option<(i32, i32)> {
    if env::var("PICKLEDE_SESSION").as_deref() != Ok("1")
        || env::var_os("PICKLEDE_PREVIEW_DIR").is_some()
    {
        return None;
    }
    let read = |path: &Path| -> Option<String> {
        let file = fs::File::options()
            .read(true)
            .custom_flags(nix::libc::O_NONBLOCK | nix::libc::O_NOCTTY)
            .open(path)
            .ok()?;
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        let mut text = String::new();
        file.take(65537).read_to_string(&mut text).ok()?;
        (text.len() <= 65536).then_some(text)
    };
    let saved = desktop_options()
        .as_deref()
        .and_then(read)
        .and_then(|text| serde_json::from_str::<DesktopOptions>(&text).ok())
        .and_then(|opts| opts.validate().ok()?.login_size)
        .map(|[w, h]| (w, h));
    let (width, height) = saved.or_else(|| nested.then(crate::host::login_mode).flatten())?;
    if let Some(config) = profile
        .and_then(read)
        .and_then(|text| toml::from_str::<Config>(&text).ok())
    {
        let [w, h] = config.explicit_extent();
        if w > width || h > height {
            eprintln!("Ignoring login resolution: a fixed region needs at least {w}x{h}");
            let fallback = if saved.is_none() {
                (width, height)
            } else if nested {
                crate::host::login_mode().unwrap_or(crate::OUTPUT_SIZE)
            } else {
                crate::OUTPUT_SIZE
            };
            return (w <= 3840 && h <= 2160).then_some((fallback.0.max(w), fallback.1.max(h)));
        }
    }
    Some((width, height))
}

pub fn path() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")))
        .map(|p| p.join("picklede/config.toml"))
}

pub(crate) fn chord(mut parts: Vec<&str>) -> Result<String, String> {
    let sym = parts.pop().ok_or("missing key")?;
    let key = xkb::keysym_from_name(sym, xkb::KEYSYM_CASE_INSENSITIVE);
    if key.raw() == 0 {
        return Err(format!("unknown key {sym}"));
    }
    let mut mods = ModifiersState::default();
    for name in parts {
        let flag = match name {
            "Super" => &mut mods.logo,
            "Ctrl" => &mut mods.ctrl,
            "Shift" => &mut mods.shift,
            "Alt" => &mut mods.alt,
            _ => return Err(format!("unknown modifier {name}")),
        };
        if *flag {
            return Err(format!("duplicate modifier {name}"));
        }
        *flag = true;
    }
    Ok(binding(&mods, &xkb::keysym_get_name(key)))
}

pub fn binding(mods: &ModifiersState, key: &str) -> String {
    format!(
        "{}{}{}{}{}",
        if mods.logo { "Super+" } else { "" },
        if mods.ctrl { "Ctrl+" } else { "" },
        if mods.alt { "Alt+" } else { "" },
        if mods.shift { "Shift+" } else { "" },
        key.to_ascii_lowercase()
    )
}

pub fn argv(text: &str) -> Result<Vec<String>, String> {
    shlex::split(text)
        .filter(|args| args.first().is_some_and(|a| !a.is_empty()) && !text.contains('\0'))
        .ok_or_else(|| "expected an executable and valid quoted arguments".into())
}

fn valid(text: &str, regions: &BTreeMap<String, [i32; 4]>) -> Result<(), String> {
    let words: Vec<_> = text.split_whitespace().collect();
    match words.as_slice() {
        ["switch", "next" | "previous"] => {}
        ["share", "start" | "stop"] => {}
        ["lock", "workspace" | "output"] | ["unlock"] => {}
        ["lock", "region", name] => {
            if !regions.contains_key(*name) {
                return Err(format!("unknown region {name}"));
            }
        }
        ["launch", ..] => {
            let (params, exe) = text
                .split_once(" -- ")
                .ok_or("expected launch OPTIONS -- PROGRAM")?;
            let opts: Vec<_> = params.split_whitespace().skip(1).collect();
            if opts != ["inherit"] {
                crate::placement::Rule::launch(&opts)?.validate(regions)?;
            }
            argv(exe)?;
        }
        ["resize-mode" | "reload" | "disabled" | "lock-session" | "preferences" | "launcher"]
        | ["clipboard", "clear"] => {}
        ["workspace", n] | ["move", "workspace", n] => {
            number(n, 10)?;
        }
        ["focus", "window", id] => {
            id.parse::<std::num::NonZeroU64>()
                .map_err(|_| "invalid window ID")?;
        }
        ["focus" | "move" | "workspace", "output", n]
        | ["outputs", n]
        | ["outputs", n, "horizontal" | "vertical"] => {
            number(n, MAX_OUTPUTS)?;
        }
        ["exec", ..] => {
            argv(text.strip_prefix("exec").unwrap().trim_start())?;
        }
        _ => {
            space::parse(&words)?;
        }
    }
    Ok(())
}

impl Config {
    pub(crate) fn apply_app_workspaces(&mut self, entries: BTreeMap<String, serde_json::Value>) {
        let mut defaults = Vec::with_capacity(entries.len());
        for (app, value) in entries {
            let dest = workspace_defaults::AppRule::parse(&value).expect("validated destination");
            let mut rule = self
                .rules
                .iter()
                .find(|r| r.matches(&app))
                .cloned()
                .unwrap_or_default();
            if let Some(policy) = dest.focus_policy {
                rule.focus_policy = policy;
            }
            if dest.workspace.is_none() && dest.monitor.is_none() {
                // A focus-only override must preserve existing launch and child rules.
                rule.app_id = app;
                defaults.push(rule);
                continue;
            }
            rule.follow_on_launch = dest.follow_on_launch;
            if !rule.lock {
                rule.workspace = dest.workspace;
                if dest.monitor.is_some() {
                    rule.output = None;
                    rule.monitor = dest.monitor;
                }
                rule.lock = dest.lock;
                rule.track_children = Some(dest.children);
            } else {
                rule.track_children = Some(true);
            }
            rule.app_id = app;
            defaults.push(rule);
        }
        self.rules.splice(..0, defaults);
    }

    pub fn launcher(&self) -> Vec<String> {
        vec!["picklede-launcher".into(), "launch".into()]
    }

    fn explicit_extent(&self) -> [i32; 2] {
        self.regions
            .values()
            .fold([0, 0], |[w, h], &[x, y, width, height]| {
                [
                    w.max(x.saturating_add(width)),
                    h.max(y.saturating_add(height)),
                ]
            })
    }

    fn load(path: Option<&Path>, required: bool, reloading: bool) -> Result<Self, String> {
        let Some(path) = path else {
            return Ok(Self::default());
        };
        let read = |path: &Path| -> io::Result<String> {
            let mut text = String::new();
            // A FIFO can block the compositor before the descriptor type check.
            let file = fs::File::options()
                .read(true)
                .custom_flags(nix::libc::O_NONBLOCK | nix::libc::O_NOCTTY)
                .open(path)?;
            if !file.metadata()?.is_file() {
                return Err(io::Error::other("expected a regular file"));
            }
            file.take(65537).read_to_string(&mut text)?;
            if text.len() > 65536 {
                return Err(io::Error::other("config exceeds 64 KiB"));
            }
            Ok(text)
        };
        let mut config = match read(path) {
            Ok(text) => Self::parse(&text),
            Err(e) if !required && e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
        .map_err(|e| format!("{}: {e}", path.display()))?;
        config.notification_motion = true;
        let mut input_method = None;
        if let Some(file) = desktop_options() {
            let options = match read(&file) {
                Ok(text) => {
                    serde_json::from_str::<DesktopOptions>(&text).map_err(|e| e.to_string())
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(DesktopOptions::default()),
                Err(e) => Err(e.to_string()),
            };
            match options.and_then(DesktopOptions::validate) {
                Ok(mut opts) => {
                    config.startup = opts.has_startup();
                    config.apply_app_workspaces(opts.app_workspaces);
                    config.notification_motion = opts.notifications.motion;
                    config.software_renderer = opts.software_renderer;
                    config.gpu_recording = opts.gpu_recording
                        && env::var("PICKLEDE_SESSION").as_deref() == Ok("1")
                        && env::var_os("PICKLEDE_PREVIEW_DIR").is_none();
                    input_method = opts.input_method;
                    // Existing remaps predate Sway mode. Keep their original action identities.
                    config.sway_shortcuts = opts
                        .sway_shortcuts
                        .unwrap_or(config.sway_shortcuts && opts.keyboard_shortcuts.is_empty());
                    if config.sway_shortcuts {
                        crate::shortcuts::add_sway_bindings(&mut config);
                    }
                    crate::shortcuts::volume_step(
                        &mut config,
                        opts.panel.as_ref().map_or(5, |p| p.volume_step),
                    );
                    crate::shortcuts::respect_capture_remap(&mut config, &opts.keyboard_shortcuts);
                    match crate::shortcuts::prepare(&config, opts.keyboard_shortcuts) {
                        Ok(keys) => config.keymap = keys,
                        Err(e) if reloading => return Err(e),
                        Err(e) => eprintln!("Ignoring keyboard shortcuts: {e}"),
                    }
                    config.wayland_only = opts.wayland_only;
                    if reloading && let Some([width, height]) = opts.login_size {
                        let [w, h] = config.region_extent;
                        if w > width || h > height {
                            return Err(format!("a fixed region needs at least {w}x{h} pixels"));
                        }
                    }
                    config.effects = opts.effects;
                    config.gaming_mode = opts.gaming_mode;
                    config.title_bar = opts.title_bar;
                    config.login_size = opts.login_size;
                    config.clipboard_mib = opts.clipboard_mib;
                    config.clipboard_items = opts.clipboard_items;
                    config.clipboard_text_only = opts.clipboard_text_only;
                    if config
                        .plugins
                        .get("bar")
                        .is_some_and(|s| s == "picklede-panel")
                    {
                        config.hidden_modules = Some(opts.hidden_modules);
                        config.panel = Some(opts.panel.unwrap_or_default());
                    }
                    config.tab_height = opts.tab_height.or(config.tab_height);
                    if let Some(mode) = opts.default_layout {
                        config.default_layout = mode;
                    }
                    if let Some(name) = opts.theme {
                        let custom = opts.custom_themes.remove(&name);
                        config.apply_theme(name, custom)?;
                        if reloading && config.theme.is_none() {
                            return Err(format!("{}: unknown desktop theme", file.display()));
                        }
                    }
                    config.wallpaper = opts.wallpaper.map(|w| w.name(config.theme.as_ref()));
                }
                Err(e) if reloading => return Err(format!("{}: {e}", file.display())),
                Err(e) => eprintln!("Ignoring {}: {e}", file.display()),
            }
        }
        if config
            .plugins
            .get("input-method")
            .is_some_and(|s| s == "auto")
        {
            config.managed_input_method = true;
            config.plugins.remove("input-method");
            let selected = match input_method.as_deref() {
                Some("fcitx5") => true,
                Some("off") => false,
                _ => env::var_os("PICKLEDE_FCITX5").is_some(),
            };
            if selected
                && env::var("PICKLEDE_SESSION").as_deref() == Ok("1")
                && env::var_os("PICKLEDE_PREVIEW_DIR").is_none()
                && env::var_os("PICKLEDE_FCITX5_EXTERNAL").is_none()
            {
                config
                    .plugins
                    .insert("input-method".into(), "fcitx5 -D".into());
            }
        }
        if config
            .plugins
            .get("wallpaper")
            .is_some_and(|cmd| cmd == "picklede-preferences --wallpaper")
        {
            let name = config
                .wallpaper
                .unwrap_or_else(|| Wallpaper::Follow.name(config.theme.as_ref()));
            config.wallpaper = Some(name);
            config.plugins.remove("wallpaper");
        }
        Ok(config)
    }

    fn apply_theme(&mut self, name: String, custom: Option<[String; 4]>) -> Result<(), String> {
        let Some([base, text, accent, _]) = custom.or(built_in_themes()?.remove(&name)) else {
            eprintln!("Unknown desktop theme: {name}");
            return Ok(());
        };
        let rgb = |s: &str| {
            u32::from_str_radix(s, 16)
                .map(|v| {
                    let [_, r, g, b] = v.to_be_bytes();
                    [r, g, b]
                })
                .map_err(|e| e.to_string())
        };
        self.theme = Some(Theme {
            name,
            base: rgb(&base)?,
            text: rgb(&text)?,
            accent: rgb(&accent)?,
        });
        Ok(())
    }

    fn upgrade_login_rules(&mut self, text: &str) -> Result<(), String> {
        let profile: toml::Value = toml::from_str(text).map_err(|e| e.to_string())?;
        let old: toml::Value = toml::from_str(LOGIN_V5).map_err(|e| e.to_string())?;
        let current: Self =
            toml::from_str(include_str!("../session/config.toml")).map_err(|e| e.to_string())?;
        if profile.get("rules") == old.get("rules") && profile.get("plugins") == old.get("plugins")
        {
            self.rules = current.rules;
        } else {
            // Keep explicit placements, including wildcard rules and a deliberate floating task window.
            for rule in current.rules {
                if !self.rules.iter().any(|r| r.matches(&rule.app_id)) {
                    self.rules.push(rule);
                }
            }
        }
        Ok(())
    }

    fn parse(text: &str) -> Result<Self, String> {
        let mut config: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        // Keep previous login profiles usable without running their old shell components.
        let mut translated = false;
        for (name, old, new) in [
            ("bar", "waybar", "picklede-panel"),
            (
                "authentication",
                "polkit-mate-authentication-agent-1",
                "picklede-auth",
            ),
            (
                "authentication",
                "polkit-gnome-authentication-agent-1",
                "picklede-auth",
            ),
            ("notifications", "mako", "picklede-notifications"),
        ] {
            if let Some(command) = config.plugins.get_mut(name)
                && Path::new(&argv(command)?[0])
                    .file_name()
                    .is_some_and(|p| p == old)
            {
                *command = new.to_string();
                translated = true;
            }
        }
        if translated
            && config
                .plugins
                .get("settings")
                .is_some_and(|s| s == "picklede-settings")
        {
            config.upgrade_login_rules(text)?;
        }
        if config
            .plugins
            .get("rfkill")
            .is_some_and(|cmd| cmd == "/usr/libexec/gsd-rfkill")
        {
            config.plugins.remove("rfkill");
        }
        for action in config.bindings.values_mut() {
            if action == "exec fuzzel" {
                *action = "launcher".into();
            }
        }
        validate_tab_height(config.tab_height)?;
        config.region_extent = config.explicit_extent();
        if config.half_screen_regions {
            let (width, height) = crate::output_size();
            let middle = width / 2;
            if middle > 0 {
                // Explicit regions always win. Give an odd final pixel to the right half.
                config
                    .regions
                    .entry("left".into())
                    .or_insert([0, 0, middle, height]);
                config
                    .regions
                    .entry("right".into())
                    .or_insert([middle, 0, width - middle, height]);
            }
        }
        for (name, rect) in &config.regions {
            if name.is_empty() || name.contains(char::is_whitespace) {
                return Err("invalid region name".into());
            }
            crate::placement::region(*rect)?;
        }
        for rule in &config.rules {
            rule.validate(&config.regions)?;
        }
        for (key, cmd) in std::mem::take(&mut config.bindings) {
            let normalized = chord(key.split('+').collect())?;
            let cmd = cmd.trim().to_owned();
            valid(&cmd, &config.regions).map_err(|e| format!("binding {key}: {e}"))?;
            if config.bindings.insert(normalized, cmd).is_some() {
                return Err(format!("duplicate shortcut {key}"));
            }
        }
        if config.plugins.len() > 16 {
            return Err("at most 16 plugins".into());
        }
        for (name, cmd) in &config.plugins {
            argv(cmd).map_err(|e| format!("plugin {name}: {e}"))?;
        }
        Ok(config)
    }
}

pub struct Plugin {
    pub command: String,
    pub child: Child,
}

impl Drop for Plugin {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl ServerState {
    pub fn revoke_sharing(&mut self) {
        let was_enabled = self.access.enabled;
        self.access.stop();
        if was_enabled && let Some(previous) = self.plugins.remove("screencast") {
            // Closing the backend also removes its PipeWire nodes. Restart unprivileged.
            let command = previous.command.clone();
            drop(previous);
            match argv(&command).and_then(|args| self.launch(&args)) {
                Ok(child) => {
                    self.plugins
                        .insert("screencast".into(), Plugin { command, child });
                }
                Err(error) => eprintln!("screencast: {error}"),
            }
        }
    }

    pub fn launch(&self, args: &[String]) -> Result<Child, String> {
        self.launch_with_input(args, Stdio::null())
    }

    pub fn launch_with_input(&self, args: &[String], input: Stdio) -> Result<Child, String> {
        self.launch_with_io(args, input, Stdio::null())
    }

    pub(crate) fn launch_with_io(
        &self,
        args: &[String],
        input: Stdio,
        output: Stdio,
    ) -> Result<Child, String> {
        use nix::sys::signal::{SigSet, Signal};
        use std::os::unix::process::CommandExt;
        let name = self
            .socket_name
            .as_ref()
            .ok_or("server socket is not ready")?;
        let mut command = Command::new(&args[0]);
        // Clients can start nested compositors without repeating login actions.
        command.env_remove("PICKLEDE_AUTOSTART");
        command.env_remove("PICKLEDE_FIRST_LOGIN");
        command
            .env_remove("PICKLEDE_FCITX5")
            .env_remove("PICKLEDE_FCITX5_EXTERNAL");
        if self
            .config
            .plugins
            .get("input-method")
            .is_some_and(|s| s == "fcitx5 -D")
        {
            for (name, value) in [
                ("XMODIFIERS", "@im=fcitx"),
                ("QT_IM_MODULE", "fcitx"),
                ("SDL_IM_MODULE", "fcitx"),
            ] {
                if env::var_os(name).is_none() {
                    command.env(name, value);
                }
            }
        }
        command.env_remove("PICKLEDE_WALLPAPER");
        if args[0] == "picklede-settings"
            && let Some(name) = self.config.wallpaper
        {
            // The bridge applies GNOME settings before its first IPC snapshot arrives.
            command.env("PICKLEDE_WALLPAPER", name);
        }
        // A nested parent can belong to a different desktop. Its activation is single-use.
        command
            .env("XDG_SESSION_TYPE", "wayland")
            .env("XDG_CURRENT_DESKTOP", "PickleDE")
            .env("XDG_SESSION_DESKTOP", "PickleDE")
            .env("DESKTOP_SESSION", "PickleDE")
            .env_remove("XDG_ACTIVATION_TOKEN")
            .env_remove("DESKTOP_STARTUP_ID")
            .env_remove("XAUTHORITY")
            .env_remove("DISPLAY");
        command.env_remove("SWAYSOCK").env_remove("I3SOCK");
        if let Some(name) = &self.x11.display {
            command.env("DISPLAY", name);
        }
        let mut signals = SigSet::empty();
        for signal in [
            Signal::SIGINT,
            Signal::SIGTERM,
            Signal::SIGHUP,
            Signal::SIGCHLD,
        ] {
            signals.add(signal);
        }
        // Only the async-signal-safe mask operation runs between fork and exec.
        unsafe {
            command.pre_exec(move || signals.thread_unblock().map_err(io::Error::from));
        }
        command
            .process_group(0)
            .args(&args[1..])
            .env("WAYLAND_DISPLAY", name)
            .env_remove("WAYLAND_SOCKET")
            .stdin(input)
            .stdout(output)
            .spawn()
            .map_err(|e| format!("cannot launch {}: {e}", args[0]))
    }

    pub fn reap(&mut self) {
        self.reap_recorder();
        if let Some(child) = self.shell.locker.as_mut()
            && let Ok(Some(status)) = child.try_wait()
        {
            self.shell.locker_exited();
            if !status.success() {
                eprintln!("locker exited: {status}")
            }
        }
        self.children
            .retain_mut(|c| matches!(c.try_wait(), Ok(None)));
        if self
            .launcher_pid
            .is_some_and(|pid| !self.children.iter().any(|child| child.id() == pid))
        {
            self.launcher_pid = None;
        }
        self.prune_launches();
        let sharing = self.plugins.contains_key("screencast");
        self.plugins.retain(|name, p| match p.child.try_wait() {
            Ok(None) => true,
            Ok(Some(status)) => {
                eprintln!("plugin {name} exited: {status}");
                self.health.exited(name, &p.command, status);
                false
            }
            Err(e) => {
                eprintln!("plugin {name}: {e}");
                false
            }
        });
        if sharing && !self.plugins.contains_key("screencast") {
            self.access.stop();
        }
    }

    pub fn reload(&mut self, required: bool) -> Result<(), String> {
        let next = Config::load(
            self.config_path.as_deref(),
            required,
            self.x11.enabled.is_some(),
        )?;
        if self.x11.enabled.is_some() && self.config.xwayland != next.xwayland {
            return Err("changing xwayland requires a session restart".into());
        }
        // Preferences affect only the next login. Existing X11 clients keep their display.
        self.x11
            .enabled
            .get_or_insert(next.xwayland && !next.wayland_only);
        if self.config.theme != next.theme {
            self.config.theme = next.theme.clone();
            self.frame_damage = None;
            self.repaint = true;
        }
        if self.config.plugins.get("screencast") != next.plugins.get("screencast") {
            self.access.stop();
        }
        if self.config.wallpaper != next.wallpaper {
            self.frame_damage = None;
            self.repaint = true;
        }
        self.config.wallpaper = next.wallpaper;
        self.background.request(next.wallpaper);
        for name in self.config.plugins.keys() {
            if !next.plugins.contains_key(name) {
                self.health.clear(name);
            }
        }
        self.plugins
            .retain(|name, p| next.plugins.get(name) == Some(&p.command));
        for (name, cmd) in &next.plugins {
            if !self.plugins.contains_key(name) {
                let args = argv(cmd)?;
                self.health.clear(name);
                match self.launch(&args) {
                    Ok(child) => {
                        self.plugins.insert(
                            name.clone(),
                            Plugin {
                                command: cmd.clone(),
                                child,
                            },
                        );
                    }
                    Err(e) => {
                        self.health.launch_failed(name);
                        eprintln!("plugin {name}: {e}");
                    }
                }
            }
        }
        for space in &mut self.desktop.spaces {
            space.set_default_layout(next.default_layout);
            space.tab_height = next.tab_height;
            space.effects = next.effects;
            space.title_bar = next.title_bar;
            if self.config.title_bar.enabled()
                && !next.title_bar.enabled()
                && let Some(id) = space.maximized.take()
                && let Some(window) = self.x11.window(id)
            {
                let _ = window.set_maximized(false);
            }
        }
        if self.config.title_bar != next.title_bar {
            self.decorations.pressed = None;
            self.tab_labels.clear();
            self.frame_damage = None;
            self.repaint = true;
        }
        self.repaint |= self.config.tab_height != next.tab_height
            || self.config.effects != next.effects
            || self.config.gaming_mode != next.gaming_mode;
        self.clipboard.configure(
            next.clipboard_mib,
            next.clipboard_text_only,
            next.clipboard_items,
        );
        self.resize_mode = false;
        let recording_changed = self.config.gpu_recording != next.gpu_recording;
        let refresh_activation = self
            .config
            .rules
            .iter()
            .chain(&next.rules)
            .any(|rule| rule.focus_policy == FocusPolicy::KeepActive);
        self.config = next;
        if refresh_activation {
            let focus = self.keyboard.current_focus();
            self.activate_toplevel(focus.as_ref());
            self.x11.activate(
                focus.as_ref(),
                &mut self.urgent,
                &self.desktop,
                &self.config.rules,
                self.shell.locked,
            );
        }
        if recording_changed {
            self.set_recording(self.config.gpu_recording);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn login_shortcuts_keep_audio_steps_and_never_duplicate_sway_actions() {
        use crate::shortcuts::{add_sway_bindings, inventory, prepare, volume_step};
        for step in [1, 2, 5, 10] {
            let mut profile = super::Config::parse(include_str!("../session/config.toml")).unwrap();
            assert!(profile.sway_shortcuts);
            assert_eq!(profile.tab_height, Some(20));
            add_sway_bindings(&mut profile);
            volume_step(&mut profile, step);
            assert_eq!(profile.bindings["Super+return"], "exec picklede-terminal");
            assert_eq!(profile.bindings["Super+h"], "focus left");
            assert_eq!(profile.bindings["Super+Shift+l"], "move right");
            assert_eq!(profile.bindings["Ctrl+Shift+l"], "lock-session");
            let edits = [
                ("xf86audioraisevolume".into(), "F7".into()),
                ("xf86audiolowervolume".into(), "F8".into()),
                ("xf86audiomute".into(), "F9".into()),
                ("Super+r".into(), "F10".into()),
            ];
            profile.keymap = prepare(&profile, edits.into()).unwrap();
            let keys = &profile.keymap.dispatch;
            assert_eq!(
                keys["f7"],
                format!("exec wpctl set-volume -l 1 @DEFAULT_AUDIO_SINK@ {step}%+")
            );
            assert_eq!(
                keys["f8"],
                format!("exec wpctl set-volume @DEFAULT_AUDIO_SINK@ {step}%-")
            );
            assert_eq!(
                keys["f9"],
                "exec wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle"
            );
            assert_eq!(keys["f10"], "resize-mode");
            assert_eq!(keys["xf86audiomute"], "disabled");
            assert!(
                prepare(
                    &profile,
                    [("xf86audiomute".into(), "Super+h".into())].into()
                )
                .is_err()
            );
            let report: serde_json::Value =
                serde_json::from_str(&inventory(&profile, None)).unwrap();
            let mut seen = std::collections::BTreeSet::new();
            for item in report["actions"].as_array().unwrap() {
                assert!(seen.insert(item["key"].as_str().unwrap()), "{item}");
            }
        }
    }

    #[test]
    fn supplied_sway_and_audio_shortcuts_preserve_custom_commands() {
        let mut profile = super::Config::parse(
            "[bindings]\n'Super+h'='exec custom'\n'XF86AudioRaiseVolume'='exec mixer'",
        )
        .unwrap();
        crate::shortcuts::add_sway_bindings(&mut profile);
        crate::shortcuts::volume_step(&mut profile, 10);
        assert_eq!(profile.bindings["Super+h"], "exec custom");
        assert_eq!(profile.bindings["xf86audioraisevolume"], "exec mixer");
        for input in [
            r#"{"input_method":"shell"}"#,
            r#"{"panel":{"volume_step":3}}"#,
        ] {
            let options: super::DesktopOptions = serde_json::from_str(input).unwrap();
            assert!(options.validate().is_err());
        }
    }

    #[test]
    fn custom_theme_names_never_become_paths_and_invalid_colors_are_rejected() {
        let colors = ["173755", "deedaa", "ffdd00", "204466"].map(String::from);
        let mut options = DesktopOptions {
            custom_themes: [("海港 Blue".to_string(), colors.clone())].into(),
            ..Default::default()
        }
        .validate()
        .unwrap();
        let mut config = Config::default();
        config
            .apply_theme("海港 Blue".into(), Some(colors))
            .unwrap();
        let theme = config.theme.unwrap();
        assert_eq!(theme.base, [0x17, 0x37, 0x55]);
        assert_eq!(theme.accent, [0xff, 0xdd, 0]);
        assert_eq!(theme.name, "海港 Blue");
        options.custom_themes.get_mut("海港 Blue").unwrap()[0] = "0xxxxx".into();
        assert!(options.validate().is_err());
        for name in [
            "Midnight",
            "pApEr",
            "Profile default",
            "../hello",
            "",
            "name\n",
        ] {
            let invalid = DesktopOptions {
                custom_themes: [(name.to_string(), ["012345"; 4].map(String::from))].into(),
                ..Default::default()
            };
            assert!(invalid.validate().is_err());
        }
    }

    #[test]
    fn monitor_choices_keep_the_order_and_reject_commands_or_duplicates() {
        for invalid in [
            r#"{"monitors":["weather","weather"]}"#,
            r#"{"monitors":["volume-toggle"]}"#,
            r#"{"monitors":["cpu; echo injected"]}"#,
            r#"{"monitors":null}"#,
            r#"{"positions":{"modules-left":["clock"],"modules-right":["clock"]}}"#,
            r#"{"positions":{"modules-right":["custom/untrusted"]}}"#,
            r#"{"positions":{"bottom":["tray"]}}"#,
            r#"{"monitor_style":"unknown"}"#,
        ] {
            let text = format!(r#"{{"panel":{invalid}}}"#);
            let result = serde_json::from_str::<DesktopOptions>(&text)
                .map_err(|e| e.to_string())
                .and_then(DesktopOptions::validate);
            assert!(result.is_err(), "{text}");
        }
        let text = r#"{"panel":{"monitors":["volume","cpu","network"],"monitor_style":"compact"}}"#;
        let opts = serde_json::from_str::<DesktopOptions>(text)
            .unwrap()
            .validate()
            .unwrap();
        let panel = opts.panel.unwrap();
        assert_eq!(panel.monitors, ["volume", "cpu", "network"]);
        assert_eq!(panel.monitor_style, "compact");
    }

    #[test]
    fn title_bar_modes_round_trip_and_keep_legacy_desktops_plain() {
        use crate::titlebar::Mode;
        let defaults: DesktopOptions = serde_json::from_str("{}").unwrap();
        assert_eq!(defaults.title_bar, Mode::Standard);
        for (name, expected) in [
            ("standard", Mode::Standard),
            ("compact", Mode::Compact),
            ("thin_3d", Mode::Thin3d),
        ] {
            let options = serde_json::from_value::<DesktopOptions>(
                serde_json::json!({"title_bar": name, "tab_height": 42}),
            )
            .unwrap()
            .validate()
            .unwrap();
            assert_eq!(options.title_bar, expected);
            assert_eq!(serde_json::to_value(options.title_bar).unwrap(), name);
            assert_eq!(options.tab_height, Some(42));
        }
        for value in ["null", "true", "2", "[]", r#""thin""#] {
            let json = format!(r#"{{"title_bar":{value}}}"#);
            assert!(serde_json::from_str::<DesktopOptions>(&json).is_err());
        }
    }

    #[test]
    fn border_styles_keep_legacy_widths_and_remember_disabled_sizes() {
        for (value, style, width) in [
            (r#"{}"#, BorderStyle::None, 0),
            (r#"{"border":0}"#, BorderStyle::None, 0),
            (r#"{"border":6}"#, BorderStyle::Focused, 6),
            (
                r#"{"border_style":"none","border":6}"#,
                BorderStyle::None,
                0,
            ),
            (r#"{"border_style":"focused"}"#, BorderStyle::Focused, 1),
            (r#"{"border_style":"all","border":0}"#, BorderStyle::All, 1),
            (
                r#"{"border_style":"thin_3d","border":3}"#,
                BorderStyle::Thin3d,
                3,
            ),
        ] {
            let effects: Effects = serde_json::from_str(value).unwrap();
            assert_eq!(effects.style(), style);
            assert_eq!(effects.border_width(), width);
            let encoded = serde_json::to_value(effects).unwrap();
            assert_eq!(
                encoded.get("border_style").is_some(),
                value.contains("border_style")
            );
            assert_eq!(serde_json::from_value::<Effects>(encoded).unwrap(), effects);
        }
    }

    #[test]
    fn desktop_effects_require_bounded_sizes_and_boolean_switches() {
        for (value, valid) in [
            (r#"{}"#, true),
            (
                r#"{"border":6,"inner_gap":48,"outer_gap":48,"animation":"reveal","duration_ms":80,"smart_gaps":true}"#,
                true,
            ),
            (r#"{"border":7}"#, false),
            (r#"{"border_style":"none","border":7}"#, false),
            (r#"{"border_style":"all","border":2}"#, true),
            (
                r#"{"border_style":"thin_3d","inner_gap":9,"outer_gap":12}"#,
                true,
            ),
            (r#"{"border_style":"other"}"#, false),
            (r#"{"border_style":true}"#, false),
            (r#"{"border_style":null}"#, false),
            (r#"{"inner_gap":49}"#, false),
            (r#"{"outer_gap":-1}"#, false),
            (r#"{"animation":"slide_up","duration_ms":180}"#, true),
            (r#"{"animation":1}"#, false),
            (r#"{"animation":"unknown"}"#, false),
            (r#"{"duration_ms":0}"#, false),
            (r#"{"duration_ms":121}"#, false),
            (r#"{"smart_gaps":null}"#, false),
            (r#"{"blur":true}"#, false),
        ] {
            let text = format!(r#"{{"effects":{value}}}"#);
            let result = serde_json::from_str::<DesktopOptions>(&text)
                .map_err(|e| e.to_string())
                .and_then(DesktopOptions::validate);
            assert_eq!(result.is_ok(), valid, "{text}");
        }
    }

    #[test]
    fn login_resolution_limits_and_fixed_region_bounds() {
        for (value, valid) in [
            ("[800,600]", true),
            ("[3840,2160]", true),
            ("[1366,768]", true),
            ("[1001,653]", true),
            ("null", true),
            ("[799,1080]", false),
            ("[1024,599]", false),
            ("[3841,1080]", false),
            ("[1280,2161]", false),
            ("[true,800]", false),
            ("[800]", false),
            ("[1280,720,4]", false),
            ("\"1920x1080\"", false),
        ] {
            let text = format!(r#"{{"login_size":{value}}}"#);
            let result = serde_json::from_str::<DesktopOptions>(&text)
                .map_err(|e| e.to_string())
                .and_then(DesktopOptions::validate);
            assert_eq!(result.is_ok(), valid, "{text}");
        }
        let config =
            Config::parse("half_screen_regions=true\n[regions]\nfixed=[200,10,800,600]").unwrap();
        assert_eq!(config.region_extent, [1000, 610]);
        assert_eq!(config.regions["right"], [640, 0, 640, 720]);
    }

    #[test]
    fn clipboard_preferences_reject_invalid_limits_and_format_flags() {
        for bad in ["-1", "17", "1.5", "true", "\"3\"", "null"] {
            let text = format!(r#"{{"clipboard_mib":{bad}}}"#);
            assert!(
                serde_json::from_str::<DesktopOptions>(&text)
                    .map_err(|e| e.to_string())
                    .and_then(DesktopOptions::validate)
                    .is_err(),
                "{text}"
            );
        }
        assert!(serde_json::from_str::<DesktopOptions>(r#"{"clipboard_text_only":1}"#).is_err());
        assert!(Config::parse("[bindings]\n\"Super+Shift+c\"=\"clipboard clear\"").is_ok());
    }

    #[test]
    fn login_only_needs_a_helper_for_requested_applications() {
        for (options, launch) in [
            (r#"{"theme":"Cinder","applets":[]}"#, false),
            (r#"{"applets":["network"]}"#, true),
            (r#"{"applications":["example.desktop"]}"#, true),
            (r#"{"applet_apps":["org.example.Sync.desktop"]}"#, true),
        ] {
            let parsed: DesktopOptions = serde_json::from_str(options).unwrap();
            assert_eq!(parsed.validate().unwrap().has_startup(), launch);
        }
        for invalid in ["../bad.desktop", ".desktop", "sh", "demo\n.desktop"] {
            let opts = DesktopOptions {
                applet_apps: vec![invalid.into()],
                ..Default::default()
            };
            assert!(opts.validate().is_err());
        }
    }

    #[test]
    fn native_panel_tuning_is_bounded() {
        assert_eq!(PanelOptions::default().style, "studio");
        for style in ["studio", "compact", "classic"] {
            DesktopOptions {
                panel: Some(PanelOptions {
                    style: style.into(),
                    ..Default::default()
                }),
                ..Default::default()
            }
            .validate()
            .unwrap();
        }
        assert_eq!(PanelOptions::default().tooltip_delay, 200);
        for tooltip_delay in [0, 100, 200, 400, 700] {
            DesktopOptions {
                panel: Some(PanelOptions {
                    tooltip_delay,
                    ..Default::default()
                }),
                ..Default::default()
            }
            .validate()
            .unwrap();
        }
        for invalid in [
            r#"{"height":19}"#,
            r#"{"style":"Studio"}"#,
            r#"{"style":"unknown"}"#,
            r#"{"font_size":29}"#,
            r#"{"icon_size":9}"#,
            r#"{"tray_spacing":25}"#,
            r#"{"tooltip_delay":201}"#,
            r#"{"tooltip_delay":"off"}"#,
            r#"{"icons":"icon;"}"#,
            r#"{"shortcuts":"other"}"#,
            r#"{"cpu":1}"#,
            r#"{"memory":"true"}"#,
            r#"{"disk":null}"#,
            r#"{"launcher_icon":"unknown"}"#,
            r#"{"theme":"../bad"}"#,
            r#"{"border":"custom"}"#,
            r#"{"border_width":0}"#,
            r#"{"radius":25}"#,
            r#"{"height":true}"#,
            r#"{"css":"bad"}"#,
        ] {
            let parsed =
                serde_json::from_str::<DesktopOptions>(&format!(r#"{{"panel":{invalid}}}"#));
            assert!(
                parsed
                    .map_err(|e| e.to_string())
                    .and_then(DesktopOptions::validate)
                    .is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn older_profiles_use_native_services_without_generated_files() {
        let profile = Config::parse("[bindings]\n'Super+d'='exec fuzzel'\n[plugins]\nbar='/usr/bin/waybar -c /custom/panel.json'\nnotifications='mako -c /tmp/foo'").unwrap();
        assert_eq!(profile.plugins["bar"], "picklede-panel");
        assert_eq!(profile.plugins["notifications"], "picklede-notifications");
        assert_eq!(profile.bindings["Super+d"], "launcher");
        assert!(profile.rules.is_empty());
        let custom = Config::parse("[plugins]\nbar='user-panel'").unwrap();
        assert_eq!(custom.plugins["bar"], "user-panel");
    }

    #[test]
    fn copied_v5_login_gets_native_window_rules() {
        // Exercise a copied login with the legacy rules and the current shortcuts.
        let current = include_str!("../session/config.toml");
        let header = current.split_once("[[rules]]").unwrap().0;
        let bindings = current
            .split_once("[bindings]")
            .unwrap()
            .1
            .split_once("[plugins]")
            .unwrap()
            .0;
        let copied = format!("{header}{LOGIN_V5}\n[bindings]{bindings}");
        let profile = Config::parse(&copied).unwrap();
        assert_eq!(profile.rules.len(), 4);
        let calc = profile
            .rules
            .iter()
            .find(|r| r.matches("mate-calc"))
            .unwrap();
        assert!(calc.floating);
        assert_eq!(calc.floating_size, Some([840, 490]));
        for (app, size) in [
            ("Welcome", [800, 560]),
            ("Launcher", [660, 470]),
            ("Authentication", [480, 360]),
        ] {
            let app = format!("org.picklede.{app}");
            let rule = profile.rules.iter().find(|r| r.matches(&app)).unwrap();
            assert!(rule.floating);
            assert_eq!(rule.floating_size, Some(size));
        }
        assert!(
            !profile
                .rules
                .iter()
                .any(|r| r.matches("org.picklede.TaskManager"))
        );
        assert_eq!(profile.bindings["Super+Ctrl+space"], "preferences");
        assert_eq!(profile.plugins["authentication"], "picklede-auth");
        assert_eq!(profile.plugins["bar"], "picklede-panel");
        assert!(!profile.plugins.contains_key("rfkill"));
    }

    #[test]
    fn v5_login_preserves_explicit_rules_and_custom_services() {
        let custom = LOGIN_V5.replace("1040, 680", "930, 560");
        let profile = Config::parse(&format!(
            "{custom}
            [[rules]]
            app_id='org.picklede.Preferences'
            workspace=3
            [[rules]]
            app_id='org.picklede.Launch*'
            floating=false"
        ))
        .unwrap();
        assert_eq!(profile.rules.len(), 6);
        assert_eq!(profile.rules[0].floating_size, Some([930, 560]));
        assert_eq!(profile.rules[2].workspace, Some(3));
        assert!(!profile.rules[2].floating);
        assert!(!profile.rules[3].floating);
        assert_eq!(profile.rules[4].app_id, "org.picklede.Authentication");
        assert_eq!(profile.rules[5].app_id, "mate-calc");
        let tiled = Config::parse(&format!(
            "{custom}\n[[rules]]\napp_id='mate-calc'\nfloating=false"
        ))
        .unwrap();
        let calculators: Vec<_> = tiled
            .rules
            .iter()
            .filter(|r| r.matches("mate-calc"))
            .collect();
        assert_eq!(calculators.len(), 1);
        assert!(!calculators[0].floating);
        let customized = LOGIN_V5.replace("/usr/libexec/gsd-rfkill", "custom-radio");
        let profile = Config::parse(&customized).unwrap();
        assert_eq!(profile.plugins["rfkill"], "custom-radio");
        assert_eq!(profile.rules[0].app_id, "org.picklede.TaskManager");
        assert!(profile.rules[0].floating);
        // A native profile can omit any of the packaged rules.
        let minimal =
            Config::parse("[plugins]\nsettings='picklede-settings'\nbar='picklede-panel'").unwrap();
        assert!(minimal.rules.is_empty());
    }

    #[test]
    fn settings_and_tasks_use_layout_and_explicit_sizes_work() {
        let config = Config::parse(include_str!("../session/config.toml")).unwrap();
        assert!(
            !config
                .rules
                .iter()
                .any(|r| r.matches("org.picklede.Preferences") && r.floating)
        );
        assert!(
            !config
                .rules
                .iter()
                .any(|r| r.matches("org.picklede.TaskManager") && r.floating)
        );
        let custom = Config::parse(
            "[[rules]]\napp_id='org.picklede.Preferences'\nfloating=true\nfloating_size=[980,680]",
        )
        .unwrap();
        let size = custom.rules[0].floating_size.unwrap();
        assert_eq!(size, [980, 680]);
        for (area, expected) in [
            ((1920, 1050), (470, 215, 980, 680)),
            ((1280, 690), (150, 50, 980, 650)),
            ((360, 400), (0, 30, 360, 400)),
        ] {
            let mut space = space::Space::default();
            let area = crate::tree::Rect::new((0, 30).into(), area.into());
            space.insert(7);
            space.float_centered(7, area, size);
            let rect = space.scene(area).windows[0].1;
            assert_eq!((rect.loc.x, rect.loc.y, rect.size.w, rect.size.h), expected);
        }
        for spec in [
            "floating_size=[900,650]",
            "floating=true\nfloating_size=[0,650]",
            "floating=true\nfloating_size=[700,9000]",
        ] {
            assert!(Config::parse(&format!("[[rules]]\napp_id='test'\n{spec}")).is_err());
        }
    }

    #[test]
    fn packaged_config_contains_valid_shortcuts_and_services() {
        let config = super::Config::parse(include_str!("../session/config.toml")).unwrap();
        assert!(config.xwayland);
        assert_eq!(config.default_layout, crate::tree::Mode::Tabbed);
        assert_eq!(config.tab_height, Some(20));
        assert_eq!(
            config.bindings["xf86calculator"],
            "exec picklede-tools calculator"
        );
        assert_eq!(config.regions["left"], [0, 0, 640, 720]);
        assert_eq!(config.regions["right"], [640, 0, 640, 720]);
        assert!(super::Config::parse("tab_height=49").is_err());
        assert!(config.focus_on_map);
        for name in [
            "notifications",
            "bar",
            "authentication",
            "settings",
            "screencast",
        ] {
            assert!(config.plugins.contains_key(name));
        }
        assert_eq!(config.plugins["notifications"], "picklede-notifications");
        assert_eq!(config.plugins["bar"], "picklede-panel");
        assert_eq!(config.launcher(), ["picklede-launcher", "launch"]);
    }

    use super::*;
    use smithay::{
        backend::input::KeyState, input::keyboard::Keycode, reexports::wayland_server::Display,
    };
    #[test]
    fn missing_shortcut_regions_reject_reload_before_replacing_plugins() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        state.config_path = Some(path.clone());
        state.socket_name = Some("picklede-private-invalid".into());
        fs::write(
            &path,
            r#"
[regions]
notes = [30, 40, 400, 300]
[bindings]
a = "lock region notes"
b = "launch region=notes lock -- /usr/bin/true"
c = "launch inherit -- /usr/bin/true"
[plugins]
listener = "/bin/sleep 30"
"#,
        )
        .unwrap();
        state.command("reload").unwrap();
        let pid = state.plugins["listener"].child.id();
        let snapshot: serde_json::Value = serde_json::from_str(&state.snapshot()).unwrap();
        assert_eq!(
            snapshot["regions"],
            serde_json::json!({"notes":[30,40,400,300]})
        );
        for cmd in ["lock region notes", "launch region=notes -- /usr/bin/true"] {
            fs::write(&path, format!("[bindings]\na = '{cmd}'")).unwrap();
            let error = state.command("reload").unwrap_err();
            assert!(error.contains("binding a"), "{error}");
            assert_eq!(state.config.regions["notes"], [30, 40, 400, 300]);
            assert_eq!(state.config.bindings["a"], "lock region notes");
            assert_eq!(state.plugins["listener"].child.id(), pid);
        }
    }

    #[test]
    fn config_reload_keeps_last_valid_bindings_and_handles_failing_plugins() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        state.config_path = Some(path.clone());
        state.socket_name = Some("picklede-private-invalid".into());
        state.reload(false).unwrap();
        let press = |state: &mut ServerState| {
            for down in [true, false] {
                state.keyboard_key(
                    Keycode::from(38u32),
                    if down {
                        KeyState::Pressed
                    } else {
                        KeyState::Released
                    },
                    0,
                );
            }
        };
        fs::write(
            &path,
            r#"
[bindings]
a = "workspace 4"
"Super+b" = "exec /usr/bin/true"
[plugins]
absent = "/definitely/missing/picklede-test"
early = "/usr/bin/false"
"#,
        )
        .unwrap();
        state.command("reload").unwrap();
        press(&mut state);
        assert_eq!(state.desktop.active, 3);
        assert_eq!(state.plugins.len(), 1);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !state.plugins.is_empty() {
            assert!(std::time::Instant::now() < deadline);
            state.reap();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for bad in [
            "[bindings",
            "[bindings]\na='workspace 0'",
            "[bindings]\na='bogus'",
            "[bindings]\na='exec'",
            "unknown=true",
        ] {
            fs::write(&path, bad).unwrap();
            let err = state.command("reload").unwrap_err();
            assert!(err.contains("config.toml"), "{err}");
            state.command("workspace 1").unwrap();
            press(&mut state);
            assert_eq!(state.desktop.active, 3);
        }
        fs::write(&path, "[bindings]\na='workspace 3'").unwrap();
        state.command("reload").unwrap();
        press(&mut state);
        assert_eq!(state.desktop.active, 2);
        assert_eq!(
            argv("example 'two words'").unwrap(),
            ["example", "two words"]
        );
    }
}

#[test]
fn history_counts_are_strict_and_bounded() {
    for (name, max) in [("clipboard_items", 256), ("pic_undo", 1024)] {
        for value in [
            "0",
            "-1",
            "null",
            "true",
            "1.5",
            "\"2\"",
            "1",
            &max.to_string(),
            &(max + 1).to_string(),
        ] {
            let raw = format!(r#"{{"{name}":{value}}}"#);
            let valid = serde_json::from_str::<DesktopOptions>(&raw)
                .is_ok_and(|opts| opts.validate().is_ok());
            assert_eq!(valid, value == "1" || value == max.to_string(), "{raw}");
        }
    }
}

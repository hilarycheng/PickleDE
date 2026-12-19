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
    pub wallpaper: Option<&'static str>,
    #[serde(skip)]
    pub startup: bool,
    #[serde(skip)]
    pub wayland_only: bool,
    #[serde(skip)]
    pub login_size: Option<[i32; 2]>,
    #[serde(skip)]
    pub region_extent: [i32; 2],
    #[serde(skip)]
    pub clipboard_mib: Option<u8>,
    #[serde(skip)]
    pub clipboard_text_only: bool,
    pub default_layout: crate::tree::Mode,
    pub tab_height: Option<i32>,
    pub focus_on_map: bool,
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
    wayland_only: bool,
    login_size: Option<[i32; 2]>,
    #[serde(deserialize_with = "clipboard_limit")]
    clipboard_mib: Option<u8>,
    clipboard_text_only: bool,
    default_layout: Option<crate::tree::Mode>,
    tab_height: Option<i32>,
    theme: Option<String>,
    wallpaper: Option<Wallpaper>,
    custom_themes: BTreeMap<String, [String; 4]>,
    appearance_slot: u8,
    #[serde(rename = "gtk_follow")]
    _gtk_follow: bool,
    panel: Option<PanelOptions>,
    hidden_modules: BTreeSet<String>,
    applets: Vec<String>,
    applet_apps: Vec<String>,
    applications: Vec<String>,
}

// Only an absent limit uses the default. Reject an explicit null like the GTK editor.
fn clipboard_limit<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<u8>, D::Error> {
    u8::deserialize(value).map(Some)
}

const PANEL_MODULES: [&str; 5] = ["clock", "tray", "network", "bluetooth", "pulseaudio"];

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Wallpaper {
    Follow,
    Solid,
    Daybreak,
    Nightfall,
}

impl Wallpaper {
    fn name(&self, theme: Option<&Theme>) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Daybreak => "daybreak",
            Self::Nightfall => "nightfall",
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

#[derive(Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct PanelOptions {
    height: u8,
    font_size: u8,
    icon_size: u8,
    tray_spacing: u8,
    icons: String,
    shortcuts: String,
    cpu: bool,
    memory: bool,
    disk: bool,
    launcher_icon: String,
    theme: String,
    border: String,
    border_width: u8,
    radius: u8,
}

impl Default for PanelOptions {
    fn default() -> Self {
        Self {
            height: 30,
            font_size: 13,
            icon_size: 16,
            tray_spacing: 7,
            icons: "text".into(),
            shortcuts: "off".into(),
            cpu: false,
            memory: false,
            disk: false,
            launcher_icon: "grid".into(),
            theme: String::new(),
            border: "none".into(),
            border_width: 1,
            radius: 0,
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
            && (!(20..=80).contains(&panel.height)
                || !(9..=28).contains(&panel.font_size)
                || !(10..=48).contains(&panel.icon_size)
                || panel.tray_spacing > 24
                || !(1..=6).contains(&panel.border_width)
                || panel.radius > 24
                || !matches!(panel.icons.as_str(), "text" | "both" | "icons")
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
            return Err("invalid Waybar preferences".into());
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
    fuzzel: PathBuf,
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
pub fn login_size(profile: Option<&Path>) -> Option<(i32, i32)> {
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
    let options = serde_json::from_str::<DesktopOptions>(&read(&desktop_options()?)?).ok()?;
    let [width, height] = options.validate().ok()?.login_size?;
    if let Some(config) = profile
        .and_then(read)
        .and_then(|text| toml::from_str::<Config>(&text).ok())
    {
        let [w, h] = config.explicit_extent();
        if w > width || h > height {
            eprintln!("Ignoring login resolution: a fixed region needs at least {w}x{h}");
            return (w <= 3840 && h <= 2160)
                .then_some((crate::OUTPUT_SIZE.0.max(w), crate::OUTPUT_SIZE.1.max(h)));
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
        ["reload" | "disabled" | "lock-session" | "preferences" | "launcher"]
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
    pub fn launcher(&self) -> Vec<String> {
        // Follow the same precedence as picklede-tools, including a customized terminal.
        let ini = self
            .theme
            .as_ref()
            .map(|theme| theme.fuzzel.clone())
            .filter(|file| file.is_file())
            .or_else(|| {
                path()
                    .map(|p| p.with_file_name("fuzzel.ini"))
                    .filter(|file| file.is_file())
            })
            .unwrap_or_else(|| PathBuf::from("/usr/share/picklede/fuzzel.ini"));
        let Some(path) = ini.to_str() else {
            return vec!["picklede-tools".into(), "launch".into()];
        };
        vec![
            "fuzzel".into(),
            format!("--config={path}"),
            "--launch-prefix=picklede --ctl exec".into(),
        ]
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
                    config.wayland_only = opts.wayland_only;
                    if reloading && let Some([width, height]) = opts.login_size {
                        let [w, h] = config.region_extent;
                        if w > width || h > height {
                            return Err(format!("a fixed region needs at least {w}x{h} pixels"));
                        }
                    }
                    config.login_size = opts.login_size;
                    config.clipboard_mib = opts.clipboard_mib;
                    config.clipboard_text_only = opts.clipboard_text_only;
                    config.apply_panel(
                        opts.hidden_modules,
                        &file,
                        opts.panel.map(|p| (p, opts.appearance_slot)),
                        reloading,
                    )?;
                    config.tab_height = opts.tab_height.or(config.tab_height);
                    if let Some(mode) = opts.default_layout {
                        config.default_layout = mode;
                    }
                    if let Some(name) = opts.theme {
                        let custom = opts.custom_themes.remove(&name);
                        config.apply_theme(name, &file, custom, opts.appearance_slot)?;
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

    fn apply_panel(
        &mut self,
        hidden: BTreeSet<String>,
        file: &Path,
        tuning: Option<(PanelOptions, u8)>,
        reloading: bool,
    ) -> Result<(), String> {
        let Some(bar) = self.plugins.get_mut("bar") else {
            return Ok(());
        };
        let mut args = argv(bar)?;
        let Some(i) = args
            .windows(2)
            .position(|v| v[0] == "-c" || v[0] == "--config")
        else {
            return Ok(());
        };
        let source = if env::var_os("PICKLEDE_PREVIEW_DIR").is_some() {
            file.with_file_name("waybar.json")
        } else {
            PathBuf::from("/usr/share/picklede/waybar.json")
        };
        if Path::new(&args[0])
            .file_name()
            .is_none_or(|n| n != "waybar")
            || Path::new(&args[i + 1]) != source
        {
            return Ok(());
        }
        // Only the supplied Waybar profile can be replaced by a generated copy.
        self.hidden_modules = Some(BTreeSet::new());
        if let Some(style) = args
            .windows(2)
            .position(|v| v[0] == "-s" || v[0] == "--style")
            && Path::new(&args[style + 1]) == source.with_file_name("style.css")
        {
            self.panel = Some(PanelOptions::default());
            if let Some((options, slot)) = tuning
                && options != PanelOptions::default()
            {
                let dir = file
                    .with_file_name("generated")
                    .join(format!("appearance-{slot}"));
                let profile = dir.join("waybar.json");
                let css = dir.join("panel.css");
                if profile.is_file() && css.is_file() {
                    args[i + 1] = profile.to_string_lossy().into_owned();
                    args[style + 1] = css.to_string_lossy().into_owned();
                    *bar = shlex::try_join(args.iter().map(String::as_str))
                        .map_err(|e| e.to_string())?;
                    self.hidden_modules = Some(hidden);
                    self.panel = Some(options);
                    return Ok(());
                } else if reloading {
                    return Err(format!(
                        "{}: generated Waybar files are missing",
                        file.display()
                    ));
                }
            }
        }
        if hidden.is_empty() {
            return Ok(());
        }
        let suffix = hidden
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("-");
        let generated = file
            .with_file_name("generated")
            .join(format!("waybar-{suffix}.json"));
        if generated.is_file() {
            args[i + 1] = generated.to_string_lossy().into_owned();
            *bar = shlex::try_join(args.iter().map(String::as_str)).map_err(|e| e.to_string())?;
            self.hidden_modules = Some(hidden);
        }
        Ok(())
    }

    fn apply_theme(
        &mut self,
        name: String,
        file: &Path,
        custom: Option<[String; 4]>,
        slot: u8,
    ) -> Result<(), String> {
        let generated = file.with_file_name("generated");
        let (dir, [base, text, accent, _]) = if let Some(colors) = custom {
            // Never use a user-supplied theme name as a path.
            (generated.join(format!("appearance-{slot}")), colors)
        } else if let Some(colors) = built_in_themes()?.remove(&name) {
            (generated.join(&name), colors)
        } else {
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
            fuzzel: dir.join("fuzzel.ini"),
        });
        if let Some(bar) = self.plugins.get_mut("bar") {
            let mut args = argv(bar)?;
            let css = dir.join("style.css");
            if Path::new(&args[0])
                .file_name()
                .is_some_and(|n| n == "waybar")
                && css.is_file()
                && let Some(pair) = args
                    .windows(2)
                    .position(|v| v[0] == "-s" || v[0] == "--style")
                && (Path::new(&args[pair + 1]) == file.with_file_name("style.css")
                    || args[pair + 1] == "/usr/share/picklede/style.css")
            {
                args[pair + 1] = css.to_string_lossy().into_owned();
                *bar =
                    shlex::try_join(args.iter().map(String::as_str)).map_err(|e| e.to_string())?;
            }
        }
        if let Some(notifications) = self.plugins.get_mut("notifications")
            && matches!(
                notifications.as_str(),
                "mako --background-color '#122330' --text-color '#ffffff' --border-color '#65cabe'"
                    | "mako --background-color '#1c1a19' --text-color '#f6f1e9' --border-color '#e6b786'"
            )
        {
            *notifications = format!(
                "mako --background-color '#{base}' --text-color '#{text}' --border-color '#{accent}'"
            );
        }
        Ok(())
    }

    fn parse(text: &str) -> Result<Self, String> {
        let mut config: Self = toml::from_str(text).map_err(|e| e.to_string())?;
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
        use nix::sys::signal::{SigSet, Signal};
        use std::os::unix::process::CommandExt;
        let name = self
            .socket_name
            .as_ref()
            .ok_or("server socket is not ready")?;
        let mut command = Command::new(&args[0]);
        // Clients can start nested compositors without repeating login actions.
        command.env_remove("PICKLEDE_AUTOSTART");
        command.env_remove("PICKLEDE_WALLPAPER");
        if args[0] == "picklede-settings"
            && let Some(name) = self.config.wallpaper
        {
            // The bridge applies GNOME settings before its first IPC snapshot arrives.
            command.env("PICKLEDE_WALLPAPER", name);
        }
        command.env_remove("PICKLEDE_FUZZEL_CONFIG");
        if let Some(theme) = &self.config.theme {
            command.env("PICKLEDE_FUZZEL_CONFIG", &theme.fuzzel);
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
        // The login session needs its dedicated host for settings and logout.
        if env::var("PICKLEDE_SESSION").as_deref() != Ok("1") {
            command.env_remove("SWAYSOCK").env_remove("I3SOCK");
        }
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
            .stdout(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot launch {}: {e}", args[0]))
    }

    pub fn reap(&mut self) {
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
        self.prune_launches();
        let sharing = self.plugins.contains_key("screencast");
        self.plugins.retain(|name, p| match p.child.try_wait() {
            Ok(None) => true,
            Ok(Some(status)) => {
                eprintln!("plugin {name} exited: {status}");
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
        if self.config.login_size.is_some() && next.login_size.is_none() {
            let [w, h] = next.region_extent;
            if w > crate::OUTPUT_SIZE.0 || h > crate::OUTPUT_SIZE.1 {
                return Err(format!("a fixed region needs at least {w}x{h} pixels"));
            }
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
        self.plugins
            .retain(|name, p| next.plugins.get(name) == Some(&p.command));
        for (name, cmd) in &next.plugins {
            if !self.plugins.contains_key(name) {
                match self.launch(&argv(cmd)?) {
                    Ok(child) => {
                        self.plugins.insert(
                            name.clone(),
                            Plugin {
                                command: cmd.clone(),
                                child,
                            },
                        );
                    }
                    Err(e) => eprintln!("plugin {name}: {e}"),
                }
            }
        }
        for space in &mut self.desktop.spaces {
            space.set_default_layout(next.default_layout);
            space.tab_height = next.tab_height;
        }
        self.repaint |= self.config.tab_height != next.tab_height;
        self.clipboard
            .set_policy(next.clipboard_mib, next.clipboard_text_only);
        self.config = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn custom_theme_names_never_become_paths_and_invalid_colors_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("desktop.json");
        let colors = ["173755", "deedaa", "ffdd00", "204466"].map(String::from);
        let mut options = DesktopOptions {
            custom_themes: [("海港 Blue".to_string(), colors.clone())].into(),
            ..Default::default()
        }
        .validate()
        .unwrap();
        let mut config = Config::default();
        config
            .apply_theme("海港 Blue".into(), &file, Some(colors), 1)
            .unwrap();
        let theme = config.theme.unwrap();
        assert_eq!(theme.base, [0x17, 0x37, 0x55]);
        assert_eq!(theme.accent, [0xff, 0xdd, 0]);
        assert_eq!(
            theme.fuzzel,
            dir.path().join("generated/appearance-1/fuzzel.ini")
        );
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
    fn panel_tuning_is_bounded_and_only_uses_staged_files() {
        for invalid in [
            r#"{"height":19}"#,
            r#"{"font_size":29}"#,
            r#"{"icon_size":9}"#,
            r#"{"tray_spacing":25}"#,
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
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("desktop.json");
        let profile = include_str!("../session/config.toml");
        let mut config = Config::parse(profile).unwrap();
        let options = || {
            Some((
                PanelOptions {
                    height: 42,
                    theme: "Orchid".into(),
                    ..Default::default()
                },
                1,
            ))
        };
        assert!(
            config
                .apply_panel(BTreeSet::new(), &file, options(), true)
                .is_err()
        );
        let generated = root.path().join("generated/appearance-1");
        fs::create_dir_all(&generated).unwrap();
        fs::write(generated.join("waybar.json"), "{}").unwrap();
        fs::write(generated.join("panel.css"), "").unwrap();
        let hidden = BTreeSet::from(["tray".to_owned()]);
        config
            .apply_panel(hidden.clone(), &file, options(), true)
            .unwrap();
        assert_eq!(config.hidden_modules, Some(hidden));
        assert_eq!(config.panel.as_ref().unwrap().height, 42);
        fs::create_dir(root.path().join("generated/Paper")).unwrap();
        fs::write(root.path().join("generated/Paper/style.css"), "").unwrap();
        config
            .apply_theme("Paper".to_string(), &file, None, 0)
            .unwrap();
        let command = argv(&config.plugins["bar"]).unwrap();
        assert_eq!(Path::new(&command[2]), generated.join("waybar.json"));
        assert_eq!(Path::new(&command[4]), generated.join("panel.css"));
        let mut custom =
            Config::parse(&profile.replace("/usr/share/picklede/style.css", "/custom/style.css"))
                .unwrap();
        custom
            .apply_panel(BTreeSet::new(), &file, options(), true)
            .unwrap();
        custom
            .apply_theme("Paper".to_string(), &file, None, 0)
            .unwrap();
        assert!(custom.panel.is_none());
        assert!(custom.plugins["bar"].ends_with("/custom/style.css"));
    }

    #[test]
    fn panel_preferences_leave_custom_waybar_profiles_untouched() {
        let root = tempfile::tempdir().unwrap();
        let generated = root.path().join("generated");
        std::fs::create_dir(&generated).unwrap();
        std::fs::write(generated.join("waybar-clock.json"), "{}").unwrap();
        let mut config =
            super::Config::parse("[plugins]\nbar='waybar -c /custom/panel.json'").unwrap();
        config
            .apply_panel(
                ["clock".to_string()].into(),
                &root.path().join("desktop.json"),
                Some((PanelOptions::default(), 1)),
                true,
            )
            .unwrap();
        assert!(config.hidden_modules.is_none());
        assert_eq!(config.plugins["bar"], "waybar -c /custom/panel.json");
    }

    #[test]
    fn settings_float_at_a_bounded_size_on_the_current_workspace() {
        let config = Config::parse(include_str!("../session/config.toml")).unwrap();
        let rule = config
            .rules
            .iter()
            .find(|r| r.matches("org.picklede.Preferences"))
            .unwrap();
        assert!(rule.floating);
        let size = rule.floating_size.unwrap();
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
        assert_eq!(config.tab_height, Some(28));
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
        assert!(
            super::argv(&config.plugins["notifications"])
                .unwrap()
                .contains(&"#e6b786".to_string())
        );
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

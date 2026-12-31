//! Accept only the documented login entry and the two local Mesa profiles.
//! Each accepted token also has the same meaning if greetd joins argv through sh.
use super::config;
use std::{collections::BTreeMap, fs, os::unix::fs::MetadataExt, path::Path};
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub id: String,
    pub name: String,
    pub cmd: Vec<String>,
}

fn executable(path: &str) -> bool {
    let path = Path::new(path);
    path.is_absolute()
        && path.ancestors().skip(1).all(|p| config::owned(p, 0, true))
        && config::owned(path, 0, false)
        && path.metadata().is_ok_and(|m| m.mode() & 0o111 != 0)
}

pub fn parse(id: &str, text: &str, check: impl Fn(&str) -> bool) -> Option<Session> {
    let mut fields = BTreeMap::new();
    let mut section = false;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            if section || line != "[Desktop Entry]" {
                return None;
            }
            section = true;
            continue;
        }
        let (k, v) = line.split_once('=')?;
        if !section || fields.insert(k, v).is_some() {
            return None;
        }
    }
    let name = *fields.get("Name")?;
    if !matches!(fields.get("Type"), Some(&"Application"))
        || ["Hidden", "NoDisplay", "Terminal"]
            .iter()
            .any(|k| fields.get(k).is_some_and(|x| *x != "false"))
        || name.is_empty()
        || name.chars().count() > 60
        || name.chars().any(char::is_control)
    {
        return None;
    }
    let cmd: Vec<_> = fields.get("Exec")?.split_ascii_whitespace().collect();
    if cmd.len() > 40
        || cmd.iter().any(|s| {
            !s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_./-:=".contains(&b))
        })
    {
        return None;
    }
    let mut args = &cmd[..];
    if args.first() == Some(&"/usr/bin/env") {
        if !check("/usr/bin/env") {
            return None;
        }
        args = &args[1..];
        while let ["-u", key, rest @ ..] = args {
            if !matches!(
                *key,
                "VK_LOADER_DRIVERS_DISABLE"
                    | "VK_LOADER_DRIVERS_SELECT"
                    | "VK_ICD_FILENAMES"
                    | "VK_ADD_DRIVER_FILES"
            ) {
                return None;
            }
            args = rest;
        }
        while let Some((k, v)) = args.first()?.split_once('=') {
            match k {
                "WLR_RENDERER" if v == "gles2" => (),
                "__GLX_VENDOR_LIBRARY_NAME" if v == "mesa" => (),
                "LIBVA_DRIVER_NAME" if v == "radeonsi" => (),
                "LD_LIBRARY_PATH"
                | "LIBGL_DRIVERS_PATH"
                | "GBM_BACKENDS_PATH"
                | "__EGL_VENDOR_LIBRARY_FILENAMES"
                | "VK_DRIVER_FILES"
                | "LIBVA_DRIVERS_PATH"
                    if v.split(':')
                        .all(|s| s.starts_with("/opt/") && !s.contains("..")) =>
                {
                    ()
                }
                _ => return None,
            }
            args = &args[1..];
        }
    }
    match (id, args) {
        (
            "PickleDE.desktop",
            [
                "/opt/PickleDE/bin/picklede-session" | "/usr/libexec/picklede/bin/picklede-session",
                "--login",
            ],
        )
        | ("mesa-unified.desktop", ["/usr/local/bin/mesa-unified-session"])
        | ("sway-new-mesa.desktop", ["/opt/sway-1.10.1/bin/sway", "-Dlegacy-wl-drm"]) => (),
        _ => return None,
    }
    if !check(args[0]) || !check(fields.get("TryExec")?) {
        return None;
    }
    Some(Session {
        id: id.into(),
        name: name.into(),
        cmd: cmd.into_iter().map(String::from).collect(),
    })
}

pub fn list(fixture: Option<&Path>) -> Vec<Session> {
    let dir = fixture
        .map(|r| r.join("sessions"))
        .unwrap_or_else(|| "/usr/share/wayland-sessions".into());
    let uid = if fixture.is_some() {
        unsafe { libc::getuid() }
    } else {
        0
    };
    let read = |dir: &Path, id: &str| {
        if !config::owned(dir, uid, true)
            || (fixture.is_none() && !dir.ancestors().all(|d| config::owned(d, 0, true)))
        {
            return None;
        }
        let file = dir.join(id);
        if !config::owned(&file, uid, false) || file.metadata().ok()?.len() > 16384 {
            return None;
        }
        parse(id, &fs::read_to_string(&file).ok()?, |s| {
            fixture.is_some() || executable(s)
        })
    };
    [
        "PickleDE.desktop",
        "mesa-unified.desktop",
        "sway-new-mesa.desktop",
    ]
    .iter()
    .filter_map(|id| {
        read(&dir, id).or_else(|| {
            if *id != "PickleDE.desktop" {
                return None;
            }
            let bundled = fixture
                .map(|r| r.join("bundled"))
                .unwrap_or_else(|| "/usr/share/picklede/wayland-sessions".into());
            read(&bundled, id)
        })
    })
    .collect()
}

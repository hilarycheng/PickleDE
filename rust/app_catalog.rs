// Shared desktop metadata only. Commands are resolved from the desktop ID at activation.
use gio::prelude::*;
use std::{env, path::PathBuf};

pub const MAX_BYTES: usize = 2 * 1024 * 1024;
pub type Record = [String; 4];

pub fn endpoint() -> Option<PathBuf> {
    let dir = PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?);
    let display = env::var("WAYLAND_DISPLAY").ok()?;
    (dir.is_absolute() && !display.is_empty() && !display.contains('/'))
        .then(|| dir.join(format!("{display}.apps")))
}

fn context() -> Vec<String> {
    [
        "LANG",
        "LC_ALL",
        "LC_MESSAGES",
        "LANGUAGE",
        "XDG_CURRENT_DESKTOP",
        "XDG_DATA_HOME",
        "XDG_DATA_DIRS",
    ]
    .iter()
    .map(|key| env::var(key).unwrap_or_default())
    .collect()
}

pub fn scan() -> Vec<Record> {
    let mut records: Vec<_> = gio::AppInfo::all()
        .into_iter()
        .filter(|app| app.should_show())
        .filter_map(|app| {
            let id = app.id()?.to_string();
            let name = app.display_name().to_string();
            let detail = app
                .description()
                .map(|v| v.to_string())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| id.trim_end_matches(".desktop").to_owned());
            let mut keywords = String::new();
            if let Some(desktop) = app.downcast_ref::<gio::DesktopAppInfo>() {
                for term in desktop
                    .keywords()
                    .into_iter()
                    .chain(desktop.locale_string("GenericName"))
                {
                    keywords.push(' ');
                    keywords.push_str(&term);
                }
            }
            Some([id, name, detail, keywords])
        })
        .collect();
    records.sort_by_cached_key(|item| item[1].to_lowercase());
    records
}

#[allow(dead_code)]
pub fn encode(items: &[Record]) -> Option<Vec<u8>> {
    // Enforce the cap while serializing. Never serve a partial catalog.
    let mut buf = vec![0; MAX_BYTES];
    let mut out = &mut buf[..];
    serde_json::to_writer(&mut out, &(context(), items)).ok()?;
    let used = MAX_BYTES - out.len();
    buf.truncate(used);
    buf.shrink_to_fit();
    Some(buf)
}

#[allow(dead_code)]
pub fn decode(bytes: &[u8]) -> Option<Vec<Record>> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let (env, records): (Vec<String>, Vec<Record>) = serde_json::from_slice(bytes).ok()?;
    (env == context()).then_some(records)
}

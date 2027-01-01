//! Only public appearance and explicit seat defaults may cross the login boundary.
use serde_json::{Value, json};
use std::{fs, io::Read, os::unix::fs::MetadataExt, path::Path};
pub const PATH: &str = "/etc/picklede/login.json";
pub const WALLS: [&str; 9] = [
    "solid",
    "nightfall",
    "daybreak",
    "starlight",
    "milkyway",
    "aurora",
    "moonlight",
    "chillhills",
    "oceanbreeze",
];
pub const CLOCKS: [&str; 5] = ["follow", "long", "date", "short", "off"];
pub const MODES: [&str; 5] = ["fill", "fit", "center", "stretch", "span"];

pub fn defaults() -> Value {
    let catalog: Value =
        serde_json::from_str(include_str!("../../../session/themes.json")).unwrap();
    json!({"greeting":"Welcome","clock":"follow","panel":"long","session":"PickleDE.desktop",
    "account":"","colors":catalog["Cinder"],"wallpaper":"solid","placement":"fill","scale":100,
    "radio":false,"station":0,"volume":100,"owner":0,"motion":true})
}
pub fn user(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
pub fn accounts() -> Vec<String> {
    let mut names = Vec::new();
    for line in fs::read_to_string("/etc/passwd")
        .unwrap_or_default()
        .lines()
    {
        let parts: Vec<_> = line.split(':').collect();
        if let [name, _, uid, _, _, _, shell] = parts.as_slice()
            && user(name)
            && uid
                .parse::<u32>()
                .is_ok_and(|id| (1000..65534).contains(&id))
            && !shell.ends_with("/nologin")
            && !shell.ends_with("/false")
        {
            names.push(name.to_string());
        }
    }
    names.sort();
    names.dedup();
    names
}

pub fn valid(v: &Value) -> bool {
    let d = defaults();
    let s = |key: &str| v[key].as_str().unwrap_or_default();
    v.as_object().is_some_and(|o| {
        o.len() == d.as_object().unwrap().len() + usize::from(o.contains_key("visible_users"))
            && o.iter().all(|(k, x)| {
                if k == "visible_users" {
                    return x.as_array().is_some_and(|names| {
                        names.len() <= 64
                            && names.iter().all(|n| {
                                n.as_str().is_some_and(|name| user(name) && name != "root")
                            })
                    });
                }
                d.get(k).is_some_and(|a| {
                    a.is_string() && x.is_string()
                        || a.is_boolean() && x.is_boolean()
                        || a.is_u64() && x.is_u64()
                        || a.is_array() && x.is_array()
                })
            })
    }) && s("greeting").chars().count() <= 80
        && !s("greeting")
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        && CLOCKS.contains(&s("clock"))
        && CLOCKS[1..4].contains(&s("panel"))
        && WALLS.contains(&s("wallpaper"))
        && MODES.contains(&s("placement"))
        && s("session").strip_suffix(".desktop").is_some_and(user)
        && (s("account").is_empty() || user(s("account")))
        && v["colors"].as_array().is_some_and(|a| {
            a.len() == 4
                && a.iter().all(|x| {
                    x.as_str()
                        .is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                })
        })
        && matches!(v["scale"].as_u64(), Some(100 | 125 | 150 | 200))
        && v["volume"].as_u64().is_some_and(|n| n <= 100)
        && v["station"].as_u64().is_some_and(|n| n < 11)
        && v["owner"]
            .as_u64()
            .is_some_and(|n| n < u32::MAX as u64 && (v["radio"] == false || n >= 1000))
}

pub fn owned(path: &Path, uid: u32, dir: bool) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| {
        m.uid() == uid && m.mode() & 0o022 == 0 && if dir { m.is_dir() } else { m.is_file() }
    })
}
pub fn read(path: &Path, uid: u32) -> Option<Value> {
    if !owned(path.parent()?, uid, true) || !owned(path, uid, false) {
        return None;
    }
    let mut buf = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(8193)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() > 8192 {
        return None;
    }
    let v = serde_json::from_slice(&buf).ok()?;
    valid(&v).then_some(v)
}
pub fn load() -> Value {
    read(Path::new(PATH), 0).unwrap_or_else(defaults)
}
pub fn rgb(v: &Value, i: usize) -> [u8; 3] {
    let s = v["colors"][i].as_str().unwrap();
    [0, 2, 4].map(|n| u8::from_str_radix(&s[n..n + 2], 16).unwrap())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot() {
        let mut v = defaults();
        assert!(valid(&v));
        v["greeting"] = json!("香港".repeat(40));
        assert!(valid(&v));
        for (key, value) in [
            ("greeting", json!("a".repeat(81))),
            ("clock", json!("bogus")),
            ("volume", json!(101)),
            ("station", json!(11)),
            ("radio", json!(true)),
            ("wallpaper", json!("/home/user/private")),
            ("cmd", json!("exit")),
        ] {
            let mut bad = v.clone();
            bad[key] = value;
            assert!(!valid(&bad));
        }
        assert!(read(Path::new("/missing/login.json"), 0).is_none());
    }
}

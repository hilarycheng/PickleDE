use super::*;
use serde_json::Value;
use shared::Record;
use std::{io::Read, os::unix::net::UnixStream, time::Duration};

const MAX_RECENT: usize = 64;

fn recent_path() -> std::path::PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| glib::home_dir().join(".local/state"))
        .join("picklede/launcher-mru.json")
}

fn recent() -> Vec<String> {
    use std::os::unix::fs::OpenOptionsExt;
    let read = || {
        let f = std::fs::File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(recent_path())
            .ok()?;
        if !f.metadata().ok()?.is_file() {
            return None;
        }
        let ids: Vec<String> = serde_json::from_reader(f.take(65536)).ok()?;
        (ids.len() <= MAX_RECENT).then_some(ids)
    };
    read().unwrap_or_default()
}

pub(super) fn promote(ids: &mut Vec<String>, id: &str) {
    ids.retain(|s| s != id);
    ids.insert(0, id.to_owned());
    ids.truncate(MAX_RECENT);
}

pub(super) fn remember(id: &str) {
    use std::os::unix::fs::DirBuilderExt;
    let mut ids = recent();
    promote(&mut ids, id);
    let path = recent_path();
    if std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path.parent().unwrap())
        .is_err()
    {
        return;
    }
    if let Ok(data) = serde_json::to_vec(&ids)
        && data.len() <= 65536
    {
        let _ = gio::File::for_path(path).replace_contents(
            &data,
            None,
            false,
            gio::FileCreateFlags::PRIVATE | gio::FileCreateFlags::REPLACE_DESTINATION,
            gio::Cancellable::NONE,
        );
    }
}

fn snapshot() -> Option<Vec<Record>> {
    let socket = UnixStream::connect(shared::endpoint()?).ok()?;
    socket
        .set_read_timeout(Some(Duration::from_millis(40)))
        .ok()?;
    let mut bytes = Vec::new();
    socket
        .take(shared::MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    shared::decode(&bytes)
}

pub struct Catalog {
    pub(super) items: Vec<Record>,
    matches: Option<Vec<usize>>,
    descriptions: bool,
    keywords: bool,
}

impl Catalog {
    pub fn load() -> Self {
        let options: Value = read_config("desktop.json")
            .and_then(|data| serde_json::from_str(&data).ok())
            .unwrap_or_default();
        Self::new(snapshot().unwrap_or_else(shared::scan), &options, &recent())
    }

    pub(super) fn new(mut items: Vec<Record>, options: &Value, recent: &[String]) -> Self {
        let hidden = options["search_hidden"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<std::collections::HashSet<_>>();
        items.retain(|row| !hidden.contains(row[0].as_str()));
        if !recent.is_empty() {
            let order = recent
                .iter()
                .enumerate()
                .map(|(n, id)| (id, n))
                .collect::<std::collections::HashMap<_, _>>();
            items.sort_by_key(|row| order.get(&row[0]).copied().unwrap_or(usize::MAX));
        }
        Self {
            items,
            matches: None,
            descriptions: options["search_descriptions"] != false,
            keywords: options["search_keywords"] != false,
        }
    }

    pub fn len(&self) -> usize {
        self.matches.as_ref().map_or(self.items.len(), Vec::len)
    }

    pub fn rows(&self, start: usize, count: usize) -> impl Iterator<Item = &Record> {
        (start..start.saturating_add(count).min(self.len()))
            .map(|i| &self.items[self.matches.as_ref().map_or(i, |v| v[i])])
    }

    pub fn filter(&mut self, query: &str, mut score: impl FnMut(&str, &str, &str) -> Option<u8>) {
        if query.trim().is_empty() {
            self.matches = None;
            return;
        }
        let mut matches = Vec::new();
        for (i, [id, label, detail, keywords]) in self.items.iter().enumerate() {
            let mut search = format!("{label} {id}");
            if self.descriptions {
                search.push(' ');
                search.push_str(detail);
            }
            if self.keywords {
                search.push(' ');
                search.push_str(keywords);
            }
            if let Some(rank) = score(label, &search.to_lowercase(), query) {
                matches.push((rank, i));
            }
        }
        matches.sort_by_key(|m| m.0);
        self.matches = Some(matches.into_iter().map(|(_, i)| i).collect());
    }
}

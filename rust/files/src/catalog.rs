//! A directory snapshot for one pane. No background crawler or persistent file index.
use gtk::{gio, glib, prelude::*};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    rc::Rc,
};

pub const LOW: glib::Priority = glib::Priority::LOW;
const FIELDS: &str = "standard::name,standard::display-name,standard::type,standard::size,standard::is-hidden,standard::is-symlink,time::modified,unix::inode,unix::device,time::changed,time::changed-nsec";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sort {
    #[default]
    Name,
    Size,
    Type,
    Modified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct View {
    pub icons: bool,
    pub size: i32,
    pub hidden: bool,
    pub sort: Sort,
    pub reverse: bool,
}
impl Default for View {
    fn default() -> Self {
        Self {
            icons: false,
            size: 64,
            hidden: false,
            sort: Sort::Name,
            reverse: false,
        }
    }
}

#[derive(Default)]
pub struct Preferences(VecDeque<(String, View)>);

impl Preferences {
    pub fn load(file: &Path) -> io::Result<Self> {
        let input = match File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(file)
        {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        if !input.metadata()?.is_file() {
            return Err(io::Error::other("Not a preferences file"));
        }
        let mut bytes = Vec::new();
        input.take(65537).read_to_end(&mut bytes)?;
        if bytes.len() > 65536 {
            return Err(io::Error::other("Folder views exceed 64 KiB"));
        }
        let mut views: VecDeque<(String, View)> = serde_json::from_slice(&bytes)?;
        views.truncate(128);
        views.retain(|(folder, v)| folder.starts_with("file:///") && (32..=144).contains(&v.size));
        Ok(Self(views))
    }

    pub fn get(&self, folder: &gio::File) -> View {
        let uri = folder.uri();
        self.0
            .iter()
            .find_map(|(key, v)| (key == uri.as_str()).then_some(*v))
            .unwrap_or_default()
    }

    pub fn save(file: &Path, folder: &gio::File, view: View) -> io::Result<Self> {
        // Only explicitly changed local folders are remembered. Do not record network locations.
        let mut views = Self::load(file)?;
        let uri = folder.uri().to_string();
        if !folder.is_native() || uri.len() > 4096 {
            return Ok(views);
        }
        views.0.retain(|(k, _)| *k != uri);
        if view != View::default() {
            views.0.push_front((uri, view));
        }
        views.0.truncate(128);
        while serde_json::to_vec(&views.0)?.len() > 65536 {
            views.0.pop_back();
        }
        let dir = file
            .parent()
            .ok_or_else(|| io::Error::other("No preferences folder"))?;
        fs::create_dir_all(dir)?;
        let output = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&output, &views.0)?;
        output.persist(file)?;
        Ok(views)
    }
}

pub struct Entry {
    pub file: gio::File,
    pub name: String,
    key: String,
    pub folder: bool,
    pub link: bool,
    pub hidden: bool,
    pub regular: bool,
    pub bytes: u64,
    pub modified: u64,
    pub id: Option<crate::local::Identity>,
}

impl Entry {
    pub fn unchanged(&self, other: &Self) -> bool {
        self.id.is_some()
            && self.id == other.id
            && self.name == other.name
            && self.bytes == other.bytes
            && self.modified == other.modified
            && self.folder == other.folder
            && self.regular == other.regular
            && self.link == other.link
            && self.file.equal(&other.file)
    }

    pub fn kind(&self) -> &str {
        if self.link {
            return "Link";
        }
        if self.folder {
            return "Folder";
        }
        if !self.regular {
            return "Special";
        }
        self.key
            .rsplit_once('.')
            .filter(|(base, ext)| !base.is_empty() && !ext.is_empty() && ext.len() < 12)
            .map(|(_, ext)| ext)
            .unwrap_or("File")
    }
    pub fn icon(&self) -> &'static str {
        if self.folder {
            return "folder";
        }
        if self.link {
            return "emblem-symbolic-link";
        }
        match self.kind() {
            "zip" | "tar" | "gz" | "7z" | "bz2" | "rar" | "xz" => "package-x-generic",
            "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "svg" => "image-x-generic",
            "mp3" | "flac" | "ogg" | "wav" => "audio-x-generic",
            "mp4" | "mkv" | "webm" | "avi" => "video-x-generic",
            "pdf" => "application-pdf",
            "txt" | "md" | "log" | "csv" => "text-x-generic",
            _ => "text-x-generic-symbolic",
        }
    }
    pub fn size(&self) -> String {
        if self.folder || !self.regular {
            String::new()
        } else {
            glib::format_size(self.bytes).to_string()
        }
    }
    pub fn date(&self) -> String {
        i64::try_from(self.modified)
            .ok()
            .filter(|n| *n > 0)
            .and_then(|s| glib::DateTime::from_unix_local(s).ok())
            .and_then(|t| t.format("%Y-%m-%d  %H:%M").ok())
            .map(|v| v.to_string())
            .unwrap_or_default()
    }
}

// Dropping the future cancels GIO's pending read. Each batch yields to input and painting.
pub async fn scan(folder: gio::File) -> Result<Vec<Rc<Entry>>, String> {
    let problem = |e: glib::Error| e.message().to_owned();
    let source = folder
        .enumerate_children_future(FIELDS, gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS, LOW)
        .await
        .map_err(problem)?;
    let mut rows = Vec::new();
    let mut budget = 32usize << 20;
    loop {
        let batch = source.next_files_future(256, LOW).await.map_err(problem)?;
        if batch.is_empty() {
            break;
        }
        for info in batch {
            let file = source.child(&info);
            let name = info.display_name().replace(char::is_control, "�");
            let key = name.to_lowercase();
            let cost = name.len() + key.len() + file.uri().len() + std::mem::size_of::<Entry>();
            budget = budget
                .checked_sub(cost)
                .ok_or("This folder exceeds the 32 MiB listing budget.")?;
            if rows.len() == 100_000 {
                return Err("This folder has over 100,000 entries.".into());
            }
            rows.push(Rc::new(Entry {
                file,
                name,
                key,
                folder: info.file_type() == gio::FileType::Directory,
                regular: info.file_type() == gio::FileType::Regular,
                link: info.is_symlink(),
                hidden: info.is_hidden(),
                bytes: info.size().max(0) as u64,
                modified: info.attribute_uint64("time::modified"),
                id: crate::local::Identity::from_info(&info),
            }));
        }
    }
    source.close_future(LOW).await.map_err(problem)?;
    Ok(rows)
}

pub fn displayed(rows: &[Rc<Entry>], view: View, search: &str) -> Vec<Rc<Entry>> {
    let query = search.to_lowercase();
    let mut items: Vec<_> = rows
        .iter()
        .filter(|r| (view.hidden || !r.hidden) && r.key.contains(&query))
        .cloned()
        .collect();
    items.sort_unstable_by(|a, b| {
        let cmp = match view.sort {
            Sort::Size => a.bytes.cmp(&b.bytes),
            Sort::Type => a.kind().cmp(b.kind()),
            Sort::Modified => a.modified.cmp(&b.modified),
            Sort::Name => std::cmp::Ordering::Equal,
        }
        .then_with(|| picklede_pic::filename_order(&a.key, &b.key))
        .then_with(|| a.name.cmp(&b.name));
        b.folder
            .cmp(&a.folder)
            .then(if view.reverse { cmp.reverse() } else { cmp })
    });
    items
}

pub fn trash() -> gio::File {
    if gio::Vfs::default()
        .supported_uri_schemes()
        .iter()
        .any(|s| s == "trash")
    {
        gio::File::for_uri("trash:///")
    } else {
        gio::File::for_path(glib::user_data_dir().join("Trash/files"))
    }
}

pub fn label(dir: &gio::File) -> String {
    if dir.equal(&trash()) {
        return "Trash".into();
    }
    if dir.equal(&gio::File::for_path(glib::home_dir())) {
        return "Home".into();
    }
    dir.basename()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty() && s != "/")
        .unwrap_or_else(|| {
            if dir.is_native() {
                "File System".into()
            } else {
                dir.parse_name().to_string()
            }
        })
}

pub fn location(base: &gio::File, input: &str) -> Result<gio::File, String> {
    if input.is_empty() || input.len() > 8192 || input.chars().any(char::is_control) {
        return Err("Enter a folder path or supported URI.".into());
    }
    if input == "trash:///" {
        return Ok(trash());
    }
    if let Some((scheme, rest)) = input.split_once("://") {
        let host = rest.split('/').next().unwrap_or("");
        if !matches!(scheme, "file" | "sftp" | "smb" | "trash")
            || (matches!(scheme, "sftp" | "smb") && host.is_empty())
            || host.contains('@')
            || (input.contains(['?', '#']) && scheme != "file")
            || (scheme == "file" && !host.is_empty() && host != "localhost")
        {
            return Err(
                "Enter a local path, smb://server/share or sftp://server without credentials."
                    .into(),
            );
        }
        if matches!(scheme, "sftp" | "smb")
            && !gio::Vfs::default()
                .supported_uri_schemes()
                .iter()
                .any(|s| s == scheme)
        {
            return Err(format!(
                "No {scheme} service. Install the GVfs backends or open a local mount."
            ));
        }
        return Ok(gio::File::for_uri(input));
    }
    if input == "~" {
        return Ok(gio::File::for_path(glib::home_dir()));
    }
    if let Some(rest) = input.strip_prefix("~/") {
        return Ok(gio::File::for_path(glib::home_dir().join(rest)));
    }
    if Path::new(input).is_absolute() {
        return Ok(gio::File::for_path(input));
    }
    Ok(base.resolve_relative_path(input))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_search_sort_and_hidden_state_use_the_same_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("Z Folder")).unwrap();
        for (name, value) in [
            ("B.txt", "B"),
            ("a.txt", "longer"),
            (".hidden.txt", "file"),
            ("圖.png", "png"),
            ("圖10.png", "png"),
            ("圖2.png", "png"),
        ] {
            fs::write(dir.path().join(name), value).unwrap();
        }
        let rows = glib::MainContext::new()
            .block_on(scan(gio::File::for_path(dir.path())))
            .unwrap();
        let view = View::default();
        let shown = displayed(&rows, view, "");
        assert_eq!(
            shown.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            [
                "Z Folder",
                "a.txt",
                "B.txt",
                "圖.png",
                "圖2.png",
                "圖10.png"
            ]
        );
        assert_eq!(displayed(&rows, view, "TXT").len(), 2);
        assert_eq!(
            displayed(
                &rows,
                View {
                    hidden: true,
                    ..view
                },
                ".txt"
            )
            .len(),
            3
        );
        assert_eq!(
            displayed(
                &rows,
                View {
                    sort: Sort::Size,
                    ..view
                },
                "txt"
            )[0]
            .name,
            "B.txt"
        );
    }

    #[test]
    fn changed_folder_views_round_trip_without_including_unvisited_folders() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("picklede/files.json");
        let dir = gio::File::for_path(home.path().join("Folder with spaces"));
        let view = View {
            icons: true,
            size: 96,
            ..View::default()
        };
        Preferences::save(&file, &dir, view).unwrap();
        let views = Preferences::load(&file).unwrap();
        assert_eq!(views.get(&dir), view);
        assert_eq!(views.get(&dir.parent().unwrap()), View::default());
        assert!(
            Preferences::save(&file, &dir, View::default())
                .unwrap()
                .0
                .is_empty()
        );
        fs::write(&file, "bad").unwrap();
        assert!(Preferences::save(&file, &dir, view).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "bad");
    }
}

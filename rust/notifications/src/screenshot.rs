//! Saved screenshot actions use only the local capture directory and fixed handlers.
use crate::{WeakApp, queue::Data};
use gio::prelude::*;
use std::{
    fs::File,
    io::{Read, Seek},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub type Saved = (String, u64, u64, u64, i64, i64);
const SAVED_LIMIT: usize = 64;

fn directory() -> PathBuf {
    glib::home_dir().join("Pictures/Screenshots")
}

fn valid_name(name: &str) -> bool {
    // Notification hints are untrusted. Never accept an arbitrary URI or launch command.
    let Some(id) = name
        .strip_prefix("PickleDE-")
        .and_then(|n| n.strip_suffix(".png"))
    else {
        return false;
    };
    let parts = id.as_bytes();
    parts.len() == 22
        && parts[8] == b'-'
        && parts[15] == b'-'
        && parts[..8]
            .iter()
            .chain(&parts[9..15])
            .all(u8::is_ascii_digit)
        && parts[16..].iter().all(u8::is_ascii_alphanumeric)
}

pub fn valid_path(path: &Path, name: &str) -> bool {
    valid_name(name) && path == directory().join(name)
}

// The UI only receives an identity and a filename, never an arbitrary path.
fn identity(name: &str, metadata: &std::fs::Metadata) -> Saved {
    (
        name.to_owned(),
        metadata.dev(),
        metadata.ino(),
        metadata.len(),
        metadata.mtime(),
        metadata.mtime_nsec(),
    )
}

fn safe_directory(dir: &Path) -> bool {
    dir.parent()
        .is_some_and(|parent| std::fs::symlink_metadata(parent).is_ok_and(|meta| meta.is_dir()))
        && std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir())
}

fn capture(dir: &Path, name: &str) -> Option<(File, Saved)> {
    if !valid_name(name) || !safe_directory(dir) {
        return None;
    }
    let path = dir.join(name);
    let mut file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() <= 8 || meta.len() > 16 << 20 {
        return None;
    }
    let mut magic = [0; 8];
    if file.read_exact(&mut magic).is_err() || magic != *b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let id = identity(name, &meta);
    let current = std::fs::symlink_metadata(&path).ok()?;
    (current.is_file() && identity(name, &current) == id).then_some((file, id))
}

fn inventory(dir: &Path) -> Vec<Saved> {
    if !safe_directory(dir) {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    // Bounded memory; enumerate only when requested, and never decode screenshot images.
    let mut names = std::collections::BTreeSet::new();
    for entry in entries.filter_map(Result::ok) {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !valid_name(&name) || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        names.insert(name);
        if names.len() > SAVED_LIMIT {
            names.pop_first();
        }
    }
    names
        .into_iter()
        .rev()
        .filter_map(|name| capture(dir, &name).map(|(_, id)| id))
        .collect()
}

pub fn saved_identity(path: &Path) -> Option<Saved> {
    let name = path.file_name()?.to_str()?;
    if !valid_path(path, name) {
        return None;
    }
    capture(&directory(), name).map(|(_, item)| item)
}

pub fn saved_list() -> Vec<Saved> {
    inventory(&directory())
}

fn matching(dir: &Path, item: &Saved) -> Option<File> {
    let (file, current) = capture(dir, &item.0)?;
    (current == *item).then_some(file)
}

pub fn saved_action(item: &Saved, action: &str) -> bool {
    let dir = directory();
    let Some(file) = matching(&dir, item) else {
        return false;
    };
    let path = dir.join(&item.0);
    if action == "trash" {
        // The trusted Settings client asks for explicit confirmation first.
        // Revalidate the file identity immediately before acting on its pathname.
        return matching(&dir, item).is_some()
            && gio::File::for_path(&path)
                .trash(gio::Cancellable::NONE)
                .is_ok();
    }
    perform_file(&path, action, file)
}

fn perform(path: &Path, action: &str) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if !valid_path(path, name) {
        return false;
    }
    let Some((file, _)) = capture(&directory(), name) else {
        return false;
    };
    perform_file(path, action, file)
}

fn perform_file(path: &Path, action: &str, mut file: File) -> bool {
    if action == "folder" {
        return path
            .parent()
            .is_some_and(|dir| open(dir, "inode/directory"));
    }
    if action == "open" {
        return open(path, "image/png");
    }
    if action == "markup" {
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let pic = exe.with_file_name("picklede-pic");
        return gio::Subprocess::newv(
            &[
                pic.as_os_str(),
                "--markup".as_ref(),
                "--".as_ref(),
                path.as_os_str(),
            ],
            gio::SubprocessFlags::STDOUT_SILENCE,
        )
        .is_ok();
    }
    if !matches!(action, "copy" | "default") || file.rewind().is_err() {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    Command::new(exe.with_file_name("picklede"))
        .args(["--ctl", "clipboard", "png"])
        .stdin(file)
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn open(path: &Path, mime: &str) -> bool {
    gio::AppInfo::default_for_type(mime, false).is_some_and(|app| {
        // A D-Bus handler can reject Open after a synchronous launch returns.
        // Await its reply on this GIO worker, leaving the notification loop free.
        let uri = gio::File::for_path(path).uri();
        glib::MainContext::new()
            .block_on(app.launch_uris_future(&[uri.as_str()], gio::AppLaunchContext::NONE))
            .is_ok()
    })
}

pub fn activate(weak: WeakApp, path: PathBuf, action: &str) {
    let copy = matches!(action, "copy" | "default");
    let folder = action == "folder";
    let action = action.to_owned();
    glib::MainContext::default().spawn_local(async move {
        let result = gio::spawn_blocking(move || perform(&path, &action)).await;
        let title = match result {
            Ok(true) if copy => "Copied ✓",
            Ok(true) => return,
            _ if copy => "Could not copy screenshot",
            _ if folder => "Could not open screenshot folder",
            _ => "Could not open screenshot",
        };
        let args = (
            "PickleDE",
            0u32,
            "camera-photo",
            title,
            "",
            Vec::<String>::new(),
            std::collections::BTreeMap::<String, glib::Variant>::new(),
            5000i32,
        )
            .to_variant();
        if let (Some(app), Some((_, data))) = (weak.upgrade(), Data::read(&args)) {
            app.borrow_mut().notify(0, data);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn persistent_inventory_uses_only_exact_verified_files_and_rejects_replacement() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!(
            "picklede-saved-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let dir = root.join("Pictures/Screenshots");
        std::fs::create_dir_all(&dir).unwrap();
        let name = "PickleDE-20261228-202632-S9wvU8.png";
        let path = dir.join(name);
        std::fs::write(&path, b"\x89PNG\r\n\x1a\nfixture").unwrap();
        std::fs::write(dir.join("other.png"), b"\x89PNG\r\n\x1a\noutside").unwrap();
        std::fs::write(
            dir.join("PickleDE-20261228-202633-abcdef.png"),
            b"not a PNG",
        )
        .unwrap();
        symlink(&path, dir.join("PickleDE-20261228-202634-abcdef.png")).unwrap();
        std::fs::create_dir(dir.join("PickleDE-20261228-202635-abcdef.png")).unwrap();
        let items = inventory(&dir);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].0, name);
        assert!(matching(&dir, &items[0]).is_some());
        // Expiry removes the normal notification, not the saved-file action.
        let args = (
            "PickleDE",
            0u32,
            "camera-photo",
            "Screenshot saved",
            name,
            vec!["copy", "Copy"],
            std::collections::BTreeMap::<String, glib::Variant>::new(),
            1000i32,
        )
            .to_variant();
        let mut data = Data::read(&args).unwrap().1;
        data.saved = Some(path.clone());
        let now = std::time::Instant::now();
        let mut queue = crate::queue::Queue::default();
        let (id, _) = queue.push(0, data);
        queue.iter_mut().next().unwrap().show(1000, now);
        assert_eq!(
            queue.expire(now + std::time::Duration::from_secs(10)),
            vec![id]
        );
        assert!(queue.get(id).is_none() && path.exists());
        assert_eq!(inventory(&dir), items);
        std::fs::rename(&path, dir.join("old.png")).unwrap();
        std::fs::write(&path, b"\x89PNG\r\n\x1a\nnew").unwrap();
        assert!(matching(&dir, &items[0]).is_none());
        let mut arbitrary = items[0].clone();
        arbitrary.0 = "../other.png".into();
        assert!(matching(&dir, &arbitrary).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn only_local_capture_names() {
        let name = "PickleDE-20261228-202632-S9wvU8.png";
        let dir = glib::home_dir().join("Pictures/Screenshots");
        assert!(valid_path(&dir.join(name), name));
        assert!(!valid_path(&dir.join("..").join(name), name));
        assert!(!valid_path(&dir.join("other.png"), "other.png"));
        assert!(!valid_path(
            &dir.join(name),
            "PickleDE-20261228-202632-S9wvU9.png"
        ));
    }
}

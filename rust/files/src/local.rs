//! Local file operations never replace an existing name or follow a link during removal.
use gtk::{gio, prelude::*};
use rustix::fs::{
    self as rfs, AtFlags, CWD, Dir, FileType, Mode, OFlags, RenameFlags, ResolveFlags,
};
use std::{
    ffi::OsStr,
    fs, io,
    os::{
        fd::AsFd,
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    device: u64,
    inode: u64,
    changed: u64,
    nanos: u32,
}
impl Identity {
    pub fn from_info(info: &gio::FileInfo) -> Option<Self> {
        if !info.has_attribute("unix::inode") || !info.has_attribute("time::changed-nsec") {
            return None;
        }
        Some(Self {
            device: info.attribute_uint32("unix::device").into(),
            inode: info.attribute_uint64("unix::inode"),
            changed: info.attribute_uint64("time::changed"),
            nanos: info.attribute_uint32("time::changed-nsec"),
        })
    }
    pub fn matches(self, meta: &fs::Metadata) -> bool {
        self.device == meta.dev()
            && self.inode == meta.ino()
            && self.changed == meta.ctime() as u64
            && self.nanos == meta.ctime_nsec() as u32
    }
    pub fn read(path: &Path) -> io::Result<Self> {
        let meta = fs::symlink_metadata(path)?;
        Ok(Self {
            device: meta.dev(),
            inode: meta.ino(),
            changed: meta.ctime() as u64,
            nanos: meta.ctime_nsec() as u32,
        })
    }
    pub fn check(self, path: &Path) -> io::Result<()> {
        if self != Self::read(path)? {
            return Err(changed());
        }
        Ok(())
    }
}
fn changed() -> io::Error {
    io::Error::other("The selection changed. Refresh and try again.")
}

#[derive(Clone)]
pub struct Item {
    pub path: PathBuf,
    pub id: Identity,
}

impl Item {
    pub fn selected(entry: &crate::Entry) -> Result<Self, String> {
        let path = entry
            .file
            .path()
            .ok_or("Choose a local file or mounted folder.")?;
        let id = entry
            .id
            .ok_or("This filesystem does not provide a stable local file identity.")?;
        Ok(Self { path, id })
    }

    pub fn check(&self) -> io::Result<()> {
        if self.path.parent().is_none() || self.path == gtk::glib::home_dir() {
            return Err(io::Error::other(
                "Cannot change this system or home folder.",
            ));
        }
        self.id.check(&self.path)
    }
}

pub fn named(parent: &Path, name: &str) -> io::Result<PathBuf> {
    if matches!(name, "" | "." | "..") || name.contains(['/', '\0']) {
        return Err(io::Error::other("Use a single file name without a slash."));
    }
    Ok(parent.join(name))
}

pub fn rename(item: &Item, target: &Path) -> io::Result<()> {
    item.check()?;
    if item.path != target {
        rfs::renameat_with(CWD, &item.path, CWD, target, RenameFlags::NOREPLACE)?;
    }
    Ok(())
}

pub fn active(cancel: &gio::Cancellable) -> io::Result<()> {
    if cancel.is_cancelled() {
        return Err(io::Error::other("Cancelled"));
    }
    Ok(())
}

// Pin each parent, including during recursion. Never enter another mount or a link.
fn remove_at(
    parent: &impl AsFd,
    name: &OsStr,
    inode: u64,
    cancel: &gio::Cancellable,
    depth: u32,
) -> io::Result<()> {
    active(cancel)?;
    let stat = rfs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
    if stat.st_ino != inode {
        return Err(changed());
    }
    let mut flags = AtFlags::empty();
    if FileType::from_raw_mode(stat.st_mode) == FileType::Directory {
        if depth >= 128 {
            return Err(io::Error::other("Folder nesting limit reached."));
        }
        let child = rfs::openat2(
            parent,
            name,
            OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::BENEATH | ResolveFlags::NO_XDEV | ResolveFlags::NO_SYMLINKS,
        )?;
        if rfs::fstat(&child)?.st_ino != inode {
            return Err(changed());
        }
        for result in Dir::read_from(&child)? {
            let entry = result?;
            let leaf = entry.file_name().to_bytes();
            if !matches!(leaf, b"." | b"..") {
                remove_at(
                    &child,
                    OsStr::from_bytes(leaf),
                    entry.ino(),
                    cancel,
                    depth + 1,
                )?;
            }
        }
        flags = AtFlags::REMOVEDIR;
    }
    active(cancel)?;
    if rfs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?.st_ino != inode {
        return Err(changed());
    }
    rfs::unlinkat(parent, name, flags)?;
    Ok(())
}

pub fn remove(item: &Item, permanent: bool, cancel: &gio::Cancellable) -> io::Result<()> {
    active(cancel)?;
    item.check()?;
    if !permanent {
        return gio::File::for_path(&item.path)
            .trash(Some(cancel))
            .map_err(|e| io::Error::other(e.message().to_owned()));
    }
    let parent = rfs::open(
        item.path.parent().ok_or_else(changed)?,
        OFlags::DIRECTORY | OFlags::PATH | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    if rfs::fstat(&parent)?.st_dev != item.id.device {
        return Err(io::Error::other("Cannot delete a mount point."));
    }
    remove_at(
        &parent,
        item.path.file_name().ok_or_else(changed)?,
        item.id.inode,
        cancel,
        0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn item(path: &Path) -> Item {
        Item {
            path: path.to_owned(),
            id: Identity::read(path).unwrap(),
        }
    }
    #[test]
    fn stale_names_conflicts_and_cancel_leave_the_original_alone() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("existing");
        let b = dir.path().join("replacement");
        for invalid in ["", "..", ".", "../new", "a/b"] {
            assert!(named(dir.path(), invalid).is_err());
        }
        fs::write(&a, b"old").unwrap();
        fs::write(&b, b"new").unwrap();
        let original = item(&a);
        assert!(rename(&original, &b).is_err());
        let cancel = gio::Cancellable::new();
        cancel.cancel();
        assert!(remove(&original, true, &cancel).is_err());
        assert_eq!(fs::read(&a).unwrap(), b"old");
        fs::rename(&b, &a).unwrap();
        assert!(remove(&original, true, &gio::Cancellable::new()).is_err());
        assert_eq!(fs::read(&a).unwrap(), b"new");
    }
    #[test]
    fn recursive_removal_never_crosses_a_symbolic_link() {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path().join("tree");
        let saved = dir.path().join("outside");
        fs::create_dir_all(tree.join("nested")).unwrap();
        fs::write(&saved, b"keep").unwrap();
        fs::write(tree.join("nested/in"), b"test").unwrap();
        symlink(dir.path(), tree.join("nested/link")).unwrap();
        remove(&item(&tree), true, &gio::Cancellable::new()).unwrap();
        assert!(!tree.exists());
        assert_eq!(fs::read(saved).unwrap(), b"keep");
    }
}

//! Publish completed local copies with no-replace renames. Incomplete output stays private.
use crate::{
    changes::Counter,
    local::{self, Item},
};
use gtk::gio;
use rustix::fs::{
    self as rfs, AtFlags, CWD, Dir, FileType, Mode, OFlags, RenameFlags, ResolveFlags,
};
use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{self, Read, Write},
    os::{
        fd::AsFd,
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, PermissionsExt, symlink},
        },
    },
    path::{Path, PathBuf},
    sync::atomic::Ordering::Relaxed,
};

pub struct Job {
    pub cancel: gio::Cancellable,
    pub count: Counter,
}

fn conflict(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn duplicate(folder: &Path, name: &OsStr, directory: bool) -> io::Result<PathBuf> {
    let file = Path::new(name);
    for i in 2..=10_000 {
        let mut candidate = OsString::from(if directory {
            name
        } else {
            file.file_stem().unwrap_or(name)
        });
        candidate.push(format!(" ({i})"));
        if !directory && let Some(extension) = file.extension() {
            candidate.push(".");
            candidate.push(extension);
        }
        let target = folder.join(candidate);
        if !conflict(&target)? {
            return Ok(target);
        }
    }
    Err(io::Error::other("Choose a different name for this file."))
}

impl Job {
    pub fn transfer(
        &self,
        source: &Item,
        folder: &Path,
        moving: bool,
        both: bool,
    ) -> io::Result<PathBuf> {
        local::active(&self.cancel)?;
        source.check()?;
        let name = source
            .path
            .file_name()
            .ok_or_else(|| io::Error::other("Invalid source name"))?;
        let folder = folder.canonicalize()?;
        let meta = fs::symlink_metadata(&source.path)?;
        if meta.is_dir() && folder.starts_with(source.path.canonicalize()?) {
            return Err(io::Error::other(
                "Choose a destination outside the source folder.",
            ));
        }
        let original = folder.join(name);
        if moving
            && source
                .path
                .parent()
                .is_some_and(|p| p.canonicalize().is_ok_and(|from| from == folder))
        {
            return Ok(original);
        }
        let target = if conflict(&original)? {
            if !both {
                return Err(io::Error::from(io::ErrorKind::AlreadyExists));
            }
            duplicate(&folder, name, meta.is_dir())?
        } else {
            original
        };
        if moving {
            if let Err(e) = local::rename(source, &target) {
                if e.raw_os_error() == Some(libc::EXDEV) {
                    return Err(io::Error::other(
                        "Move cannot rename between drives. Copy the items and check them before moving the originals to Trash.",
                    ));
                }
                return Err(e);
            }
        } else {
            let stage = tempfile::Builder::new()
                .prefix(".picklede-transfer-")
                .tempdir_in(&folder)?;
            let incoming = stage.path().join("item");
            let parent = rfs::open(
                source.path.parent().unwrap(),
                OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
                Mode::empty(),
            )?;
            self.copy(&parent, name, &incoming, 0)?;
            source.check()?;
            local::active(&self.cancel)?;
            rfs::renameat_with(CWD, &incoming, CWD, &target, RenameFlags::NOREPLACE)?;
        }
        Ok(target)
    }

    fn copy(
        &self,
        parent: &impl AsFd,
        name: &OsStr,
        target: &Path,
        depth: usize,
    ) -> io::Result<()> {
        if depth >= 128 {
            return Err(io::Error::other("Folder nesting limit reached."));
        }
        local::active(&self.cancel)?;
        let before = rfs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
        let kind = FileType::from_raw_mode(before.st_mode);
        if kind == FileType::Symlink {
            let link = rfs::readlinkat(parent, name, Vec::new())?;
            return symlink(OsStr::from_bytes(link.to_bytes()), target);
        }
        if !matches!(kind, FileType::RegularFile | FileType::Directory) {
            return Err(io::Error::other("Special files cannot be copied."));
        }
        let input = rfs::openat2(
            parent,
            name,
            OFlags::CLOEXEC | OFlags::RDONLY | OFlags::NONBLOCK,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS | ResolveFlags::BENEATH | ResolveFlags::NO_XDEV,
        )?;
        let mut input = fs::File::from(input);
        let meta = input.metadata()?;
        if meta.ino() != before.st_ino || meta.dev() != before.st_dev {
            return Err(io::Error::other("Source changed before copy."));
        }
        let output = if meta.is_dir() {
            fs::create_dir(target)?;
            for row in Dir::read_from(&input)? {
                let row = row?;
                let bytes = row.file_name().to_bytes();
                if matches!(bytes, b"." | b"..") {
                    continue;
                }
                let leaf = OsStr::from_bytes(bytes);
                self.copy(&input, leaf, &target.join(leaf), depth + 1)?;
            }
            fs::File::open(target)?
        } else {
            let mut out = fs::File::create_new(target)?;
            let mut left = meta.len();
            let mut direct = true;
            let mut buf = Vec::new();
            while left > 0 {
                local::active(&self.cancel)?;
                let length = left.min(1 << 20) as usize;
                let n = if direct {
                    match rfs::copy_file_range(&input, None, &out, None, length) {
                        Ok(n) => n,
                        Err(rustix::io::Errno::INTR) => continue,
                        Err(_) => {
                            direct = false;
                            buf.resize(128 << 10, 0);
                            continue;
                        }
                    }
                } else {
                    let cap = buf.len().min(length);
                    let n = input.read(&mut buf[..cap])?;
                    out.write_all(&buf[..n])?;
                    n
                };
                if n == 0 {
                    return Err(io::Error::other("Unexpected end of file."));
                }
                left -= n as u64;
                self.count.bytes.fetch_add(n as u64, Relaxed);
            }
            out
        };
        let now = input.metadata()?;
        if now.ctime() != meta.ctime() || now.ctime_nsec() != meta.ctime_nsec() {
            return Err(io::Error::other(
                "The source changed while copying. Try again.",
            ));
        }
        // Do not copy set-ID bits. Leave owner access on copied directories so cancellation
        // can remove partially assembled trees, even when reading a read-only source.
        let mode = (meta.mode() & 0o777) | if meta.is_dir() { 0o700 } else { 0 };
        output.set_permissions(fs::Permissions::from_mode(mode))?;
        output.set_modified(meta.modified()?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::Identity;
    fn item(path: &Path) -> Item {
        Item {
            path: path.into(),
            id: Identity::read(path).unwrap(),
        }
    }
    fn job() -> Job {
        Job {
            cancel: gio::Cancellable::new(),
            count: Default::default(),
        }
    }
    #[test]
    fn copy_publish_conflict_and_move_keep_both_payloads() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("File 📄.txt");
        let dest = temp.path().join("dest");
        fs::create_dir(&dest).unwrap();
        fs::write(&source, b"marked").unwrap();
        fs::write(dest.join(source.file_name().unwrap()), b"original").unwrap();
        let task = job();
        let original = item(&source);
        assert_eq!(
            task.transfer(&original, &dest, false, false)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        let path = task.transfer(&original, &dest, false, true).unwrap();
        assert_eq!(path, dest.join("File 📄 (2).txt"));
        assert_eq!(fs::read(&path).unwrap(), b"marked");
        assert_eq!(fs::read(dest.join("File 📄.txt")).unwrap(), b"original");
        let moved = task.transfer(&original, &dest, true, true).unwrap();
        assert_eq!(moved, dest.join("File 📄 (3).txt"));
        assert!(!source.exists());
    }
    #[test]
    fn failed_tree_copy_never_publishes_a_partial_folder() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("data");
        let dst = temp.path().join("target");
        fs::create_dir_all(src.join("inner")).unwrap();
        fs::create_dir(&dst).unwrap();
        fs::write(src.join("a"), b"one").unwrap();
        symlink(temp.path(), src.join("link")).unwrap();
        let sock = std::os::unix::net::UnixListener::bind(src.join("socket")).unwrap();
        let task = job();
        assert!(
            task.transfer(&item(&src), &src.join("inner"), false, false)
                .is_err()
        );
        assert!(task.transfer(&item(&src), &dst, false, false).is_err());
        assert_eq!(fs::read_dir(&dst).unwrap().count(), 0);
        drop(sock);
        fs::remove_file(src.join("socket")).unwrap();
        task.transfer(&item(&src), &dst, false, false).unwrap();
        assert_eq!(fs::read_link(dst.join("data/link")).unwrap(), temp.path());
        assert_eq!(fs::read(dst.join("data/a")).unwrap(), b"one");
    }
}

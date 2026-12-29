//! Restore one confirmed item without overwriting its previous name.
use super::*;
use changes::problem;
use local::Identity;
use std::{
    fs,
    io::{self, Read},
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::Component,
};

#[derive(PartialEq, Eq)]
struct Destination {
    path: PathBuf,
    record: Option<(PathBuf, Identity)>,
}

fn invalid() -> io::Error {
    io::Error::other(
        "Missing or invalid original location. Copy the item to a safe folder instead.",
    )
}

fn home_record(file: &gio::File, id: Identity) -> io::Result<Destination> {
    let root = glib::user_data_dir().join("Trash");
    let source = file.path().ok_or_else(invalid)?;
    if source.parent() != Some(&root.join("files")) {
        return Err(invalid());
    }
    id.check(&source)?;
    let mut name = source.file_name().ok_or_else(invalid)?.to_owned();
    name.push(".trashinfo");
    let info = root.join("info").join(name);
    let stamp = Identity::read(&info)?;
    let fd = fs::File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&info)?;
    if !fd.metadata()?.is_file() {
        return Err(invalid());
    }
    let mut text = String::new();
    fd.take(16385).read_to_string(&mut text)?;
    stamp.check(&info)?;
    let mut lines = text.lines();
    if text.len() > 16384 || text.contains('\0') || lines.next() != Some("[Trash Info]") {
        return Err(invalid());
    }
    let mut values = lines
        .take_while(|line| !line.starts_with('['))
        .filter_map(|line| line.strip_prefix("Path="));
    let encoded = values.next().ok_or_else(invalid)?;
    if !encoded.starts_with('/') || values.next().is_some() {
        return Err(invalid());
    }
    let (path, _) = glib::filename_from_uri(&format!("file://{encoded}")).map_err(|_| invalid())?;
    Ok(Destination {
        path,
        record: Some((info, stamp)),
    })
}

fn destination(file: &gio::File, id: Identity) -> io::Result<Destination> {
    let dest = if file.has_uri_scheme("trash") {
        let attrs = "trash::orig-path,unix::inode,unix::device,time::changed,time::changed-nsec";
        let info = file
            .query_info(
                attrs,
                gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                gio::Cancellable::NONE,
            )
            .map_err(io::Error::other)?;
        if Identity::from_info(&info) != Some(id) {
            return Err(io::Error::other("The item changed. Refresh first."));
        }
        let path = info
            .attribute_byte_string("trash::orig-path")
            .ok_or_else(invalid)?;
        Destination {
            path: PathBuf::from(OsStr::from_bytes(path.as_bytes())),
            record: None,
        }
    } else {
        home_record(file, id)?
    };
    if !dest.path.is_absolute()
        || dest.path.file_name().is_none()
        || dest.path.starts_with(glib::user_data_dir().join("Trash"))
        || dest.path.components().any(|c| c == Component::ParentDir)
        || dest
            .path
            .to_str()
            .is_none_or(|s| s.chars().any(char::is_control))
    {
        return Err(invalid());
    }
    let parent = dest.path.parent().ok_or_else(invalid)?;
    if fs::canonicalize(parent)? != parent {
        return Err(io::Error::other(
            "The original folder now goes through a symbolic link. Copy the item to a safe folder instead.",
        ));
    }
    match dest.path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(dest),
        Err(e) => Err(e),
        Ok(_) => Err(io::Error::other(
            "That name is in use. The item remains in Trash.",
        )),
    }
}

fn restore(file: &gio::File, id: Identity, expected: Destination) -> io::Result<Option<String>> {
    if destination(file, id)? != expected {
        return Err(io::Error::other(
            "The original location changed. Refresh first.",
        ));
    }
    if let Some((info, stamp)) = expected.record {
        let item = local::Item {
            path: file.path().ok_or_else(invalid)?,
            id,
        };
        local::rename(&item, &expected.path)?;
        if let Err(e) = stamp.check(&info).and_then(|_| fs::remove_file(info)) {
            return Ok(Some(format!(
                "Restored the item. Could not remove its old Trash record. {e}"
            )));
        }
    } else {
        file.move_(
            &gio::File::for_path(&expected.path),
            gio::FileCopyFlags::NOFOLLOW_SYMLINKS | gio::FileCopyFlags::NO_FALLBACK_FOR_MOVE,
            gio::Cancellable::NONE,
            None,
        )
        .map_err(io::Error::other)?;
    }
    Ok(None)
}

impl Pane {
    pub fn restore(self: &Rc<Self>) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let rows = self.selected();
        let [item] = rows.as_slice() else {
            self.message("Select one item in Trash.");
            return;
        };
        if !self.folder.borrow().equal(&catalog::trash()) {
            self.message("Open Trash to restore a discarded item.");
            return;
        }
        let Some(id) = item.id else {
            self.message(
                "This Trash service does not identify the item. Copy it to a safe folder instead.",
            );
            return;
        };
        let file = item.file.clone();
        let check = file.clone();
        let pane = self.clone();
        glib::spawn_future_local(async move {
            let plan = match gio::spawn_blocking(move || destination(&check, id)).await {
                Ok(Ok(target)) => target,
                Ok(Err(e)) => {
                    problem(&owner, "Cannot restore the item", &e.to_string());
                    return;
                }
                Err(_) => {
                    pane.message("Cannot read the Trash record.");
                    return;
                }
            };
            let dialog = gtk::AlertDialog::builder()
                .message("Restore to the original location?")
                .detail(plan.path.display().to_string())
                .buttons(["Cancel", "Restore"])
                .cancel_button(0)
                .default_button(0)
                .build();
            if dialog.choose_future(Some(&owner.window)).await != Ok(1) {
                return;
            }
            let result = gio::spawn_blocking(move || restore(&file, id, plan)).await;
            pane.reload();
            match result {
                Ok(Ok(None)) => {}
                Ok(Ok(Some(text))) => problem(&owner, "Restored with a warning", &text),
                Ok(Err(e)) => problem(&owner, "Cannot restore the item", &e.to_string()),
                Err(_) => problem(
                    &owner,
                    "Restore stopped",
                    "Check both locations before trying again.",
                ),
            }
        });
    }
}

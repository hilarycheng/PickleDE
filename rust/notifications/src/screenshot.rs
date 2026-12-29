//! Saved screenshot actions use only the local capture directory and fixed handlers.
use crate::{WeakApp, queue::Data};
use gio::prelude::*;
use std::{
    fs::File,
    io::{Read, Seek},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub fn valid_path(path: &Path, name: &str) -> bool {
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
        && path == glib::home_dir().join("Pictures/Screenshots").join(name)
}

fn perform(path: &Path, action: &str) -> bool {
    if action == "folder" {
        return path
            .parent()
            .is_some_and(|dir| open(dir, "inode/directory"));
    }
    let Ok(mut file) = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    else {
        return false;
    };
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 16 << 20)
    {
        return false;
    }
    let mut magic = [0; 8];
    if file.read_exact(&mut magic).is_err() || magic != *b"\x89PNG\r\n\x1a\n" {
        return false;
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

//! A user portal can outlive the desktop that originally activated it.
use gio::{DBusCallFlags, DBusConnection, DBusError};
use glib::prelude::*;
use std::os::unix::fs::FileTypeExt;
use std::{env, fs, path::Path};

const PORTAL: &str = "org.freedesktop.portal.Desktop";

fn orphaned(runtime: &Path, current: &str, environment: &[u8]) -> bool {
    let Some(old) = environment
        .split(|b| *b == 0)
        .find_map(|field| field.strip_prefix(b"WAYLAND_DISPLAY="))
        .and_then(|value| std::str::from_utf8(value).ok())
    else {
        return false;
    };
    !old.is_empty()
        && !old.contains('/')
        && old != current
        && runtime.is_absolute()
        && runtime
            .join(current)
            .metadata()
            .is_ok_and(|m| m.file_type().is_socket())
        && matches!(runtime.join(old).try_exists(), Ok(false))
}

pub async fn check(bus: &DBusConnection) {
    let (Ok(runtime), Ok(current)) = (env::var("XDG_RUNTIME_DIR"), env::var("WAYLAND_DISPLAY"))
    else {
        return;
    };
    if env::var("XDG_CURRENT_DESKTOP").as_deref() != Ok("PickleDE")
        || !current.starts_with("picklede-")
    {
        return;
    }
    // Never activate an idle portal. A timeout or missing preference is not a broken interface.
    let flags = DBusCallFlags::NO_AUTO_START;
    let Err(error) = bus
        .call_future(
            Some(PORTAL),
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
            "Read",
            Some(&("org.freedesktop.appearance", "color-scheme").to_variant()),
            None,
            flags,
            1500,
        )
        .await
    else {
        return;
    };
    if !error.matches(DBusError::UnknownMethod) && !error.matches(DBusError::UnknownInterface) {
        return;
    }
    let Ok(reply) = bus
        .call_future(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetConnectionUnixProcessID",
            Some(&(PORTAL,).to_variant()),
            None,
            flags,
            1500,
        )
        .await
    else {
        return;
    };
    let Some((pid,)) = reply.get::<(u32,)>() else {
        return;
    };
    let Ok(environment) = fs::read(format!("/proc/{pid}/environ")) else {
        return;
    };
    if !orphaned(Path::new(&runtime), &current, &environment) {
        return;
    }
    // Only recover a stale managed frontend. Leave a conflicting job or live display alone.
    if let Err(error) = bus
        .call_future(
            Some("org.freedesktop.systemd1"),
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
            "TryRestartUnit",
            Some(&("xdg-desktop-portal.service", "fail").to_variant()),
            None,
            flags,
            2000,
        )
        .await
    {
        eprintln!("picklede-settings: stale portal: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn recover_only_after_the_old_display_disappears() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let current = "picklede-0";
        let _seat = UnixListener::bind(root.join(current)).unwrap();
        for data in [
            "",
            "WAYLAND_DISPLAY=",
            "WAYLAND_DISPLAY=picklede-0",
            "WAYLAND_DISPLAY=../other",
        ] {
            assert!(!orphaned(root, current, data.as_bytes()));
        }
        let old = b"LANG=C\0WAYLAND_DISPLAY=wayland-1\0";
        assert!(orphaned(root, current, old));
        let _other = UnixListener::bind(root.join("wayland-1")).unwrap();
        assert!(!orphaned(root, current, old));
    }
}

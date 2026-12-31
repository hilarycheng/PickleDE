//! Enter the PickleDE compositor on a login seat. Never start another desktop.
use anyhow::{Context, Result, ensure};
use glib::variant::ToVariant;
use picklede_tools::{available, prefix};
use std::{
    env,
    ffi::OsString,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};

#[path = "../../../locale.rs"]
mod locale;

// Read only a bounded regular desktop file. An absent or removed locale cannot prevent login.
fn locale_preferences(root: &Path, command: &mut Command) {
    use std::{fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt};
    let Ok(file) = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join("desktop.json"))
    else {
        return;
    };
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 65536)
    {
        return;
    }
    let mut bytes = Vec::new();
    if file.take(65537).read_to_end(&mut bytes).is_err() || bytes.len() > 65536 {
        return;
    }
    let Ok(options) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return;
    };
    let installed = |key: &str| -> Option<String> {
        let name = locale::canonical(options[key].as_str()?)?;
        let c_name = std::ffi::CString::new(name.as_str()).ok()?;
        // Use a temporary locale object without changing the process-wide locale.
        unsafe {
            let test = libc::newlocale(libc::LC_ALL_MASK, c_name.as_ptr(), std::ptr::null_mut());
            if test.is_null() {
                return None;
            }
            libc::freelocale(test);
        }
        Some(name)
    };
    if let Some(language) = installed("language_locale") {
        command
            .env("LANG", &language)
            .env("LC_MESSAGES", &language)
            .env("LC_CTYPE", &language)
            .env("LANGUAGE", language.replace(".UTF-8", ""));
    }
    if let Some(formats) = installed("formats_locale") {
        for category in [
            "LC_TIME",
            "LC_NUMERIC",
            "LC_MONETARY",
            "LC_PAPER",
            "LC_MEASUREMENT",
            "LC_NAME",
            "LC_ADDRESS",
            "LC_TELEPHONE",
            "LC_IDENTIFICATION",
        ] {
            command.env(category, &formats);
        }
    }
}

fn prepend(key: &str, first: &Path, fallback: &str) -> Result<OsString> {
    let prior = env::var_os(key)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback.into());
    Ok(env::join_paths(
        std::iter::once(first.to_owned()).chain(env::split_paths(&prior).filter(|p| p != first)),
    )?)
}
fn has(name: &str) -> bool {
    env::var_os(name).is_some_and(|s| !s.is_empty())
}
fn external_input() -> bool {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return false;
    };
    bus.set_exit_on_close(false);
    bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        Some(&("org.fcitx.Fcitx5",).to_variant()),
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        600,
        gio::Cancellable::NONE,
    )
    .ok()
    .and_then(|v| v.get::<(bool,)>())
    .is_some_and(|t| t.0)
}
// Seed only fresh login profiles. Never replace a user's preferences during an upgrade.
fn initial_history(root: &Path) -> std::io::Result<()> {
    use std::{fs::DirBuilder, io::Write, os::unix::fs::DirBuilderExt};
    if root.join("welcome-v1").try_exists()?
        || root.join("config.toml").try_exists()?
        || root.join("desktop.json").try_exists()?
    {
        return Ok(());
    }
    DirBuilder::new().mode(0o700).recursive(true).create(root)?;
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    file.write_all(br#"{"clipboard_mib":0}"#)?;
    file.persist_noclobber(root.join("desktop.json"))?;
    Ok(())
}

fn run() -> Result<()> {
    let login = match env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => false,
        [flag] if flag == "--login" => true,
        _ => anyhow::bail!("Usage: picklede-session [--login]"),
    };
    // GDM can inherit the previous session's activation environment after a crash.
    // Only the display manager entry may discard those names. Never adopt a parent fd.
    let desktop_hint = ["PICKLEDE_SESSION", "SWAYSOCK", "WAYLAND_DISPLAY", "DISPLAY"]
        .into_iter()
        .any(has);
    ensure!(
        !has("WAYLAND_SOCKET") && !has("PICKLEDE_PREVIEW_DIR") && (login || !desktop_hint),
        "Open PickleDE from a new login session."
    );
    let base = prefix()?;
    let bin = base.join("bin");
    let compositor = bin.join("picklede");
    ensure!(compositor.is_file(), "Cannot find {}", compositor.display());
    let home = PathBuf::from(env::var_os("HOME").context("Missing HOME")?);
    let xdg = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    let root = xdg.join("picklede");
    let mut profile = root.join("config.toml");
    if !profile.is_file() {
        profile = base.join("config/config.toml");
    }
    let mut command = if has("DBUS_SESSION_BUS_ADDRESS") {
        Command::new(&compositor)
    } else {
        let mut c = Command::new("dbus-run-session");
        c.arg("--").arg(&compositor);
        c
    };
    if let Err(error) = initial_history(&root) {
        eprintln!("Cannot initialize clipboard preferences: {error}");
    }
    locale_preferences(&root, &mut command);
    for name in [
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "WAYLAND_SOCKET",
        "XAUTHORITY",
        "SWAYSOCK",
        "I3SOCK",
        "XDG_ACTIVATION_TOKEN",
        "DESKTOP_STARTUP_ID",
        "PICKLEDE_FIRST_LOGIN",
        "PICKLEDE_FCITX5",
        "PICKLEDE_FCITX5_EXTERNAL",
        "PICKLEDE_OUTPUT_SIZE",
    ] {
        command.env_remove(name);
    }
    for key in [
        "XDG_CURRENT_DESKTOP",
        "XDG_SESSION_DESKTOP",
        "DESKTOP_SESSION",
    ] {
        command.env(key, "PickleDE");
    }
    command
        .env("XDG_SESSION_TYPE", "wayland")
        .env("PICKLEDE_SESSION", "1")
        .env("PICKLEDE_AUTOSTART", "1")
        .env(
            "PATH",
            prepend("PATH", &bin, "/usr/local/bin:/usr/bin:/bin")?,
        )
        .env(
            "XDG_DATA_DIRS",
            prepend(
                "XDG_DATA_DIRS",
                &base.join("share/picklede"),
                "/usr/local/share:/usr/share",
            )?,
        );
    if !root.join("welcome-v1").exists() {
        command.env("PICKLEDE_FIRST_LOGIN", "1");
    }
    if available("fcitx5") {
        if xdg.join("fcitx5/profile").is_file()
            || env::var("XMODIFIERS").as_deref() == Ok("@im=fcitx")
            || env::var("QT_IM_MODULE").as_deref() == Ok("fcitx")
        {
            command.env("PICKLEDE_FCITX5", "1");
        }
        if has("DBUS_SESSION_BUS_ADDRESS") && external_input() {
            command.env("PICKLEDE_FCITX5_EXTERNAL", "1");
        }
    }
    command
        .args(["--serve", "--direct", "--config"])
        .arg(profile);
    Err(command.exec()).context("Cannot enter the PickleDE login session")
}
fn main() -> Result<()> {
    run()
}

#[test]
fn only_new_profiles_start_without_history() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("desktop.json");
    for marker in ["welcome-v1", "config.toml"] {
        std::fs::write(root.join(marker), "").unwrap();
        initial_history(root).unwrap();
        assert!(!path.exists());
        std::fs::remove_file(root.join(marker)).unwrap();
    }
    initial_history(root).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), br#"{"clipboard_mib":0}"#);
    std::fs::write(&path, br#"{"clipboard_mib":8}"#).unwrap();
    initial_history(root).unwrap();
    assert_eq!(std::fs::read(path).unwrap(), br#"{"clipboard_mib":8}"#);
}

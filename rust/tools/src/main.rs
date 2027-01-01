//! On-demand session actions. Exit or replace the process after each operation.
#[path = "../../calculator.rs"]
mod calculator;
mod doctor;
mod gpu_capture;
mod region;

use anyhow::{Context, Result, bail, ensure};
use glib::variant::ToVariant;
use picklede_tools::{available, program};
use serde_json::{Value, json};
use std::{
    env,
    fs::DirBuilder,
    io::{self, Read, Write},
    os::unix::{fs::DirBuilderExt, process::CommandExt},
    path::PathBuf,
    process::{Command, Stdio},
};

fn ctl(args: &[&str]) -> Result<Value> {
    let out = Command::new(program("picklede"))
        .arg("--ctl")
        .args(args)
        .output()?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(serde_json::from_slice(&out.stdout)?)
}

fn run(name: &str, args: &[&str]) -> Result<()> {
    Err(Command::new(program(name)).args(args).exec())
        .with_context(|| format!("Cannot start {name}"))
}

fn calculator() -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let path = glib::user_config_dir().join("picklede/desktop.json");
    let data = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(file) => {
            ensure!(
                file.metadata()?.is_file(),
                "Invalid desktop preferences file"
            );
            let mut bytes = Vec::new();
            file.take(65537).read_to_end(&mut bytes)?;
            ensure!(bytes.len() <= 65536, "Desktop preferences exceed 64 KiB");
            serde_json::from_slice::<Value>(&bytes)?
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => json!({}),
        Err(error) => return Err(error.into()),
    };
    let preferred = data
        .get("calculator")
        .map(|v| v.as_str().context("Invalid calculator preference"))
        .transpose()?;
    let name = calculator::choose(preferred, available).context(
        "Install MATE Calculator or choose an installed calculator in Settings → Default Apps.",
    )?;
    run(name, &[])
}

fn tasks() -> Result<()> {
    let state = ctl(&["query"])?;
    if state["locked"] == true {
        return Ok(());
    }
    if let Some(windows) = state["windows"].as_array() {
        for win in windows {
            if win["x11"] != true
                && win["app_id"] == "org.picklede.TaskManager"
                && let Some(id) = win["id"].as_u64()
                && Command::new(program("picklede"))
                    .args(["--ctl", "focus", "window", &id.to_string()])
                    .stdout(Stdio::null())
                    .status()?
                    .success()
            {
                return Ok(());
            }
        }
    }
    run("picklede-task-manager", &[])
}

fn notify(title: &str, file: &str) {
    if env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        return;
    }
    if let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        bus.set_exit_on_close(false);
        let actions = if file.is_empty() {
            vec![]
        } else {
            vec![
                "default",
                "Copy to Clipboard",
                "copy",
                "Copy to Clipboard",
                "open",
                "Open",
                "markup",
                "Markup",
                "folder",
                "Folder",
                "trash",
                "Delete",
            ]
        };
        let hints = if file.is_empty() {
            std::collections::BTreeMap::new()
        } else {
            std::collections::BTreeMap::from([
                ("image-path", file.to_variant()),
                ("x-picklede-screenshot", true.to_variant()),
            ])
        };
        let args = (
            "PickleDE",
            0u32,
            "camera-photo",
            title,
            std::path::Path::new(file)
                .file_name()
                .and_then(|v| v.to_str())
                .unwrap_or(file),
            actions,
            hints,
            if file.is_empty() { 5000i32 } else { 10000i32 },
        );
        let _ = bus.call_sync(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
            "Notify",
            Some(&args.to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            800,
            gio::Cancellable::NONE,
        );
    }
}

fn capture(mode: &str, delay: u64, destination: &str) -> Result<Option<PathBuf>> {
    let mut command = Command::new(program("picklede"));
    command.args(["--ctl", "screenshot"]);
    if mode == "region" {
        let Some(rect) = region::select()? else {
            return Ok(None);
        };
        command.args(rect.map(|v| v.to_string()));
    } else if mode == "active" {
        command.arg("active");
    }
    std::thread::sleep(std::time::Duration::from_secs(delay));
    if destination == "copy" {
        ensure!(
            command
                .arg("copy")
                .stdout(Stdio::null())
                .status()?
                .success(),
            "Clipboard capture failed"
        );
        notify("Copied ✓", "");
        return Ok(None);
    }
    let dir =
        PathBuf::from(env::var_os("HOME").context("Missing HOME")?).join("Pictures/Screenshots");
    DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    let name = glib::DateTime::now_local()?.format("PickleDE-%Y%m%d-%H%M%S-")?;
    let mut file = tempfile::Builder::new()
        .prefix(&name)
        .suffix(".png")
        .tempfile_in(dir)?;
    let mut child = command.stdout(Stdio::piped()).spawn()?;
    let result = (|| -> Result<()> {
        let mut stream = child.stdout.take().context("Missing screenshot stream")?;
        let mut magic = [0u8; 8];
        stream.read_exact(&mut magic)?;
        ensure!(magic == *b"\x89PNG\r\n\x1a\n", "Invalid screenshot");
        file.write_all(&magic)?;
        let n = io::copy(&mut stream.take(16 << 20), &mut file)?;
        ensure!(n > 0 && n + 8 <= 16 << 20, "Invalid screenshot size");
        Ok(())
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    result?;
    ensure!(status.success(), "Screenshot failed");
    let (_, path) = file.keep()?;
    println!("{}", path.display());
    if destination == "markup" {
        return Ok(Some(path));
    }
    notify("Screenshot saved", &path.to_string_lossy());
    Ok(None)
}

fn mark_up(path: PathBuf) -> Result<()> {
    let error = Command::new(env::current_exe()?.with_file_name("picklede-pic"))
        .args(["--markup", "--"])
        .arg(&path)
        .exec();
    notify(
        "Screenshot saved · Could not start Markup",
        &path.to_string_lossy(),
    );
    Err(error).context("Cannot launch Pickle Pic")
}

fn system_panel(args: &[&str]) -> Result<()> {
    if available("gnome-control-center") {
        let page = if args == ["datetime"] {
            &["system", "datetime"][..]
        } else {
            args
        };
        return Err(Command::new("gnome-control-center")
            .args(page)
            .env("XDG_CURRENT_DESKTOP", "GNOME")
            .env("GDK_BACKEND", "wayland")
            .exec()
            .into());
    }
    match args {
        ["network" | "wifi"] if available("nm-connection-editor") => {
            run("nm-connection-editor", &[])
        }
        ["sound"] if available("pavucontrol") => run("pavucontrol", &[]),
        ["bluetooth"] if available("blueman-manager") => run("blueman-manager", &[]),
        ["keyboard"] => run("picklede-preferences", &["--shortcuts"]),
        _ => run("picklede-preferences", &[]),
    }
}

fn settings(args: &[&str]) -> Result<()> {
    let page = match args {
        [] => &[][..],
        ["layout" | "multitasking"] => &["--layout"],
        ["desktop"] => &["--desktop"],
        ["theme" | "themes"] => &["--theme"],
        ["wallpaper" | "background"] => &["--wallpaper"],
        ["gtk"] => &["--gtk"],
        ["applets"] => &["--applets"],
        ["notifications"] => &["--notifications"],
        ["clipboard"] => &["--clipboard"],
        ["startup-apps"] => &["--startup-apps"],
        ["network" | "wifi"] => &["--network"],
        ["bluetooth"] => &["--bluetooth"],
        ["sound"] => &["--sound"],
        ["keyboard" | "shortcuts"] => &["--shortcuts"],
        ["layouts" | "key-repeat"] => &["--keyboard"],
        ["display" | "displays"] => &["--displays"],
        ["input-method"] => &["--input-method"],
        ["mouse" | "touchpad"] => &["--mouse"],
        ["datetime" | "panel"] => &["--panel"],
        ["health"] => &["--health"],
        ["power-settings" | "idle"] => &["--power"],
        ["color" | "wacom" | "tablets"] => &["--color"],
        ["search"] => &["--search"],
        ["online-accounts"] => &["--online-accounts"],
        ["sharing" | "screencast"] => &["--sharing"],
        ["accessibility" | "universal-access" | "a11y"] => &["--accessibility"],
        ["privacy"] => &["--privacy"],
        ["permissions" | "app-permissions"] => &["--permissions"],
        ["users" | "accounts"] | ["system", "users"] => &["--users"],
        ["region" | "language"] | ["system", "region"] => &["--region"],
        ["printer" | "printers"] => &["--printers"],
        ["audio-profiles"] => &["--audio-profiles"],
        ["microphone" | "microphones" | "audio-input"] => &["--microphones"],
        ["pairing" | "bluetooth-devices"] => &["--pairing"],
        ["vpn" | "wwan" | "mobile"] => &["--tunnels"],
        ["proxy"] => &["--proxy"],
        ["ip" | "dns" | "ethernet"] => &["--addresses"],
        ["wireless"] => &["--wifi"],
        ["applications" | "defaults" | "calculator"] => &["--defaults"],
        ["system" | "about"] | ["system", "about"] => &["--system"],
        ["date-time" | "timezone"] | ["system", "datetime"] => &["--datetime"],
        ["power"] => return run("picklede-launcher", &["power"]),
        // Keep explicit requests for other system panels working.
        _ => return system_panel(args),
    };
    run("picklede-preferences", page)
}

fn main() -> Result<()> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    match args.as_slice() {
        ["launch" | "place" | "windows" | "workspace" | "power" | "clipboard"] => {
            run("picklede-launcher", &args)
        }
        ["tasks"] => tasks(),
        ["calculator"] => calculator()
            .inspect_err(|_| notify("Calculator unavailable · Check Settings → Default Apps", "")),
        [mode @ ("screen" | "region" | "active")] => capture(mode, 0, "file").map(drop),
        [
            "capture",
            mode @ ("screen" | "region" | "active"),
            delay @ ("0" | "3" | "5" | "10"),
            dest @ ("file" | "copy" | "markup"),
        ] => {
            // Let the compositor repaint after the picker disconnects.
            std::thread::sleep(std::time::Duration::from_millis(150));
            if let Some(path) = capture(mode, delay.parse()?, dest)
                .inspect_err(|_| notify("Screenshot failed", ""))?
            {
                return mark_up(path);
            }
            Ok(())
        }
        ["gpu-capture"] => gpu_capture::run(false, false),
        ["gpu-capture", "--compositor"] => gpu_capture::run(true, false),
        ["gpu-capture", "--session"] => gpu_capture::run(true, true),
        ["gpu-capture", "--help"] => {
            println!(
                "picklede-tools gpu-capture [--compositor]\nFor automatic recording, enable Record GPU resets in Settings → System.\nManual compositor metadata stops at lock or disconnect.\nWatch AMDGPU events until Ctrl+C. Save up to eight private incident reports under $XDG_STATE_HOME/picklede/gpu-capture (default ~/.local/state/picklede/gpu-capture). Requires read access to the kernel journal. No raw device dumps."
            );
            Ok(())
        }
        ["doctor", "session"] => doctor::session(),
        ["doctor", panel @ ..] => doctor::panels(&panel.join(" ")),
        ["settings", panels @ ..] => settings(panels),
        ["system-panel", panels @ ..] => system_panel(panels),
        ["files"] => {
            let uri = gio::File::for_path(glib::home_dir()).uri();
            glib::MainContext::default()
                .block_on(gio::AppInfo::launch_default_for_uri_future(
                    &uri,
                    gio::AppLaunchContext::NONE,
                ))
                .inspect_err(|_| {
                    notify("Could not open Home · Check Settings → Default Apps", "")
                })?;
            Ok(())
        }
        ["status"] => run("picklede", &["--ctl", "status"]),
        _ => bail!(
            "Expected launch, place, windows, workspace, power, clipboard, tasks, calculator, screen, region, gpu-capture, doctor, settings, system-panel, files or status"
        ),
    }
}
use gio::prelude::FileExt;

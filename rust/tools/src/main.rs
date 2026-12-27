//! On-demand session actions. Exit or replace the process after each operation.
mod doctor;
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

fn notify(file: &str) {
    if env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        return;
    }
    if let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        bus.set_exit_on_close(false);
        let actions: Vec<String> = Vec::new();
        let hints = std::collections::BTreeMap::from([
            ("image-path", file.to_variant()),
            ("x-picklede-screenshot", true.to_variant()),
        ]);
        let args = (
            "PickleDE",
            0u32,
            "camera-photo",
            "Screenshot saved",
            file,
            actions,
            hints,
            5000i32,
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

fn capture(select: bool) -> Result<()> {
    let mut command = Command::new(program("picklede"));
    command.args(["--ctl", "screenshot"]);
    if select {
        let Some(rect) = region::select()? else {
            return Ok(());
        };
        command.args(rect.map(|v| v.to_string()));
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
    notify(&path.to_string_lossy());
    Ok(())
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
        ["network" | "wifi"] => &["--network"],
        ["bluetooth"] => &["--bluetooth"],
        ["sound"] => &["--sound"],
        ["keyboard" | "shortcuts"] => &["--shortcuts"],
        ["input-method"] => &["--input-method"],
        ["datetime" | "panel"] => &["--panel"],
        ["health"] => &["--health"],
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
        ["screen"] => capture(false),
        ["region"] => capture(true),
        ["doctor", "session"] => doctor::session(),
        ["doctor", panel @ ..] => doctor::panels(&panel.join(" ")),
        ["settings", panels @ ..] => settings(panels),
        ["system-panel", panels @ ..] => system_panel(panels),
        ["files"] => {
            gio::AppInfo::launch_default_for_uri(
                &gio::File::for_path(glib::home_dir()).uri(),
                gio::AppLaunchContext::NONE,
            )?;
            Ok(())
        }
        ["status"] => run("picklede", &["--ctl", "status"]),
        _ => bail!(
            "Expected launch, place, windows, workspace, power, clipboard, tasks, screen, region, doctor, settings, system-panel, files or status"
        ),
    }
}
use gio::prelude::FileExt;

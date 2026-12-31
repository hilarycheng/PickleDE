mod app_icons;
mod apps;
#[cfg(test)]
mod headless;
mod menu;
mod picker;
mod power;
mod screenshot;

use anyhow::{Context, Result, bail, ensure};
use gtk::{gio, glib, prelude::*};
use menu::Screen;
use serde_json::Value;
use std::{
    env,
    fs::OpenOptions,
    io::{Read, Write},
    os::unix::fs::{FileTypeExt, OpenOptionsExt},
    path::PathBuf,
    process::Command,
};

const ID: &str = "org.picklede.Launcher";

fn read_config(file: &str) -> Option<String> {
    let path = glib::user_config_dir().join("picklede").join(file);
    let input = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .ok()?;
    if !input.metadata().ok()?.is_file() {
        return None;
    }
    let mut data = String::new();
    input.take(65537).read_to_string(&mut data).ok()?;
    (data.len() <= 65536).then_some(data)
}

fn control(args: &[impl AsRef<std::ffi::OsStr>]) -> Result<Vec<u8>> {
    let binary = env::current_exe()?.with_file_name("picklede");
    let output = Command::new(if binary.is_file() {
        binary
    } else {
        "picklede".into()
    })
    .arg("--ctl")
    .args(args)
    .output()
    .context("Cannot connect to PickleDE.")?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(output.stdout)
}

fn query(args: &[&str]) -> Result<Value> {
    Ok(serde_json::from_slice(&control(args)?)?)
}

// Only the preview supervisor listens here. The launcher never signals a PID or logs out a parent.
fn preview_pipe() -> Option<PathBuf> {
    let dir = PathBuf::from(env::var_os("PICKLEDE_PREVIEW_DIR")?);
    let runtime = PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?);
    (env::var("PICKLEDE_SESSION").as_deref() == Ok("0")
        && dir.is_absolute()
        && runtime == dir.join("runtime"))
    .then(|| runtime.join("close-preview"))
}

fn close_preview() -> Result<()> {
    let mut pipe = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(preview_pipe().context("No active preview.")?)?;
    ensure!(
        pipe.metadata()?.file_type().is_fifo(),
        "Invalid preview pipe."
    );
    Ok(pipe.write_all(b"\n")?)
}

// Keep the file in place so concurrent launches always lock the same inode.
// The kernel releases the lock on exit, including an unexpected GTK shutdown.
fn claim_picker(dir: &std::path::Path, display: &str) -> Result<Option<std::fs::File>> {
    ensure!(
        dir.is_absolute() && !display.is_empty() && !display.contains('/'),
        "Invalid display"
    );
    let guard = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(format!("{display}.launcher.lock")))?;
    ensure!(guard.metadata()?.is_file(), "Invalid launcher lock");
    match guard.try_lock() {
        Ok(()) => Ok(Some(guard)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(err)) => Err(err.into()),
    }
}

fn run() -> Result<()> {
    let mut args = env::args().skip(1);
    let arg = args.next().unwrap_or_else(|| "launch".to_owned());
    let page = match arg.as_str() {
        "screenshot" => return screenshot::run(),
        "launch" => Screen::Apps,
        "workspace" => Screen::Workspace,
        "windows" => Screen::Windows,
        "place" => Screen::Place(Vec::new()),
        "power" => match args.next() {
            Some(name) => {
                ensure!(args.next().is_none(), "Expected one power action.");
                Screen::ConfirmPower(power::Operation::parse(&name)?)
            }
            None => Screen::Power,
        },
        "--close-preview" => return close_preview(),
        "clipboard" => Screen::Clipboard,
        "--help" | "-h" => {
            println!(
                "picklede-launcher [launch | place | windows | workspace | power | clipboard]\n\
                 picklede-launcher power [suspend | restart | shutdown]\n\
                 System power actions require confirmation in a PickleDE login."
            );
            return Ok(());
        }
        _ => bail!("Unknown launcher action: {arg}"),
    };
    // Use the same bounded control socket as power actions, without starting a second process.
    let endpoint = power::ipc::Endpoint::from_env()?;
    let dir = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").context("Missing runtime directory")?);
    let Some(_instance) = claim_picker(&dir, &env::var("WAYLAND_DISPLAY")?)? else {
        return Ok(());
    };
    let state = glib::MainContext::default().block_on(endpoint.query())?;
    if state["locked"] == true {
        return Ok(());
    }
    let app = gtk::Application::builder()
        .application_id(ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let session = power::login(&state);
    ensure!(
        session || !matches!(page, Screen::ConfirmPower(_)),
        "Open the power menu in a PickleDE login."
    );
    app.connect_activate(move |app| {
        picker::show(app, state.clone(), page.clone(), session);
    });
    ensure!(
        app.run_with_args(&["picklede-launcher"]) == glib::ExitCode::SUCCESS,
        "Launcher stopped."
    );
    Ok(())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("picklede-launcher: {e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

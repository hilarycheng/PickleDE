//! One private layer client. Never publish a display socket or a desktop control endpoint.
#[allow(dead_code)]
#[path = "../rust/greeter/src/config.rs"]
mod snapshot;
use super::*;
use smithay::reexports::rustix::process::getuid;
use std::{
    env,
    os::{
        fd::OwnedFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    process::{Command, Stdio},
};

pub fn check(nested: bool) -> Result<(), Box<dyn std::error::Error>> {
    let uid = getuid().as_raw();
    let greeter = unsafe { nix::libc::getpwnam(c"_greetd".as_ptr()) };
    let dedicated = !greeter.is_null() && unsafe { (*greeter).pw_uid } == uid;
    if uid == 0
        || if nested {
            dedicated || env::var_os("GREETD_SOCK").is_some()
        } else {
            !dedicated || env::var_os("GREETD_SOCK").is_none()
        }
    {
        return Err("wrong greeter account or socket".into());
    }
    Ok(())
}

pub fn start(
    state: &mut ServerState,
    nested: bool,
) -> Result<std::process::Child, Box<dyn std::error::Error>> {
    let mut cmd = Command::new(env::current_exe()?.with_file_name("picklede-greeter"));
    cmd.env_clear()
        .env("LANG", "C.UTF-8")
        .env("HOME", "/nonexistent")
        .env("XDG_CONFIG_HOME", "/nonexistent")
        .env("XDG_CACHE_HOME", "/nonexistent")
        .env("PATH", "/usr/bin:/bin");
    let v = if nested {
        let root = std::fs::canonicalize(env::var("PICKLEDE_GREETER_FIXTURE")?)?;
        if !root.starts_with("/tmp") || !snapshot::owned(&root, getuid().as_raw(), true) {
            return Err("private fixture required".into());
        }
        cmd.arg("--fixture").env("PICKLEDE_GREETER_FIXTURE", &root);
        snapshot::read(&root.join("login.json"), getuid().as_raw())
            .unwrap_or_else(snapshot::defaults)
    } else {
        cmd.env(
            "GREETD_SOCK",
            env::var_os("GREETD_SOCK").ok_or("missing socket")?,
        );
        snapshot::load()
    };
    let wall = snapshot::WALLS
        .into_iter()
        .find(|w| v["wallpaper"] == *w)
        .unwrap();
    state.config.theme = Some(config::Theme {
        name: "Login".into(),
        base: snapshot::rgb(&v, 0),
        text: snapshot::rgb(&v, 1),
        accent: snapshot::rgb(&v, 2),
    });
    state.config.wallpaper = Some(wall);

    #[cfg(feature = "standalone")]
    if wall != "solid" {
        state
            .background
            .set_placement(v["placement"].as_str().unwrap());
    }
    state.background.request(Some(wall));
    let (server, client) = UnixStream::pair()?;
    state
        .handle
        .insert_client(server, Arc::new(ClientState::default()))?;
    cmd.stdin(Stdio::from(OwnedFd::from(client)))
        .env("PICKLEDE_LOGIN_VIEW", v.to_string());
    // The compositor uses signalfd. Do not pass its blocked signal mask to the client.
    unsafe {
        cmd.pre_exec(|| {
            let mut set = std::mem::zeroed();
            nix::libc::sigemptyset(&mut set);
            if nix::libc::sigprocmask(nix::libc::SIG_SETMASK, &set, std::ptr::null_mut()) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(cmd.spawn()?)
}

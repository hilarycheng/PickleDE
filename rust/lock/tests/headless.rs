//! Run with PICKLEDE_TEST_COMPOSITOR=/absolute/path/to/picklede cargo test --test headless -- --ignored.
//! The isolated compositor gets no keyboard input and cannot invoke PAM.
use rustix::process::{self, Pid, PidfdFlags, Signal};
use std::{
    env, fs,
    os::unix::fs::symlink,
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Server {
    fn children(&self) -> Vec<i32> {
        let pid = self.0.id();
        fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"))
            .unwrap()
            .split_ascii_whitespace()
            .map(|s| s.parse().unwrap())
            .collect()
    }

    fn terminate_locker(&self) -> i32 {
        let [child] = self.children()[..] else {
            panic!("expected one private locker")
        };
        let fd = process::pidfd_open(Pid::from_raw(child).unwrap(), PidfdFlags::empty()).unwrap();
        let line = fs::read(format!("/proc/{child}/cmdline")).unwrap();
        let mut args = line.split(|&byte| byte == 0);
        assert_eq!(args.next(), Some("picklede-lock".as_bytes()));
        assert_eq!(args.next(), Some("-c".as_bytes()));
        assert_eq!(args.next().unwrap().len(), 6);
        assert_eq!(self.children(), [child]);
        process::pidfd_send_signal(&fd, Signal::TERM).unwrap();
        child
    }
}

fn wait(mut ready: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(8);
    while !ready() {
        assert!(
            Instant::now() < until,
            "private lock did not reach expected state"
        );
        thread::sleep(Duration::from_millis(30));
    }
}

#[test]
#[ignore = "requires a local PickleDE compositor build via PICKLEDE_TEST_COMPOSITOR"]
fn locked_after_disconnect_without_authentication() {
    let compositor = PathBuf::from(env::var_os("PICKLEDE_TEST_COMPOSITOR").unwrap())
        .canonicalize()
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let config = home.join("config.toml");
    fs::write(&config, "xwayland=false\nidle_lock=0\nidle_blank=0\n").unwrap();
    let binary = env!("CARGO_BIN_EXE_picklede-lock");
    symlink(binary, home.join("picklede-lock")).unwrap();
    let isolated = |path: &std::path::Path| {
        let mut cmd = Command::new(path);
        cmd.env_clear()
            .current_dir(home)
            .stdin(Stdio::null())
            .env("XDG_RUNTIME_DIR", home)
            .env("PICKLEDE_PREVIEW_DIR", home)
            .env("XDG_CONFIG_HOME", home)
            .env("XDG_CACHE_HOME", home)
            .env("HOME", home)
            .env("PATH", home)
            .env("LANG", "C.UTF-8")
            .env("WAYLAND_DISPLAY", "picklede-0")
            .env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/dev/null")
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/dev/null")
            .env("LIBGL_ALWAYS_SOFTWARE", "1");
        cmd
    };
    let server = Server(
        isolated(&compositor)
            .args(["--serve", "--config"])
            .arg(config)
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    wait(|| home.join("picklede-0.ctl").exists());
    let ctl = |request: &[&str]| {
        isolated(&compositor)
            .arg("--ctl")
            .args(request)
            .output()
            .unwrap()
    };
    let query = || serde_json::from_slice::<serde_json::Value>(&ctl(&["query"]).stdout).unwrap();
    let assert_locked = || {
        assert_eq!(query()["locked"], true);
        let capture = ctl(&["screenshot"]);
        assert!(!capture.status.success() && capture.stdout.is_empty());
    };
    let outsider = isolated(binary.as_ref()).output().unwrap();
    assert!(!outsider.status.success());
    assert_ne!(query()["locked"], true);
    assert!(ctl(&["outputs", "2"]).status.success());
    assert!(ctl(&["lock-session"]).status.success());
    wait(|| query()["lock_confirmed"] == true);
    assert_locked();

    let first = server.terminate_locker();
    wait(|| !server.children().contains(&first));
    assert_locked();
    wait(|| !server.children().is_empty() && query()["lock_confirmed"] == true);
    assert_locked();
    server.terminate_locker();
    wait(|| server.children().is_empty());
    thread::sleep(Duration::from_millis(700));
    assert!(server.children().is_empty());
    assert_locked();
}

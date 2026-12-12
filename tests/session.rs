use std::fs;

#[path = "support/attached_child.rs"]
mod attached_child;

#[test]
fn session_install_and_service_doubles() {
    let root = tempfile::tempdir().unwrap();
    let runtime = root.path();
    // A detached helper can hold a pipe open after timeout has already exited.
    let stdout = runtime.join("session.out");
    let stderr = runtime.join("session.err");
    let status = attached_child::command("timeout")
        .stdin(std::process::Stdio::null())
        .stdout(fs::File::create(&stdout).unwrap())
        .stderr(fs::File::create(&stderr).unwrap())
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", runtime)
        .env("XDG_CONFIG_HOME", runtime.join("config"))
        .env("XDG_RUNTIME_DIR", runtime)
        .env("TMPDIR", runtime)
        .env("GSETTINGS_BACKEND", "memory")
        .env(
            "DBUS_SYSTEM_BUS_ADDRESS",
            format!("unix:path={}/absent", runtime.display()),
        )
        .env("DESTDIR", runtime)
        .env(
            "PICKLEDE_TEST_PACKAGE",
            std::env::var_os("PICKLEDE_TEST_PACKAGE").unwrap_or_default(),
        )
        .env("PICKLEDE_BIN", env!("CARGO_BIN_EXE_picklede"))
        .args([
            // Keep per-service deadlines and allow the full session suite to run at nice 19.
            "--kill-after=5s",
            "120s",
            "dbus-run-session",
            "--config-file=tests/session-bus.conf",
            "--",
            "/usr/bin/python3",
            "-B",
            "tests/session.py",
            "-v",
            "--failfast",
        ])
        .status()
        .unwrap();
    let errors = fs::read(&stderr).unwrap();
    assert!(
        status.success(),
        "{status}\n{}\n{}\n{}",
        String::from_utf8_lossy(&fs::read(stdout).unwrap()),
        String::from_utf8_lossy(&errors),
        fs::read_to_string(runtime.join("private-seat.log")).unwrap_or_default()
    );
    for line in String::from_utf8_lossy(&errors).lines() {
        if line.contains(" ... skipped ") || line.starts_with("Ran ") || line.starts_with("OK") {
            eprintln!("{line}");
        }
    }
}

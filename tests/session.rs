use std::process::Command;

#[test]
fn session_install_and_service_doubles() {
    let root = tempfile::tempdir().unwrap();
    let runtime = root.path();
    let result = Command::new("timeout")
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
        .env("PICKLEDE_BIN", env!("CARGO_BIN_EXE_picklede"))
        .args([
            "45s",
            "dbus-run-session",
            "--config-file=tests/session-bus.conf",
            "--",
            "/usr/bin/python3",
            "-B",
            "tests/session.py",
            "-v",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{:?}\n{}\n{}",
        result.status,
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}

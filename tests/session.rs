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
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{:?}\n{}\n{}\n{}",
        result.status,
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr),
        std::fs::read_to_string(runtime.join("private-seat.log")).unwrap_or_default()
    );
    for line in String::from_utf8_lossy(&result.stderr).lines() {
        if line.contains(" ... skipped ") || line.starts_with("Ran ") || line.starts_with("OK") {
            eprintln!("{line}");
        }
    }
}

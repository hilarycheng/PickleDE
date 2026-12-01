use std::process::Command;

#[test]
fn binary_starts_without_a_display() {
    let output = Command::new(env!("CARGO_BIN_EXE_picklede"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("failed to start picklede");

    assert!(output.status.success(), "picklede failed: {output:?}");
    assert_eq!(output.stdout, b"PickleDE foundation\n");
}

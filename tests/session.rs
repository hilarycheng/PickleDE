#[path = "support/runtime.rs"]
mod runtime;

#[test]
fn session_install_and_service_doubles() {
    runtime::run("tests/session.py", None);
}

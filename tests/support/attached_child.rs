use std::{ffi::OsStr, process::Command};

pub fn command(program: impl AsRef<OsStr>) -> Command {
    // A killed harness cannot run Drop. Keep the child's PID and normal signal handlers.
    if cfg!(target_os = "linux") {
        let mut child = Command::new("/usr/bin/setpriv");
        child.args(["--pdeathsig", "TERM", "--"]).arg(program);
        child
    } else {
        Command::new(program)
    }
}

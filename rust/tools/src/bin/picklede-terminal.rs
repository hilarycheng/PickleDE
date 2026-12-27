//! Prefer the user's interactive terminal. Use a terminal supporting -e for desktop entries.
use picklede_tools::{available, executable};
use std::{env, os::unix::process::CommandExt, path::PathBuf, process::Command};

fn main() -> std::io::Result<()> {
    let args = env::args_os().skip(1);
    if args.len() == 0 {
        if let Some(home) = env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        {
            let terminal = home.join(".local/bin/ptyra");
            if executable(&terminal) {
                return Err(Command::new(terminal).exec());
            }
        }
        if available("ptyra") {
            return Err(Command::new("ptyra").exec());
        }
    }
    Err(Command::new("alacritty").args(args).exec())
}

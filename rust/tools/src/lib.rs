//! Shared lookup for the relocatable PickleDE installation.
use anyhow::{Context, Result};
use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

pub fn prefix() -> Result<PathBuf> {
    let exe = env::current_exe()?;
    Ok(exe
        .parent()
        .and_then(Path::parent)
        .context("Cannot resolve PickleDE prefix")?
        .to_owned())
}
pub fn program(name: &str) -> PathBuf {
    if name.starts_with("picklede")
        && let Ok(root) = prefix()
    {
        let file = root.join("bin").join(name);
        if executable(&file) {
            return file;
        }
    }
    PathBuf::from(name)
}
pub fn executable(name: &Path) -> bool {
    fs::metadata(name).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}
pub fn available(name: &str) -> bool {
    let file = program(name);
    if file.is_absolute() {
        return executable(&file);
    }
    let Some(paths) = env::var_os("PATH") else {
        return false;
    };
    env::split_paths(&paths).any(|dir| executable(&dir.join(&file)))
}

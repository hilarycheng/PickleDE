//! Fixed-destination polkit helper. Read a bounded document, never a caller's filename.
#[allow(dead_code)]
#[path = "../config.rs"]
mod config;
use anyhow::{Result, ensure};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
};

fn save(path: &Path, uid: u32, data: &[u8]) -> Result<()> {
    let dir = path.parent().unwrap();
    ensure!(config::owned(dir, uid, true) && data.len() <= 8192);
    let v: serde_json::Value = serde_json::from_slice(data)?;
    ensure!(config::valid(&v));
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    f.write_all(data)?;
    f.as_file()
        .set_permissions(fs::Permissions::from_mode(0o644))?;
    f.as_file().sync_all()?;
    f.persist(path)?;
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}
fn main() -> Result<()> {
    ensure!(
        std::env::args_os().len() == 1 && unsafe { libc::getuid() == 0 && libc::geteuid() == 0 }
    );
    let owner = std::env::var("PKEXEC_UID")?.parse::<u32>()?;
    ensure!((1000..u32::MAX).contains(&owner));
    let mut data = Vec::new();
    std::io::stdin().take(8193).read_to_end(&mut data)?;
    ensure!(data.len() <= 8192);
    let mut v: serde_json::Value = serde_json::from_slice(&data)?;
    ensure!(v.is_object());
    v["owner"] = owner.into();
    ensure!(config::valid(&v));
    let path = Path::new(config::PATH);
    let dir = path.parent().unwrap();
    if !dir.exists() {
        fs::create_dir(dir)?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o755))?;
    }
    save(path, 0, &serde_json::to_vec(&v)?)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_snapshot() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("login.json");
        let uid = unsafe { libc::getuid() };
        let mut v = config::defaults();
        for clock in config::CLOCKS {
            v["clock"] = clock.into();
            v["greeting"] = "".into();
            save(&path, uid, v.to_string().as_bytes()).unwrap();
            assert_eq!(config::read(&path, uid), Some(v.clone()));
        }
        assert!(save(&path, uid, b"{}").is_err());
        assert!(save(&path, uid + 1, v.to_string().as_bytes()).is_err());
        assert_eq!(config::read(&path, uid), Some(v));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(config::read(&path, uid).is_none());
    }
}

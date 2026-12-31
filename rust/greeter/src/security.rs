use anyhow::{Result, ensure};
use std::{
    os::{fd::AsRawFd, unix::net::UnixStream},
    path::PathBuf,
};

pub fn peer(socket: &UnixStream) -> Result<u32> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of_val(&cred) as libc::socklen_t;
    ensure!(
        unsafe {
            libc::getsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut cred as *mut libc::ucred).cast(),
                &mut len,
            )
        } == 0
            && cred.pid > 0
    );
    Ok(cred.uid)
}
pub fn dedicated() -> Option<u32> {
    let account = unsafe { libc::getpwnam(c"_greetd".as_ptr()) };
    if account.is_null() {
        None
    } else {
        Some(unsafe { (*account).pw_uid })
    }
}
pub fn fixture() -> Result<Option<PathBuf>> {
    let uid = unsafe { libc::getuid() };
    ensure!(uid != 0 && uid == unsafe { libc::geteuid() });
    if std::env::args().skip(1).eq(["--fixture"]) {
        let root = std::fs::canonicalize(std::env::var("PICKLEDE_GREETER_FIXTURE")?)?;
        ensure!(
            dedicated() != Some(uid)
                && root.starts_with("/tmp")
                && super::config::owned(&root, uid, true)
                && std::env::var_os("GREETD_SOCK").is_none()
        );
        Ok(Some(root))
    } else {
        ensure!(std::env::args().len() == 1 && dedicated() == Some(uid));
        Ok(None)
    }
}
#[cfg(test)]
mod tests {
    use super::super::sessions::parse;
    #[test]
    fn reject_shell_and_hidden() {
        let good = include_str!("../../../session/PickleDE.desktop");
        let parse_entry = |v: &str| parse("PickleDE.desktop", v, |_| true);
        assert!(parse_entry(good).is_some());
        for arg in [
            "sh -c id",
            "/usr/bin/env LD_PRELOAD=/tmp/x /bin/sh",
            "/opt/PickleDE/bin/picklede-session --login;id",
            "%f",
            "/bin/false",
        ] {
            assert!(
                parse_entry(&good.replace("/opt/PickleDE/bin/picklede-session --login", arg))
                    .is_none()
            );
        }
        for key in [
            "Hidden=true",
            "NoDisplay=true",
            "Exec=/bin/sh",
            "Terminal=true",
        ] {
            assert!(parse_entry(&format!("{good}\n{key}")).is_none());
        }
        assert!(parse("PickleDE.desktop", good, |_| false).is_none());
    }
}

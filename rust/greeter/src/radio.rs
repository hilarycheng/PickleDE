use anyhow::{Result, ensure};
use serde_json::Value;
use std::{
    io::{Read, Write},
    os::{
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixStream},
    },
    path::Path,
    time::Duration,
};
#[allow(dead_code)]
#[path = "../../panel/src/radio/stations.rs"]
mod stations;
pub fn name(v: &Value) -> &'static str {
    stations::STATIONS[v["station"].as_u64().unwrap() as usize].name
}
pub fn request(root: Option<&Path>, v: &Value, op: u8) -> Result<bool> {
    ensure!(v["radio"] == true && matches!(op, b'?' | b'P' | b'S'));
    let uid = v["owner"].as_u64().unwrap() as u32;
    let mut s = if let Some(root) = root {
        UnixStream::connect(root.join("radio.sock"))?
    } else {
        UnixStream::connect_addr(&SocketAddr::from_abstract_name(
            format!("picklede-radio-{uid}").as_bytes(),
        )?)?
    };
    ensure!(crate::security::peer(&s)? == uid);
    s.set_read_timeout(Some(Duration::from_secs(4)))?;
    s.set_write_timeout(Some(Duration::from_millis(300)))?;
    s.write_all(&[op])?;
    let mut answer = [0];
    s.read_exact(&mut answer)?;
    ensure!(matches!(answer[0], b'P' | b'S'));
    Ok(answer[0] == b'P')
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disabled_or_arbitrary() {
        let d = tempfile::tempdir().unwrap();
        let mut v = crate::config::defaults();
        assert!(request(Some(d.path()), &v, b'P').is_err());
        v["radio"] = true.into();
        assert!(request(Some(d.path()), &v, b'!').is_err());
        assert_eq!(
            stations::STATIONS
                .iter()
                .filter(|s| s.stream.is_some())
                .count(),
            11
        );
        assert!(stations::STATIONS[..11].iter().all(|s| s.stream.is_some()));
    }
}

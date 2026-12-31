//! One socket-activated request under the player's UID. No desktop, URL or command parser.
use super::{STATIONS, background};
use rustix::net::sockopt::socket_peercred;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::{fd::FromRawFd, unix::net::UnixStream},
    path::Path,
    time::Duration,
};
#[allow(dead_code)]
#[path = "../../../greeter/src/config.rs"]
mod snapshot;

fn player(dir: &Path) -> Result<Option<UnixStream>, crate::Error> {
    let directory = dir.join("picklede-radio");
    if !directory.try_exists()? {
        return Ok(None);
    }
    background::private(&directory)?;
    let socket = UnixStream::connect(directory.join("control"))?;
    if socket_peercred(&socket)?.uid.as_raw() != unsafe { libc::geteuid() } {
        return Err("wrong owner".into());
    }
    socket.set_read_timeout(Some(Duration::from_millis(400)))?;
    socket.set_write_timeout(Some(Duration::from_millis(400)))?;
    Ok(Some(socket))
}

fn status(s: &mut UnixStream, index: usize) -> Result<(), crate::Error> {
    writeln!(
        s,
        "{}",
        json!({"command":["get_property","force-media-title"],"request_id":1})
    )?;
    let mut lines = BufReader::new(s.take(8192)).lines();
    for line in lines.by_ref().take(8) {
        let reply: Value = serde_json::from_str(&line?)?;
        if reply["request_id"] == 1 {
            if reply["data"] == STATIONS[index].name {
                return Ok(());
            }
            break;
        }
    }
    Err("unapproved station".into())
}

pub fn serve() -> Result<(), crate::Error> {
    let mut socket = unsafe { UnixStream::from_raw_fd(0) };
    let who = unsafe { libc::getpwnam(c"_greetd".as_ptr()) };
    if who.is_null() || socket_peercred(&socket)?.uid.as_raw() != unsafe { (*who).pw_uid } {
        return Err("unauthorized caller".into());
    }
    socket.set_read_timeout(Some(Duration::from_secs(1)))?;
    let mut op = [0];
    socket.read_exact(&mut op)?;
    let cfg = snapshot::load();
    let owner = unsafe { libc::geteuid() };
    if cfg["radio"] != true || cfg["owner"] != owner || !matches!(op[0], b'?' | b'P' | b'S') {
        return Err("radio not authorized".into());
    }
    let dir = background::runtime().ok_or("no user runtime")?;
    let i = cfg["station"].as_u64().unwrap() as usize;
    let volume = cfg["volume"].as_i64().unwrap() as i32;
    if STATIONS[i].stream.is_none() {
        return Err("unavailable".into());
    }
    let mut current = player(&dir)?;
    if op[0] == b'P' && current.is_none() {
        // The fixed unit name prevents duplicate players during panel reconnect.
        let child = background::run(&dir, i, volume)?;
        child.wait_check(gio::Cancellable::NONE)?;
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(100));
            if let Ok(Some(s)) = player(&dir) {
                current = Some(s);
                break;
            }
        }
        if current.is_none() {
            return Err("audio unavailable".into());
        }
    }
    let playing = if let Some(mut s) = current {
        status(&mut s, i)?;
        match op[0] {
            b'S' => {
                writeln!(s, "{}", json!({"command":["quit"]}))?;
                false
            }
            b'P' => {
                writeln!(s, "{}", json!({"command":["set_property","volume",volume]}))?;
                true
            }
            _ => true,
        }
    } else {
        false
    };
    socket.write_all(if playing { b"P" } else { b"S" })?;
    Ok(())
}

//! Bounded greetd IPC. No password in the JSON DOM, process arguments or logs.
use crate::{security, sessions::Session};
use anyhow::{Result, bail, ensure};
use memmap2::MmapMut;
use serde_json::{Value, json};
use std::{
    io::{ErrorKind, Read, Write},
    os::unix::net::UnixStream,
    time::{Duration, Instant},
};
use zeroize::Zeroize;

pub struct Secret {
    buf: MmapMut,
    len: usize,
}
impl Secret {
    pub fn new() -> Result<Self> {
        let buf = MmapMut::map_anon(2048)?;
        buf.lock()?;
        Ok(Self { buf, len: 0 })
    }
    pub fn clear(&mut self) {
        self.buf[..].zeroize();
        self.len = 0
    }
    pub fn count(&self) -> usize {
        self.text().chars().count()
    }
    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.buf[..self.len]).unwrap()
    }
    // Keep edits inside the locked buffer. Never make undo copies of passwords.
    pub fn replace(&mut self, start: usize, end: usize, value: &str) {
        let size = self.len - (end - start) + value.len();
        if size > 512 {
            return;
        }
        self.buf.copy_within(end..self.len, start + value.len());
        self.buf[start..start + value.len()].copy_from_slice(value.as_bytes());
        if size < self.len {
            self.buf[size..self.len].zeroize();
        }
        self.len = size;
    }
    #[cfg(test)]
    pub fn push(&mut self, c: char) {
        if !c.is_control() && self.len + c.len_utf8() <= 512 {
            self.len += c.encode_utf8(&mut self.buf[self.len..]).len()
        }
    }
    #[cfg(test)]
    pub fn pop(&mut self) {
        if let Some(c) = self.text().chars().next_back() {
            let n = self.len - c.len_utf8();
            self.buf[n..self.len].zeroize();
            self.len = n
        }
    }
    fn respond(&mut self, s: &mut UnixStream) -> Result<()> {
        let (a, b) = self.buf.split_at_mut(512);
        let mut out = &mut b[..];
        out.write_all(br#"{"type":"post_auth_message_response","response":"#)?;
        serde_json::to_writer(&mut out, std::str::from_utf8(&a[..self.len])?)?;
        out.write_all(b"}")?;
        let n = 1536 - out.len();
        send(s, &b[..n])?;
        self.clear();
        Ok(())
    }
}
impl Drop for Secret {
    fn drop(&mut self) {
        self.clear()
    }
}

fn send(s: &mut UnixStream, data: &[u8]) -> Result<()> {
    s.write_all(&(data.len() as u32).to_ne_bytes())?;
    s.write_all(data)?;
    Ok(())
}
pub enum Reply {
    Pending,
    Denied,
    Started,
}
pub struct Attempt {
    pub socket: UnixStream,
    pub deadline: Instant,
    data: Vec<u8>,
    answered: bool,
    launching: bool,
    selected: Session,
    remaining: u8,
}
impl Attempt {
    pub fn begin(mut socket: UnixStream, uid: u32, user: &str, selected: Session) -> Result<Self> {
        ensure!(security::peer(&socket)? == uid && crate::config::user(user));
        socket.set_nonblocking(true)?;
        send(
            &mut socket,
            json!({"type":"create_session","username":user})
                .to_string()
                .as_bytes(),
        )?;
        Ok(Self {
            socket,
            deadline: Instant::now() + Duration::from_secs(30),
            data: Vec::new(),
            answered: false,
            launching: false,
            selected,
            remaining: 32,
        })
    }
    pub fn cancel(&mut self) {
        if !self.launching {
            let _ = send(&mut self.socket, br#"{"type":"cancel_session"}"#);
        }
    }
    pub fn poll(
        &mut self,
        key: &mut Secret,
        current: impl FnOnce(&Session) -> bool,
    ) -> Result<Reply> {
        ensure!(Instant::now() < self.deadline && self.remaining > 0);
        let mut bytes = [0; 4096];
        loop {
            let goal = if self.data.len() < 4 {
                4
            } else {
                let len = u32::from_ne_bytes(self.data[..4].try_into()?) as usize;
                ensure!((1..=16384).contains(&len));
                len + 4
            };
            if self.data.len() == goal {
                break;
            }
            let n = (goal - self.data.len()).min(4096);
            match self.socket.read(&mut bytes[..n]) {
                Ok(0) => bail!("disconnected"),
                Ok(n) => self.data.extend_from_slice(&bytes[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(Reply::Pending),
                Err(e) => return Err(e.into()),
            }
        }
        self.remaining -= 1;
        let value: Value = serde_json::from_slice(&self.data[4..])?;
        self.data.clear();
        match value["type"].as_str() {
            Some("error") if value["error_type"] == "auth_error" && !self.launching => {
                return Ok(Reply::Denied);
            }
            Some("auth_message") if !self.launching => match value["auth_message_type"].as_str() {
                Some("info" | "error") => send(
                    &mut self.socket,
                    br#"{"type":"post_auth_message_response","response":null}"#,
                )?,
                Some("secret") if !self.answered && key.len > 0 => {
                    key.respond(&mut self.socket)?;
                    self.answered = true;
                }
                _ => bail!("unsupported prompt"),
            },
            Some("success") if self.launching => return Ok(Reply::Started),
            Some("success") if self.answered && current(&self.selected) => {
                send(&mut self.socket,json!({"type":"start_session","cmd":self.selected.cmd,"env":["XDG_SESSION_TYPE=wayland"]}).to_string().as_bytes())?;
                self.launching = true;
            }
            _ => bail!("unexpected response"),
        }
        Ok(Reply::Pending)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_bypass_or_expired_login() {
        let mut key = Secret::new().unwrap();
        key.push('漢');
        key.pop();
        assert_eq!(key.count(), 0);
        let (a, mut b) = UnixStream::pair().unwrap();
        let mut x = Attempt::begin(
            a,
            unsafe { libc::getuid() },
            "fixture",
            Session {
                id: String::new(),
                name: String::new(),
                cmd: vec![],
            },
        )
        .unwrap();
        send(&mut b, br#"{"type":"success"}"#).unwrap();
        assert!(x.poll(&mut key, |_| true).is_err());
        x.deadline = Instant::now();
        assert!(x.poll(&mut key, |_| true).is_err());
        drop(b);
        x.deadline = Instant::now() + Duration::from_secs(1);
        assert!(x.poll(&mut key, |_| true).is_err());
    }
}

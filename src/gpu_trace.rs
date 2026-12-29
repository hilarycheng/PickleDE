//! One optional, nonblocking observer. The IPC worker owns its connection.
#[path = "../rust/display_trace.rs"]
mod wire;
use smithay::reexports::rustix::{
    io::Errno,
    net::{SendFlags, send},
};
use std::{cell::RefCell, net::Shutdown, os::unix::net::UnixStream, sync::Weak};
pub(crate) use wire::Op;

struct Trace {
    peer: Weak<UnixStream>,
    sequence: u16,
}

thread_local! {
    static TRACE: RefCell<Option<Trace>> = const { RefCell::new(None) };
}

fn write(peer: &UnixStream, data: &[u8]) -> Result<usize, Errno> {
    send(peer, data, SendFlags::DONTWAIT | SendFlags::NOSIGNAL)
}

pub(crate) fn attach(peer: Weak<UnixStream>, locked: bool) {
    let Some(client) = peer.upgrade() else { return };
    TRACE.with_borrow_mut(|slot| {
        if locked || slot.as_ref().is_some_and(|s| s.peer.strong_count() != 0) {
            let _ = write(&client, b"error compositor trace unavailable\n");
        } else if write(&client, wire::HELLO) == Ok(wire::HELLO.len()) {
            *slot = Some(Trace { peer, sequence: 0 });
            return;
        }
        let _ = client.shutdown(Shutdown::Both);
    });
}

pub(crate) fn stop() {
    if let Some(trace) = TRACE.take()
        && let Some(client) = trace.peer.upgrade()
    {
        let _ = client.shutdown(Shutdown::Both);
    }
}

#[inline]
pub(crate) fn mark(op: Op) {
    record(op, 0, 0);
}

#[inline]
pub(crate) fn record(op: Op, crtc: u32, slot: u8) {
    TRACE.with_borrow_mut(|observer| {
        let Some(trace) = observer else { return };
        let Some(peer) = trace.peer.upgrade() else {
            *observer = None;
            return;
        };
        let mut event = [0u8; wire::SIZE];
        event[..8].copy_from_slice(&pangocairo::glib::monotonic_time().to_le_bytes());
        event[8..12].copy_from_slice(&crtc.to_le_bytes());
        event[12..14].copy_from_slice(&trace.sequence.to_le_bytes());
        event[14] = op as u8;
        event[15] = slot;
        trace.sequence = trace.sequence.wrapping_add(1);
        match write(&peer, &event) {
            Ok(wire::SIZE) | Err(Errno::AGAIN | Errno::INTR) => {}
            _ => {
                // Never retry a partial frame or block rendering on the recorder.
                let _ = peer.shutdown(Shutdown::Both);
                *observer = None;
            }
        }
    });
}

//! Read only fixed operation identifiers from the current PickleDE control connection.
#[path = "../../../display_trace.rs"]
mod wire;
use anyhow::{Context, Result, ensure};
use gio::prelude::*;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::VecDeque,
    env,
    io::{Read, Write},
    os::fd::AsRawFd,
    path::PathBuf,
    rc::Rc,
};

const CAPACITY: usize = 65_536;

#[derive(Clone, Copy)]
struct Event {
    us: i64,
    crtc: u32,
    sequence: u16,
    op: u8,
    slot: u8,
}

#[derive(Default)]
struct History {
    events: VecDeque<Event>,
    gap: u64,
    evicted: u64,
    ended: bool,
}

impl History {
    fn push(&mut self, raw: &[u8], now: i64) -> bool {
        let event = Event {
            us: i64::from_le_bytes(raw[..8].try_into().unwrap()),
            crtc: u32::from_le_bytes(raw[8..12].try_into().unwrap()),
            sequence: u16::from_le_bytes(raw[12..14].try_into().unwrap()),
            op: raw[14],
            slot: raw[15],
        };
        if event.us <= 0
            || event.us > now
            || event.slot > 1
            || event.op as usize >= wire::NAMES.len()
        {
            return false;
        }
        if let Some(last) = self.events.back() {
            if event.us < last.us {
                return false;
            }
            self.gap += event.sequence.wrapping_sub(last.sequence.wrapping_add(1)) as u64;
        } else {
            self.gap = u64::from(event.sequence);
        }
        if self.events.len() == CAPACITY {
            self.events.pop_front();
            self.evicted += 1;
        }
        self.events.push_back(event);
        true
    }

    fn summary(&self, trigger: i64, until: i64) -> Value {
        let start = self
            .events
            .partition_point(|v| v.us < trigger - super::BEFORE);
        let middle = self.events.partition_point(|v| v.us < trigger);
        let end = self.events.partition_point(|v| v.us <= until);
        let mut counts = [0u32; wire::NAMES.len()];
        let mut samples = Vec::new();
        let stride = (end - start).div_ceil(96).max(1);
        for index in start..end {
            let e = self.events[index];
            let op = e.op as usize;
            counts[op] += 1;
            // Keep the trigger neighborhood, regular samples and all operation types.
            if counts[op] == 1
                || (index - start) % stride == 0
                || index.abs_diff(middle) < 128
                || index + 1 == end
            {
                samples
                    .push(json!({"mono_us":e.us,"op":wire::NAMES[op],"crtc":e.crtc,"slot":e.slot}));
            }
        }
        let mut totals = json!({});
        for (name, count) in wire::NAMES.iter().zip(counts) {
            if count > 0 {
                totals[*name] = json!(count);
            }
        }
        json!({
            "disconnected":self.ended, "sequence_gaps_since_start":self.gap,
            "evicted_since_start":self.evicted, "before_count":middle-start, "after_count":end-middle,
            "counts":totals, "samples":samples
        })
    }
}

pub(super) struct Observer {
    history: Rc<RefCell<History>>,
    source: Option<glib::SourceId>,
}

impl Observer {
    pub(super) fn attach(session: bool) -> Result<Self> {
        let display = env::var("WAYLAND_DISPLAY")
            .context("Open a PickleDE session for compositor tracing")?;
        let runtime =
            PathBuf::from(env::var_os("XDG_RUNTIME_DIR").context("Missing runtime directory")?);
        ensure!(
            runtime.is_absolute() && !display.is_empty() && !display.contains('/'),
            "Invalid display name"
        );
        let client = gio::SocketClient::new();
        client.set_enable_proxy(false);
        client.set_timeout(2);
        let address = gio::UnixSocketAddress::new(&runtime.join(format!("{display}.ctl")));
        let conn =
            gio::prelude::SocketClientExt::connect(&client, &address, gio::Cancellable::NONE)?;
        conn.output_stream()
            .into_write()
            .write_all(b"watch gpu-trace\n")?;
        let mut hello = [0; wire::HELLO.len()];
        conn.input_stream().into_read().read_exact(&mut hello)?;
        ensure!(
            hello == wire::HELLO,
            "Compositor trace unsupported, busy or locked"
        );
        conn.socket().set_blocking(false);
        let history = Rc::new(RefCell::new(History::default()));
        let events = history.clone();
        let mut buf = [0; 8192];
        let mut used = 0;
        let source = glib::unix_fd_add_local(
            conn.socket().as_raw_fd(),
            glib::IOCondition::IN | glib::IOCondition::HUP | glib::IOCondition::ERR,
            move |_, _| {
                let mut history = events.borrow_mut();
                match conn
                    .socket()
                    .receive(&mut buf[used..], gio::Cancellable::NONE)
                {
                    Ok(n) if n > 0 => {
                        used += n;
                        let now = glib::monotonic_time();
                        let consumed = used - used % wire::SIZE;
                        if buf[..consumed]
                            .chunks_exact(wire::SIZE)
                            .all(|v| history.push(v, now))
                        {
                            buf.copy_within(consumed..used, 0);
                            used -= consumed;
                            return glib::ControlFlow::Continue;
                        }
                    }
                    Err(e) if e.matches(gio::IOErrorEnum::WouldBlock) => {
                        return glib::ControlFlow::Continue;
                    }
                    _ => {}
                }
                history.ended = true;
                super::notify(session, b'J');
                eprintln!("Compositor trace ended. Journal capture continues.");
                glib::ControlFlow::Break
            },
        );
        eprintln!("Compositor tracing active until lock or disconnect.");
        Ok(Self {
            history,
            source: Some(source),
        })
    }

    pub(super) fn summary(&self, trigger: i64, until: i64) -> Value {
        self.history.borrow().summary(trigger, until)
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        if !self.history.borrow().ended
            && let Some(source) = self.source.take()
        {
            source.remove();
        }
    }
}

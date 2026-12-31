//! Local consent policy only. This module cannot create a stream or inject input.
//! A future portal adapter must authenticate callers before assigning these IDs.
use std::{
    collections::HashMap,
    num::NonZeroU64,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

const MAX_SESSIONS: usize = 16;
const PROMPT_LIMIT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Session {
    pub owner: NonZeroU64,
    pub handle: NonZeroU64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Output(usize),
    Window(crate::tree::Id),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Devices {
    pub keyboard: bool,
    pub pointer: bool,
}

impl Devices {
    fn includes(self, requested: Self) -> bool {
        (!requested.keyboard || self.keyboard) && (!requested.pointer || self.pointer)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub session: Session,
    pub source: Source,
    pub devices: Devices,
}

struct Entry {
    request: Request,
    // The registry holds the only strong reference. Removal invalidates every handle.
    lifetime: Arc<()>,
    deadline: Option<Instant>,
}

pub struct Prompt {
    request: Request,
    lifetime: Weak<()>,
}

impl Prompt {
    pub fn request(&self) -> Request {
        self.request
    }
}

pub struct Grant {
    approved: Request,
    lifetime: Weak<()>,
}

impl Grant {
    pub fn allows(&self, operation: Request) -> bool {
        self.approved.session == operation.session
            && self.approved.source == operation.source
            && self.approved.devices.includes(operation.devices)
            && self.lifetime.strong_count() != 0
    }
}

#[derive(Default)]
pub struct Sessions {
    outputs: usize,
    entries: HashMap<Session, Entry>,
}

impl Sessions {
    pub(crate) fn enable(&mut self, outputs: usize) {
        if self.outputs != outputs {
            self.entries.clear();
            self.outputs = outputs;
        }
    }

    pub fn begin(&mut self, request: Request) -> Option<Prompt> {
        self.begin_at(request, Instant::now())
    }

    fn begin_at(&mut self, request: Request, now: Instant) -> Option<Prompt> {
        // A window must never silently expand to a monitor.
        let Source::Output(output) = request.source else {
            return None;
        };
        self.expire(now);
        if output >= self.outputs
            || self.entries.len() >= MAX_SESSIONS
            || self.entries.contains_key(&request.session)
        {
            return None;
        }
        let entry = Entry {
            request,
            lifetime: Arc::new(()),
            deadline: Some(now.checked_add(PROMPT_LIMIT)?),
        };
        let prompt = Prompt {
            request,
            lifetime: Arc::downgrade(&entry.lifetime),
        };
        self.entries.insert(request.session, entry);
        Some(prompt)
    }

    // Only a local decision can complete this specific pending prompt.
    // None rejects the request. An empty device set permits viewing only.
    pub fn decide(&mut self, prompt: &Prompt, decision: Option<Devices>) -> Option<Grant> {
        self.decide_at(prompt, decision, Instant::now())
    }

    fn decide_at(
        &mut self,
        prompt: &Prompt,
        decision: Option<Devices>,
        now: Instant,
    ) -> Option<Grant> {
        let key = prompt.request.session;
        let entry = self.entries.get_mut(&key)?;
        if !prompt.lifetime.ptr_eq(&Arc::downgrade(&entry.lifetime)) {
            return None;
        }
        let deadline = entry.deadline?;
        let Some(devices) =
            decision.filter(|d| now < deadline && entry.request.devices.includes(*d))
        else {
            self.entries.remove(&key);
            return None;
        };
        entry.deadline = None;
        // A stale prompt cannot keep an abandoned active grant alive.
        entry.lifetime = Arc::new(());
        Some(Grant {
            approved: Request {
                devices,
                ..entry.request
            },
            lifetime: Arc::downgrade(&entry.lifetime),
        })
    }

    pub fn stop(&mut self, session: Session) -> bool {
        self.entries.remove(&session).is_some()
    }

    pub fn owner_lost(&mut self, owner: NonZeroU64) {
        self.entries.retain(|session, _| session.owner != owner);
    }

    pub(crate) fn expire(&mut self, now: Instant) {
        self.entries.retain(|_, entry| {
            Arc::weak_count(&entry.lifetime) != 0
                && entry.deadline.is_none_or(|deadline| now < deadline)
        });
    }
}

#[cfg(test)]
#[path = "../tests/hard_rules/sharing.rs"]
mod tests;

use super::*;
use crate::ServerState;
use smithay::reexports::wayland_server::Display;

const VIEW: Devices = Devices {
    keyboard: false,
    pointer: false,
};
const KEYS: Devices = Devices {
    keyboard: true,
    pointer: false,
};
const POINTER: Devices = Devices {
    keyboard: false,
    pointer: true,
};
const BOTH: Devices = Devices {
    keyboard: true,
    pointer: true,
};

fn request(owner: u64, handle: u64, output: usize) -> Request {
    Request {
        session: Session {
            owner: owner.try_into().unwrap(),
            handle: handle.try_into().unwrap(),
        },
        source: Source::Output(output),
        devices: VIEW,
    }
}

fn registry() -> Sessions {
    let mut sessions = Sessions::default();
    sessions.enable(2);
    sessions
}

#[test]
fn sh01_deny_cancel_and_replay_never_approve_a_later_request() {
    let mut sessions = Sessions::default();
    let a = request(1, 1, 0);
    assert!(sessions.begin(a).is_none());
    sessions.enable(2);
    let first = sessions.begin(a).unwrap();
    assert_eq!(first.request(), a);
    assert!(sessions.begin(a).is_none());
    assert!(sessions.decide(&first, None).is_none());
    let pending = sessions.begin(a).unwrap();
    assert!(sessions.decide(&first, Some(VIEW)).is_none());
    assert!(!sessions.stop(request(2, 1, 0).session));
    assert!(sessions.stop(a.session));
    let latest = sessions.begin(a).unwrap();
    assert!(sessions.decide(&pending, Some(VIEW)).is_none());
    let grant = sessions.decide(&latest, Some(VIEW)).unwrap();
    assert!(sessions.decide(&latest, Some(VIEW)).is_none());
    assert!(sessions.begin(a).is_none());
    assert!(grant.allows(a));
    assert!(sessions.stop(a.session));
    let next = sessions.begin(a).unwrap();
    let replacement = sessions.decide(&next, Some(VIEW)).unwrap();
    assert!(!grant.allows(a));
    assert!(replacement.allows(a));
    drop(sessions);
    assert!(!replacement.allows(a));
}

#[test]
fn sh02_prompt_deadline_is_strict_even_before_idle_cleanup() {
    let mut sessions = registry();
    let a = request(1, 1, 0);
    let start = Instant::now();
    let deadline = start + Duration::from_secs(30);
    let late = sessions.begin_at(a, start).unwrap();
    assert!(sessions.decide_at(&late, Some(VIEW), deadline).is_none());
    let old = sessions.begin_at(a, start).unwrap();
    sessions.expire(deadline);
    assert!(!sessions.stop(a.session));
    let fresh = sessions.begin_at(a, deadline).unwrap();
    assert!(sessions.decide_at(&old, Some(VIEW), deadline).is_none());
    let grant = sessions
        .decide_at(&fresh, Some(VIEW), deadline + Duration::from_secs(29))
        .unwrap();
    sessions.expire(deadline + Duration::from_secs(31));
    assert!(grant.allows(a));
}

#[test]
fn sh03_concurrent_sessions_are_bound_to_owner_source_and_devices() {
    let mut sessions = registry();
    let a = Request {
        devices: BOTH,
        ..request(1, 1, 0)
    };
    let b = Request {
        devices: BOTH,
        ..request(2, 1, 1)
    };
    let p = sessions.begin(a).unwrap();
    let q = sessions.begin(b).unwrap();
    let right = sessions.decide(&q, Some(POINTER)).unwrap();
    let left = sessions.decide(&p, Some(KEYS)).unwrap();
    assert!(left.allows(Request { devices: KEYS, ..a }));
    assert!(!left.allows(Request {
        devices: POINTER,
        ..a
    }));
    assert!(right.allows(Request {
        devices: POINTER,
        ..b
    }));
    assert!(!right.allows(Request { devices: KEYS, ..b }));
    assert!(!left.allows(a));
    assert!(left.allows(request(1, 1, 0)));
    for other in [
        request(2, 1, 0),
        request(1, 2, 0),
        request(1, 1, 1),
        request(2, 1, 1),
    ] {
        assert!(!left.allows(other));
    }
    let pending = sessions.begin(request(1, 2, 1)).unwrap();
    sessions.owner_lost(a.session.owner);
    assert!(!left.allows(request(1, 1, 0)));
    assert!(sessions.decide(&pending, Some(VIEW)).is_none());
    assert!(right.allows(request(2, 1, 1)));
    assert!(sessions.stop(b.session));
    assert!(!right.allows(request(2, 1, 1)));
}

#[test]
fn sh04_no_window_fallback_no_device_escalation_and_bounded_pending_work() {
    let mut sessions = registry();
    let a = request(1, 1, 0);
    assert!(
        sessions
            .begin(Request {
                source: Source::Window(1),
                ..a
            })
            .is_none()
    );
    assert!(sessions.begin(request(1, 1, 2)).is_none());
    let pending = sessions.begin(a).unwrap();
    assert!(sessions.decide(&pending, Some(KEYS)).is_none());
    assert!(sessions.decide(&pending, Some(VIEW)).is_none());
    let mut pending: Vec<_> = (1..=16)
        .map(|n| sessions.begin(request(1, n, 0)).unwrap())
        .collect();
    assert!(sessions.begin(request(1, 17, 0)).is_none());
    let grant = sessions.decide(&pending[0], Some(VIEW)).unwrap();
    assert!(!grant.allows(Request {
        devices: POINTER,
        ..a
    }));
    assert!(!grant.allows(Request { devices: KEYS, ..a }));
    assert!(sessions.begin(request(1, 17, 0)).is_none());
    drop(grant);
    let next = sessions.begin(a).unwrap();
    assert!(sessions.decide(&pending[0], Some(VIEW)).is_none());
    pending.pop();
    sessions.expire(Instant::now());
    assert_eq!(sessions.entries.len(), 15);
    assert!(sessions.decide(&next, Some(VIEW)).is_some());
}

#[test]
fn sh05_lock_stop_and_output_change_revoke_pending_and_active_sessions() {
    for action in ["lock", "stop", "resize"] {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        let a = request(1, 1, 0);
        assert!(state.access.sessions.begin(a).is_none());
        state.command("share start").unwrap();
        let p = state.access.sessions.begin(a).unwrap();
        let grant = state.access.sessions.decide(&p, Some(VIEW)).unwrap();
        let q = state.access.sessions.begin(request(2, 1, 0)).unwrap();
        assert!(grant.allows(a));
        match action {
            "lock" => state.isolate(),
            "stop" => state.command("share stop").unwrap(),
            _ => state.outputs(2, false).unwrap(),
        }
        assert!(!grant.allows(a));
        assert!(state.access.sessions.decide(&q, Some(VIEW)).is_none());
        assert!(state.access.sessions.begin(a).is_none());
        if action == "lock" {
            assert!(state.command("share start").is_err());
        } else {
            state.command("share start").unwrap();
            assert!(!grant.allows(a));
            assert!(state.access.sessions.decide(&q, Some(VIEW)).is_none());
        }
    }
}

#[test]
fn sh06_stopping_one_share_preserves_its_sibling_and_never_reuses_consent() {
    let mut sessions = registry();
    let a = request(1, 1, 0);
    let b = request(1, 2, 0);
    let first = sessions.begin(a).unwrap();
    let second = sessions.begin(b).unwrap();
    let left = sessions.decide(&first, Some(VIEW)).unwrap();
    let right = sessions.decide(&second, Some(VIEW)).unwrap();
    assert!(sessions.stop(a.session));
    assert!(!sessions.stop(a.session));
    assert!(!left.allows(a));
    assert!(right.allows(b));
    let pending = sessions.begin(a).unwrap();
    sessions = Sessions::default();
    sessions.enable(2);
    let replacement = sessions.begin(a).unwrap();
    assert!(!right.allows(b));
    assert!(sessions.decide(&pending, Some(VIEW)).is_none());
    assert!(sessions.decide(&replacement, Some(VIEW)).unwrap().allows(a));
}

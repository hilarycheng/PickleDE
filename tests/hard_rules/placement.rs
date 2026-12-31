use super::*;
use serde_json::json;
use smithay::reexports::wayland_server::Display;

#[test]
fn real_process_ancestry_requires_live_owner_and_matching_start_time() {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
    };
    let mut child = Command::new("/usr/bin/python3")
        .args(["-I","-c", "import os,signal\nsignal.alarm(5)\npid=os.fork()\nif pid: os.waitpid(pid,0)\nelse:\n signal.alarm(5)\n print(os.getpid(),flush=True)\n os.read(0,1)"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let leaf = line.trim().parse().unwrap();
    let pid = std::process::id();
    let started = process_parent(pid).unwrap().1;
    let d = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&d.handle()).unwrap();
    state.config.apply_app_workspaces(BTreeMap::from([(
        "parent".into(),
        json!({"workspace":10,"lock":true}),
    )]));
    state.place_app(1, "parent".into(), None, None, Some(pid), None);
    state.placement.owners.insert(1, (pid, started + 1));
    assert_eq!(state.placement.parent_window(leaf), None);
    state.placement.owners.insert(1, (pid, started));
    for (id, process) in [(2, child.id()), (3, leaf)] {
        let parent = state.placement.parent_window(process);
        assert_eq!(parent, Some(1));
        state.place_app(id, "other".into(), None, parent, Some(process), None);
        assert_eq!(state.desktop.locate(id), Some(9));
        assert!(state.placement.group(id).unwrap().locked);
    }
    state.placement.members.remove(&1);
    assert_eq!(state.placement.parent_window(leaf), None);
    assert!(child.wait().unwrap().success());
}

#[test]
fn every_workspace_and_monitor_preserves_existing_members_on_new_rules() {
    let d = Display::<ServerState>::new().unwrap();
    for monitor in 1..=4 {
        for ws in 1..=10 {
            let mut s = ServerState::new(&d.handle()).unwrap();
            s.outputs(4, false).unwrap();
            s.config.apply_app_workspaces(BTreeMap::from([(
                "app".into(),
                json!({"workspace":ws,"monitor":format!("HEADLESS-{monitor}")}),
            )]));
            s.place_app(1, "app".into(), None, None, None, None);
            assert_eq!(s.desktop.locate(1), Some(ws - 1));
            assert_eq!(s.desktop.assigned[ws - 1], monitor - 1);
            s.config.apply_app_workspaces(BTreeMap::from([(
                "app".into(),
                json!({"workspace":ws%10+1,"children":false}),
            )]));
            s.place_app(2, "app".into(), None, None, None, None);
            assert_eq!(s.desktop.locate(1), Some(ws - 1));
            assert_eq!(s.desktop.locate(2), Some(ws % 10));
            assert_eq!(s.placement.group(2).unwrap().track_children, Some(false));
        }
    }
}

#[test]
fn steam_fallback_never_guesses_between_owners_or_overrides_opt_out() {
    let d = Display::<ServerState>::new().unwrap();
    for children in [true, false] {
        let mut s = ServerState::new(&d.handle()).unwrap();
        s.config.apply_app_workspaces(BTreeMap::from([(
            "Steam".into(),
            json!({"workspace":4,"children":children}),
        )]));
        s.place_app(1, "Steam".into(), None, None, None, None);
        let expected = children.then_some(s.placement.members[&1]);
        for app in ["steam_app_42", "steamwebhelper"] {
            assert_eq!(s.placement.related(app, None, &[]), expected);
        }
        s.place_app(2, "com.valvesoftware.Steam".into(), None, None, None, None);
        assert_eq!(s.placement.related("steam_app_42", None, &[]), None);
    }
}

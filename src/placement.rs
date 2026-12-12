use crate::{
    OUTPUT_SIZE, ServerState,
    desktop::{MAX_OUTPUTS, number},
    tree::{Id, Rect},
};
use serde::Deserialize;
use smithay::{
    reexports::wayland_server::Resource,
    wayland::{
        compositor::with_states,
        shell::xdg::{ToplevelSurface, XdgToplevelSurfaceData},
    },
};
use std::collections::{BTreeMap, HashMap};

#[derive(Default, Clone, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub app_id: String,
    pub workspace: Option<usize>,
    pub output: Option<usize>,
    pub region: Option<String>,
    #[serde(default)]
    pub floating: bool,
    #[serde(default)]
    pub fullscreen: bool,
    #[serde(default)]
    pub lock: bool,
}
impl Rule {
    pub fn matches(&self, app: &str) -> bool {
        self.app_id
            .strip_suffix('*')
            .map_or_else(|| self.app_id == app, |prefix| app.starts_with(prefix))
    }
    pub fn validate(&self, regions: &BTreeMap<String, [i32; 4]>) -> Result<(), String> {
        if self.app_id.is_empty()
            || self.workspace.is_some_and(|w| !(1..=10).contains(&w))
            || self.output.is_some_and(|i| !(1..=MAX_OUTPUTS).contains(&i))
            || self
                .region
                .as_ref()
                .is_some_and(|s| !regions.contains_key(s))
        {
            return Err(format!("invalid placement for {}", self.app_id));
        }
        Ok(())
    }

    pub fn launch(options: &[&str]) -> Result<Self, String> {
        let mut rule = Self {
            app_id: "*".into(),
            ..Self::default()
        };
        for opt in options {
            match opt.split_once('=') {
                Some(("workspace", w)) => rule.workspace = Some(number(w, 10)? + 1),
                Some(("output", n)) => rule.output = Some(number(n, MAX_OUTPUTS)? + 1),
                Some(("region", name)) => rule.region = Some(name.into()),
                None if *opt == "lock" => rule.lock = true,
                None if *opt == "floating" => rule.floating = true,
                None if *opt == "fullscreen" => rule.fullscreen = true,
                _ => return Err(format!("unknown launch option {opt}")),
            }
        }
        Ok(rule)
    }
}

pub fn region([x, y, w, h]: [i32; 4]) -> Result<Rect, String> {
    if x < 0
        || y < 0
        || w < 1
        || h < 1
        || x.saturating_add(w) > OUTPUT_SIZE.0
        || y.saturating_add(h) > OUTPUT_SIZE.1
    {
        return Err("region must fit inside one output".into());
    }
    Ok(Rect::new((x, y).into(), (w, h).into()))
}

#[derive(Default)]
pub struct Placement {
    pub members: BTreeMap<Id, Id>,
    pub groups: BTreeMap<Id, Group>,
    pub launches: HashMap<u32, Id>,
    next: Id,
}

#[derive(Debug)]
pub struct Group {
    pub workspace: usize,
    pub region: Option<Rect>,
    pub locked: bool,
    pub output_lock: bool,
    pub app: String,
    pub launch: Option<Rule>,
}

impl Placement {
    pub fn group(&self, id: Id) -> Option<&Group> {
        self.groups.get(self.members.get(&id)?)
    }
    fn add(&mut self, group: Group) -> Id {
        self.next += 1;
        self.groups.insert(self.next, group);
        self.next
    }
    pub fn prune(&mut self) {
        self.groups.retain(|g, _| {
            self.members
                .values()
                .chain(self.launches.values())
                .any(|id| id == g)
        });
    }

    pub fn related(&self, app: &str, parent: Option<Id>, process: &[u32]) -> Option<Id> {
        if let Some(group) = parent.and_then(|id| self.members.get(&id)) {
            return Some(*group);
        }
        if let Some(group) = process.iter().find_map(|p| self.launches.get(p)) {
            return Some(*group);
        }
        let lower = app.to_ascii_lowercase();
        if lower.starts_with("steam_app_") || lower == "steamwebhelper" {
            let mut steam = self.groups.iter().filter(|(_, g)| {
                matches!(
                    g.app.to_ascii_lowercase().as_str(),
                    "steam" | "com.valvesoftware.steam"
                )
            });
            let (&group, _) = steam.next()?;
            if steam.next().is_none() {
                return Some(group);
            }
        }
        None
    }
}

pub fn metadata(surface: &ToplevelSurface) -> (String, String) {
    with_states(surface.wl_surface(), |states| {
        let role = states
            .data_map
            .get::<XdgToplevelSurfaceData>()
            .unwrap()
            .lock()
            .unwrap();
        (
            role.app_id.clone().unwrap_or_default(),
            role.title.clone().unwrap_or_default(),
        )
    })
}

// Follow only the process IDs of clients connected to this server, without reading command lines.
fn process_chain(mut pid: u32) -> Vec<u32> {
    let mut ids = Vec::new();
    for _ in 0..24 {
        if pid <= 1 || ids.contains(&pid) {
            break;
        }
        ids.push(pid);
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            break;
        };
        let Some((_, info)) = stat.rsplit_once(") ") else {
            break;
        };
        let mut fields = info.split_whitespace().skip(1);
        let Some(parent) = fields.next().and_then(|s| s.parse().ok()) else {
            break;
        };
        if let Some(pgrp) = fields.next().and_then(|s| s.parse().ok()) {
            if pgrp != parent && pgrp > 1 {
                ids.push(pgrp)
            }
        }
        pid = parent;
    }
    ids
}

impl ServerState {
    pub fn prune_launches(&mut self) {
        use smithay::reexports::rustix::process::{Pid, test_kill_process_group};
        let before = self.placement.launches.len();
        self.placement.launches.retain(|&leader, _| {
            // Each launch creates a private process group. Signal zero only checks existence.
            self.children.iter().any(|child| child.id() == leader)
                || Pid::from_raw(leader as i32)
                    .is_some_and(|pgid| test_kill_process_group(pgid).is_ok())
        });
        if self.placement.launches.len() != before {
            self.placement.prune();
        }
    }

    fn make_group(&mut self, rule: &Rule, app: String, launch: bool) -> Id {
        let mut ws = rule.workspace.map_or(self.desktop.active, |w| w - 1);
        if let Some(index) = rule
            .output
            .map(|i| i - 1)
            .filter(|i| *i < self.desktop.visible.len())
        {
            if rule.workspace.is_none() {
                ws = self.desktop.visible[index]
            }
        }
        let rect = rule
            .region
            .as_ref()
            .and_then(|name| self.config.regions.get(name))
            .and_then(|r| region(*r).ok());
        self.placement.add(Group {
            workspace: ws,
            region: rect,
            locked: rule.lock,
            output_lock: rule.lock && rule.output.is_some(),
            app,
            launch: launch.then(|| rule.clone()),
        })
    }

    pub fn place(&mut self, id: Id, top: &ToplevelSurface) {
        let (app, _) = metadata(top);
        let parent = top.parent().and_then(|root| {
            self.windows
                .iter()
                .find(|(_, w)| w.wl_surface() == &root)
                .map(|(i, _)| *i)
        });
        let same_client = self
            .windows
            .iter()
            .find(|(_, w)| w.client() == top.client())
            .map(|(i, _)| *i);
        let pid = top
            .wl_surface()
            .client()
            .and_then(|c| c.get_credentials(&self.handle).ok())
            .map(|c| c.pid as u32);
        self.place_app(id, app, parent, parent.or(same_client), pid);
    }
    pub fn place_app(
        &mut self,
        id: Id,
        app: String,
        parent: Option<Id>,
        related: Option<Id>,
        pid: Option<u32>,
    ) {
        let process = pid
            .filter(|_| !self.placement.launches.is_empty())
            .map(process_chain)
            .unwrap_or_default();
        let mut rule = self
            .config
            .rules
            .iter()
            .find(|r| r.matches(&app))
            .cloned()
            .unwrap_or_default();
        let group = self
            .placement
            .related(&app, related, &process)
            .unwrap_or_else(|| self.make_group(&rule, app.clone(), false));
        let g = self.placement.groups.get_mut(&group).unwrap();
        if g.app.is_empty() {
            g.app = app
        }
        if let Some(choice) = g.launch.take() {
            rule.floating |= choice.floating;
            rule.fullscreen |= choice.fullscreen;
            rule.output = choice.output;
        } else if self.placement.members.values().any(|i| *i == group) {
            rule.output = None;
        }
        let ws = g.workspace;
        self.placement.members.insert(id, group);
        if let Some(output) = rule
            .output
            .map(|i| i - 1)
            .filter(|i| *i < self.desktop.visible.len())
        {
            let occupied = self.desktop.visible[output];
            if !self.placement.groups.iter().any(|(k, g)| {
                *k != group && g.output_lock && (g.workspace == ws || g.workspace == occupied)
            }) {
                self.desktop.move_workspace(ws, output)
            }
        }
        let space = &mut self.desktop.spaces[ws];
        space.insert(id);
        if rule.floating || parent.is_some() {
            space.float_window(id, Rect::from_size(OUTPUT_SIZE.into()))
        }
        if rule.fullscreen {
            space.set_fullscreen(id, true)
        }
    }

    pub fn can_exchange(&self, ws: usize, output: usize) -> bool {
        let other = self.desktop.visible[output];
        ws == other
            || !self
                .placement
                .groups
                .values()
                .any(|g| g.output_lock && (g.workspace == ws || g.workspace == other))
    }
}

impl ServerState {
    pub fn placement_command(&mut self, words: &[&str], text: &str) -> Result<bool, String> {
        match words {
            ["launch", ..] => {
                let (params, exe) = text
                    .split_once(" -- ")
                    .ok_or("expected launch OPTIONS -- PROGRAM")?;
                let args = crate::config::argv(exe)?;
                self.reap();
                if self.children.len() >= 256 || self.placement.launches.len() >= 256 {
                    return Err("too many running programs".into());
                }
                let options: Vec<_> = params.split_whitespace().skip(1).collect();
                let group = if options == ["inherit"] {
                    let id = self.desktop.current().focus.ok_or("no focused window")?;
                    self.placement.members[&id]
                } else {
                    let rule = Rule::launch(&options)?;
                    rule.validate(&self.config.regions)?;
                    if rule.output.is_some_and(|i| i > self.desktop.visible.len()) {
                        return Err("output unavailable".into());
                    }
                    self.make_group(&rule, String::new(), true)
                };
                let child = self.launch(&args).inspect_err(|_| self.placement.prune())?;
                self.placement.launches.insert(child.id(), group);
                self.children.push(child);
            }
            ["lock", "workspace" | "output"] | ["lock", "region", _] | ["unlock"] => {
                let id = self.desktop.current().focus.ok_or("no focused window")?;
                let key = self.placement.members[&id];
                let group = self.placement.groups.get_mut(&key).unwrap();
                if words[0] == "unlock" {
                    group.locked = false;
                    group.region = None;
                    group.output_lock = false;
                } else {
                    if group.locked {
                        return Err("unlock the current group first".into());
                    }
                    if words[1] == "region" {
                        group.region = Some(region(
                            *self.config.regions.get(words[2]).ok_or("unknown region")?,
                        )?);
                    }
                    group.workspace = self.desktop.active;
                    group.locked = true;
                    group.output_lock = words[1] == "output";
                    for (&member, &group_id) in &self.placement.members {
                        if group_id == key && member != id {
                            self.desktop.transfer(member, self.desktop.active);
                        }
                    }
                    self.desktop.select(id);
                }
                self.repaint = true;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub fn move_unlocked(&mut self, ws: usize) -> Result<(), String> {
        let id = self.desktop.current().focus.ok_or("no focused window")?;
        if let Some(g) = self.placement.group(id) {
            if g.locked && ws != g.workspace {
                return Err("window group is locked".into());
            }
        }
        self.desktop.move_to(ws)?;
        if let Some(key) = self.placement.members.get(&id) {
            self.placement.groups.get_mut(key).unwrap().workspace = ws;
        }
        Ok(())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use smithay::reexports::wayland_server::Display;
    use std::{
        os::unix::process::CommandExt,
        process::{Command, Stdio},
    };

    #[test]
    fn launch_group_outlives_its_leader_until_the_last_process_exits() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        // Keep both processes as test children so the fixture can reap them itself.
        let member = |pgid| {
            Command::new("/bin/cat")
                .process_group(pgid)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .unwrap()
        };
        let leader = member(0);
        let pgid = leader.id();
        let mut game = member(pgid as i32);
        let choice = Rule::launch(&["workspace=6", "lock", "floating"]).unwrap();
        let group = state.make_group(&choice, String::new(), true);
        state.placement.launches.insert(pgid, group);
        state.children.push(leader);
        state.children[0].wait().unwrap();
        state.reap();
        assert!(state.children.is_empty());
        state.idle();
        state.place_app(7, "test-game".into(), None, None, Some(game.id()));
        game.wait().unwrap();
        assert_eq!(state.desktop.locate(7), Some(5));
        assert!(state.desktop.spaces[5].floating(7));
        assert!(state.placement.group(7).unwrap().locked);
        state.idle();
        assert!(state.placement.launches.is_empty());
        assert_eq!(state.placement.members[&7], group);
        state.placement.members.remove(&7);
        state.placement.prune();
        assert!(state.placement.groups.is_empty());
    }
}

use crate::{
    ServerState,
    desktop::{MAX_OUTPUTS, number},
    output_size,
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
#[cfg(target_os = "linux")]
use std::{
    collections::VecDeque,
    io::PipeReader,
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Default, Clone, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    #[serde(skip)]
    pub track_children: Option<bool>,
    #[serde(skip)]
    pub monitor: Option<String>,
    pub app_id: String,
    #[serde(default, deserialize_with = "focus_policy")]
    pub focus_policy: crate::config::FocusPolicy,
    #[serde(default)]
    pub follow_on_launch: bool,
    pub workspace: Option<usize>,
    pub output: Option<usize>,
    pub region: Option<String>,
    #[serde(default)]
    pub floating: bool,
    pub floating_size: Option<[i32; 2]>,
    #[serde(default)]
    pub fullscreen: bool,
    #[serde(default)]
    pub lock: bool,
}
fn focus_policy<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<crate::config::FocusPolicy, D::Error> {
    crate::config::FocusPolicy::parse(&String::deserialize(de)?)
        .ok_or_else(|| serde::de::Error::custom("expected default or keep-active"))
}

impl Rule {
    pub fn matches(&self, app: &str) -> bool {
        self.app_id
            .strip_suffix('*')
            .map_or_else(|| self.app_id == app, |prefix| app.starts_with(prefix))
    }
    pub fn validate(&self, regions: &BTreeMap<String, [i32; 4]>) -> Result<(), String> {
        if self.app_id.is_empty()
            || self
                .floating_size
                .is_some_and(|size| !self.floating || size.iter().any(|v| !(1..=8192).contains(v)))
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
        || x.saturating_add(w) > output_size().0
        || y.saturating_add(h) > output_size().1
    {
        return Err("region must fit inside one output".into());
    }
    Ok(Rect::new((x, y).into(), (w, h).into()))
}

#[derive(Default)]
pub struct Placement {
    pub members: BTreeMap<Id, Id>,
    pub waiting: Vec<(ToplevelSurface, std::time::Instant)>,
    pub groups: BTreeMap<Id, Group>,
    pub launches: HashMap<u32, Id>,
    // Only native peers with a saved default and their mapped descendants.
    owners: BTreeMap<Id, (u32, u64)>,
    #[cfg(target_os = "linux")]
    inputs: VecDeque<LaunchInput>,
    next: Id,
}

#[cfg(target_os = "linux")]
struct LaunchInput {
    // Pin the pipe inode so it cannot be reused during the matching window.
    _reader: PipeReader,
    name: PathBuf,
    group: Id,
    pending: Option<Group>,
    expires: Instant,
}

#[cfg(target_os = "linux")]
impl LaunchInput {
    fn new(group: Id) -> std::io::Result<(Self, std::process::Stdio)> {
        use std::os::fd::AsRawFd;
        // A pipe without a writer returns immediate EOF and survives fork, exec and setsid.
        let (reader, writer) = std::io::pipe()?;
        drop(writer);
        let name = std::fs::read_link(format!("/proc/self/fd/{}", reader.as_raw_fd()))?;
        let input = reader.try_clone()?.into();
        Ok((
            Self {
                _reader: reader,
                name,
                group,
                pending: None,
                expires: Instant::now() + Duration::from_secs(30),
            },
            input,
        ))
    }
}

#[derive(Clone, Debug)]
pub struct Group {
    pub workspace: usize,
    pub region: Option<Rect>,
    pub locked: bool,
    pub output_lock: bool,
    pub locked_monitor: Option<String>,
    track_children: Option<bool>,
    pub app: String,
    pub launch: Option<Rule>,
}

impl Placement {
    #[cfg(target_os = "linux")]
    fn inherited_launch(&mut self, pid: u32) -> Option<Id> {
        if self.inputs.is_empty() {
            return None;
        }
        // Only check the link of a Wayland peer identified by the server.
        let name = std::fs::read_link(format!("/proc/{pid}/fd/0")).ok()?;
        let entry = self
            .inputs
            .iter_mut()
            .find(|e| e.name == name && e.expires > Instant::now())?;
        if let std::collections::btree_map::Entry::Vacant(slot) = self.groups.entry(entry.group) {
            // A departed launcher must not reserve an output while waiting for its first window.
            slot.insert(entry.pending.take()?);
        }
        Some(entry.group)
    }

    pub fn group(&self, id: Id) -> Option<&Group> {
        self.groups.get(self.members.get(&id)?)
    }
    fn add(&mut self, group: Group) -> Id {
        self.next += 1;
        self.groups.insert(self.next, group);
        self.next
    }
    pub fn prune(&mut self) {
        self.owners.retain(|id, _| self.members.contains_key(id));
        self.groups.retain(|g, _group| {
            let active = self
                .members
                .values()
                .chain(self.launches.values())
                .any(|id| id == g);
            // Save only an unused launch choice. Never replay an old lock after a window closes.
            #[cfg(target_os = "linux")]
            if !active
                && _group.launch.is_some()
                && let Some(entry) = self.inputs.iter_mut().find(|entry| entry.group == *g)
            {
                entry.pending = Some(_group.clone());
            }
            active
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
            let (&group, owner) = steam.next()?;
            if steam.next().is_none() && owner.track_children != Some(false) {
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

// Match a real parent, never a sibling sharing the desktop's process group.
// Include the Linux start time to reject a recycled PID.
fn process_parent(pid: u32) -> Option<(u32, u64)> {
    let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    let tail = &stat[stat.iter().rposition(|&b| b == b')')? + 1..];
    let mut fields = std::str::from_utf8(tail).ok()?.split_ascii_whitespace();
    let parent = fields.nth(1)?.parse().ok()?;
    let started = fields.nth(17)?.parse().ok()?;
    Some((parent, started))
}

impl Placement {
    fn parent_window(&self, mut pid: u32) -> Option<Id> {
        if self.owners.is_empty() {
            return None;
        }
        for _ in 0..24 {
            let (parent, _) = process_parent(pid)?;
            if parent <= 1 || parent == pid {
                break;
            }
            pid = parent;
            if self.owners.values().any(|&(owner, _)| owner == pid) {
                let (_, started) = process_parent(pid)?;
                return self.owners.iter().find_map(|(&id, &identity)| {
                    (identity == (pid, started) && self.members.contains_key(&id)).then_some(id)
                });
            }
        }
        None
    }
}

// Follow only the process IDs of clients connected to this server, without reading command lines.
fn process_chain(mut pid: u32) -> Vec<u32> {
    let mut ids = Vec::new();
    // A matching process group ID does not mean we have visited its leader's parents.
    let mut visited = [0; 24];
    for depth in 0..visited.len() {
        if pid <= 1 || visited[..depth].contains(&pid) {
            break;
        }
        visited[depth] = pid;
        if !ids.contains(&pid) {
            ids.push(pid);
        }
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
        if let Some(pgrp) = fields.next().and_then(|s| s.parse().ok())
            && pgrp != parent
            && pgrp > 1
            && !ids.contains(&pgrp)
        {
            ids.push(pgrp)
        }
        pid = parent;
    }
    ids
}

fn steam_game(app: &str) -> bool {
    app.strip_prefix("steam_app_")
        .is_some_and(|id| id.parse::<u32>().is_ok_and(|n| n != 0))
}

fn steam_client(app: &str) -> bool {
    matches!(
        app.to_ascii_lowercase().as_str(),
        "steam" | "com.valvesoftware.steam" | "steamwebhelper"
    )
}

// Use only exact placement hints. These client-supplied values grant no permissions.
fn window_key(app: &str, pid: Option<u32>, rules: &[Rule]) -> Option<String> {
    use std::io::Read;
    if steam_game(app) {
        return None;
    }
    let games = rules.iter().any(|r| steam_game(&r.app_id));
    let shortcuts = rules.iter().any(|r| r.app_id.ends_with(".desktop"));
    if !games && !shortcuts {
        return None;
    }
    let mut shortcut = None;
    if let Some(pid) = pid
        && let Ok(file) = std::fs::File::open(format!("/proc/{pid}/environ"))
    {
        // Read a bounded prefix once at map time, discarding incomplete fields.
        let mut bytes = Vec::new();
        if file.take(131072).read_to_end(&mut bytes).is_ok() {
            for field in bytes.split_inclusive(|b| *b == 0) {
                let Some(field) = field.strip_suffix(&[0]) else {
                    break;
                };
                if games
                    && !steam_client(app)
                    && let Some(v) = field.strip_prefix(b"SteamAppId=")
                    && let Ok(value) = std::str::from_utf8(v)
                    && let Ok(n) = value.parse::<u32>()
                    && n != 0
                {
                    return Some(format!("steam_app_{n}"));
                }
                if shortcuts
                    && let Some(v) = field.strip_prefix(b"PICKLEDE_DESKTOP_ID=")
                    && let Ok(key) = std::str::from_utf8(v)
                    && key.ends_with(".desktop")
                    && rules.iter().any(|r| r.app_id == key)
                {
                    shortcut = Some(key.to_owned());
                }
            }
        }
    }
    shortcut.or_else(|| {
        if app.is_empty() || rules.iter().any(|r| r.app_id == app) {
            return None;
        }
        let exact = rules
            .iter()
            .find(|r| r.app_id.strip_suffix(".desktop") == Some(app));
        // Steam's X11 class is capitalized but its desktop file is steam.desktop.
        exact
            .or_else(|| {
                app.eq_ignore_ascii_case("steam")
                    .then(|| rules.iter().find(|r| r.app_id == "steam.desktop"))
                    .flatten()
            })
            .map(|r| r.app_id.clone())
    })
}

impl ServerState {
    // Only unidentified roots can benefit from a grace period. Named windows never wait.
    pub(super) fn identity_deadline(&self) -> Option<std::time::Instant> {
        use calloop::timer::{TimeoutAction, Timer};
        use std::time::{Duration, Instant};
        let steam_open = self.placement.groups.values().any(|g| steam_client(&g.app));
        if !self
            .config
            .rules
            .iter()
            .any(|r| (steam_open && steam_game(&r.app_id)) || r.app_id.ends_with(".desktop"))
        {
            return None;
        }
        let deadline = Instant::now() + Duration::from_millis(100);
        if let Some(clock) = &self.frames {
            clock
                .handle
                .insert_source(Timer::from_deadline(deadline), |_, _, (display, state)| {
                    if let Err(err) = state.render_if_needed() {
                        eprintln!("pending window: {err}");
                    }
                    let _ = display.flush_clients();
                    TimeoutAction::Drop
                })
                .ok()?;
        }
        Some(deadline)
    }

    pub fn prune_launches(&mut self) {
        use smithay::reexports::rustix::process::{Pid, test_kill_process_group};
        #[cfg(target_os = "linux")]
        while self
            .placement
            .inputs
            .front()
            .is_some_and(|e| e.expires <= Instant::now())
        {
            self.placement.inputs.pop_front();
        }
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
            && rule.workspace.is_none()
        {
            ws = self.desktop.visible[index]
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
            locked_monitor: rule
                .monitor
                .clone()
                .filter(|_| rule.lock && rule.output.is_some()),
            track_children: rule.track_children,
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
        #[cfg(target_os = "linux")]
        let inherited = pid
            .filter(|_| parent.is_none() && same_client.is_none())
            .and_then(|pid| self.placement.inherited_launch(pid));
        #[cfg(not(target_os = "linux"))]
        let inherited = None;
        let related = parent.or(same_client).or_else(|| {
            pid.filter(|_| inherited.is_none())
                .and_then(|p| self.placement.parent_window(p))
        });
        self.place_app(id, app, parent, related, pid, inherited);
        if self
            .placement
            .group(id)
            .is_some_and(|g| g.track_children == Some(true))
            && let Some(pid) = pid
            && let Some((_, started)) = process_parent(pid)
        {
            self.placement.owners.insert(id, (pid, started));
        }
    }
    pub fn place_app(
        &mut self,
        id: Id,
        app: String,
        parent: Option<Id>,
        related: Option<Id>,
        pid: Option<u32>,
        inherited: Option<Id>,
    ) {
        let process = pid
            .filter(|_| inherited.is_none() && !self.placement.launches.is_empty())
            .map(process_chain)
            .unwrap_or_default();
        let key = window_key(&app, pid, &self.config.rules);
        let identity = key.as_deref().unwrap_or(&app);
        let mut rule = self
            .config
            .rules
            .iter()
            .find(|r| r.matches(identity))
            .cloned()
            .unwrap_or_default();
        let mut existing =
            inherited.or_else(|| self.placement.related(identity, related, &process));
        // A game with its own saved destination is a new root, even under a locked Steam.
        // Explicit launch choices, transient parents and unrelated locked groups still win.
        let independent = parent.is_none()
            && steam_game(identity)
            && rule.app_id == identity
            && (rule.workspace.is_some() || rule.monitor.is_some() || rule.output.is_some())
            && existing
                .and_then(|key| self.placement.groups.get(&key))
                .is_some_and(|g| steam_client(&g.app) && g.launch.is_none());
        let related = if independent {
            existing = None;
            None
        } else {
            related
        };
        let group_app = if steam_game(identity) {
            identity.to_owned()
        } else {
            app
        };
        if let Some(key) = key {
            self.desktop.app_keys.insert(id, key);
        }
        // Resolve the connector at launch, since hotplug can renumber outputs.
        if existing.is_none()
            && let Some(name) = &rule.monitor
        {
            rule.output = (0..self.desktop.visible.len())
                .find(|&i| self.output_name(i) == *name)
                .map(|i| i + 1);
        }
        let group = existing.unwrap_or_else(|| self.make_group(&rule, group_app.clone(), false));
        let g = self.placement.groups.get_mut(&group).unwrap();
        if g.app.is_empty() {
            g.app = group_app;
            g.track_children = rule.track_children;
        }
        if let Some(choice) = g.launch.take() {
            rule.floating |= choice.floating;
            rule.fullscreen |= choice.fullscreen;
            rule.output = choice.output;
        } else if existing.is_some()
            && (g.output_lock || self.placement.members.values().any(|i| *i == group))
        {
            // A running launch can keep its output lock between mapped windows.
            rule.output = None;
        }
        // Moving a child must not redirect the next child away from its parent.
        let ws = parent
            .or_else(|| related.filter(|id| self.placement.owners.contains_key(id)))
            .filter(|_| !g.locked)
            .and_then(|parent| self.desktop.locate(parent))
            .unwrap_or(g.workspace);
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
                if rule.monitor.is_some()
                    && !rule.follow_on_launch
                    && occupied == self.desktop.active
                    && !self.desktop.visible.contains(&ws)
                {
                    // Assign the hidden workspace without replacing the user's active one.
                    self.desktop.assigned[ws] = output;
                } else {
                    self.desktop.move_workspace(ws, output)
                }
            } else if existing.is_none()
                && rule.monitor.is_some()
                && self.desktop.assigned[ws] != output
            {
                // An older lock wins. Do not pin the fallback monitor.
                let group = self.placement.groups.get_mut(&group).unwrap();
                group.output_lock = false;
                group.locked_monitor = None;
            }
        }
        let centered = rule
            .floating_size
            .filter(|_| parent.is_none())
            .map(|size| (self.work_area(self.desktop.assigned[ws]), size));
        let space = &mut self.desktop.spaces[ws];
        if let Some(parent) = parent {
            space.transient_for.insert(id, parent);
        }
        // Selection must know the window's layer before changing a maximized tile.
        if let Some((area, size)) = centered {
            space.float_centered(id, area, size);
        } else if rule.floating || parent.is_some() {
            space.float_window(id, Rect::from_size(output_size().into()))
        }
        space.insert(id);
        if rule.fullscreen {
            space.set_fullscreen(id, true)
        }
        if rule.follow_on_launch && existing.is_none() && parent.is_none() && !self.shell.locked {
            self.desktop.switch(ws);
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
                #[cfg(target_os = "linux")]
                let (marker, input) = match LaunchInput::new(group) {
                    Ok((marker, input)) => (Some(marker), input),
                    Err(_) => (None, std::process::Stdio::null()),
                };
                #[cfg(not(target_os = "linux"))]
                let input = std::process::Stdio::null();
                let child = self
                    .launch_with_input(&args, input)
                    .inspect_err(|_| self.placement.prune())?;
                #[cfg(target_os = "linux")]
                if let Some(marker) = marker {
                    if self.placement.inputs.len() == 256 {
                        self.placement.inputs.pop_front();
                    }
                    self.placement.inputs.push_back(marker);
                }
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
                    group.locked_monitor = None;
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
        if let Some(g) = self.placement.group(id)
            && g.locked
            && ws != g.workspace
        {
            return Err("window group is locked".into());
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
    fn process_chain_reaches_the_launcher_above_a_nested_group() {
        use std::io::{BufRead, BufReader};

        // The leaf reports the group leader before the walk reaches it as a parent.
        let mut leader = Command::new("/usr/bin/python3")
            .args([
                "-B",
                "-c",
                r#"
import os, signal
for _ in range(2):
    signal.alarm(8)
    pid = os.fork()
    if pid:
        _, status = os.waitpid(pid, 0)
        os._exit(os.waitstatus_to_exitcode(status))
signal.alarm(8)
print(os.getpid(), flush=True)
os.read(0, 1)
"#,
            ])
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(leader.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let leaf = line.trim().parse().unwrap();
        let chain = process_chain(leaf);
        let pgid = leader.id();
        assert!(leader.wait().unwrap().success());
        assert_eq!(chain[0], leaf);
        assert!(chain.contains(&pgid));
        assert_eq!(chain.iter().filter(|&&id| id == pgid).count(), 1);
        let mut placement = Placement::default();
        placement.launches.insert(std::process::id(), 7);
        assert_eq!(placement.related("game", None, &chain), Some(7));
        placement.launches.insert(pgid, 8);
        assert_eq!(placement.related("game", None, &chain), Some(8));
    }

    #[test]
    fn app_destination_locks_children_grandchildren_and_fullscreen_until_unlock() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        state.outputs(2, false).unwrap();
        state.config.rules.push(Rule {
            app_id: "game".into(),
            fullscreen: true,
            ..Default::default()
        });
        state.config.apply_app_workspaces(BTreeMap::from([
            (
                "parent".into(),
                serde_json::json!({"workspace":3,"monitor":"HEADLESS-2","lock":true}),
            ),
            (
                "game".into(),
                serde_json::json!({"workspace":6,"monitor":"HEADLESS-1"}),
            ),
        ]));
        state.place_app(1, "parent".into(), None, None, None, None);
        state.place_app(2, "dialog".into(), Some(1), Some(1), None, None);
        state.place_app(3, "game".into(), None, Some(2), None, None);
        for id in 1..=3 {
            assert_eq!(state.desktop.locate(id), Some(2));
            let g = state.placement.group(id).unwrap();
            assert!(g.locked && g.output_lock);
            assert_eq!(g.track_children, Some(true));
        }
        assert_eq!(state.desktop.assigned[2], 1);
        assert_eq!(state.desktop.spaces[2].fullscreen, Some(3));
        state.desktop.select(3);
        assert!(state.command("move workspace 4").is_err());
        assert!(state.command("workspace output 1").is_err());
        state.command("unlock").unwrap();
        state.command("workspace output 1").unwrap();
        state.command("move workspace 4").unwrap();
        assert_eq!(state.desktop.locate(3), Some(3));
        assert!(!state.placement.group(1).unwrap().locked);
        state.place_app(4, "parent".into(), None, None, None, None);
        assert!(state.placement.group(4).unwrap().output_lock);
        assert_eq!(state.desktop.assigned[2], 1);
    }

    #[test]
    fn app_destination_monitor_only_tracks_visible_workspace_and_reconnects() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        state.outputs(2, false).unwrap();
        state.desktop.move_workspace(6, 1);
        state.config.apply_app_workspaces(BTreeMap::from([(
            "chat".into(),
            serde_json::json!({"monitor":"HEADLESS-2","lock":true}),
        )]));
        state.place_app(1, "chat".into(), None, None, None, None);
        assert_eq!(state.desktop.locate(1), Some(6));
        assert!(state.placement.group(1).unwrap().output_lock);
        state.outputs(1, false).unwrap();
        assert_eq!(state.desktop.assigned[6], 0);
        assert!(!state.placement.group(1).unwrap().output_lock);
        state.place_app(2, "chat".into(), None, None, None, None);
        assert_eq!(state.desktop.locate(2), Some(state.desktop.active));
        assert!(!state.placement.group(2).unwrap().output_lock);
        state.outputs(2, false).unwrap();
        state.place_app(3, "chat".into(), None, None, None, None);
        assert_eq!(state.desktop.locate(3), Some(state.desktop.visible[1]));
        assert!(state.placement.group(3).unwrap().output_lock);
    }

    #[test]
    fn app_destination_respects_an_older_monitor_lock_and_recovers_after_hotplug() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        state.outputs(2, false).unwrap();
        state.config.apply_app_workspaces(BTreeMap::from([
            (
                "steam".into(),
                serde_json::json!({"workspace":3,"monitor":"HEADLESS-2","lock":true}),
            ),
            (
                "other".into(),
                serde_json::json!({"workspace":3,"monitor":"HEADLESS-1","lock":true}),
            ),
        ]));
        state.place_app(1, "steam".into(), None, None, None, None);
        state.place_app(2, "steam_app_42".into(), None, None, None, None);
        assert_eq!(state.placement.members[&1], state.placement.members[&2]);
        state.place_app(3, "other".into(), None, None, None, None);
        assert_eq!(state.desktop.assigned[2], 1);
        assert!(!state.placement.group(3).unwrap().output_lock);
        state.outputs(1, false).unwrap();
        state.place_app(4, "steam".into(), None, None, None, None);
        assert_eq!(state.desktop.locate(4), Some(2));
        assert_eq!(state.desktop.assigned[2], 0);
        state.outputs(2, false).unwrap();
        state.place_app(5, "steam".into(), None, None, None, None);
        assert_eq!(state.desktop.assigned[2], 1);
        assert!(state.placement.group(5).unwrap().output_lock);
        // No ambiguous Steam group receives an unrelated launch.
        assert_eq!(state.placement.related("steam_app_42", None, &[]), None);
    }

    #[test]
    fn app_destination_keeps_profile_locks_explicit_launches_and_legacy_defaults() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        state.outputs(2, false).unwrap();
        state.config.rules.push(Rule {
            app_id: "fixed".into(),
            workspace: Some(4),
            output: Some(1),
            lock: true,
            ..Default::default()
        });
        state.config.apply_app_workspaces(BTreeMap::from([
            ("fixed".into(),serde_json::json!({"workspace":3,"monitor":"HEADLESS-2"})),
            ("old".into(),serde_json::json!(5)),
            ("steam".into(),serde_json::json!({"workspace":7,"monitor":"HEADLESS-2","children":false,"lock":true})),
        ]));
        state.place_app(1, "fixed".into(), None, None, None, None);
        assert_eq!(state.desktop.locate(1), Some(3));
        assert_eq!(state.desktop.assigned[3], 0);
        assert!(state.placement.group(1).unwrap().output_lock);
        state.place_app(2, "old".into(), None, None, None, None);
        assert_eq!(state.desktop.locate(2), Some(4));
        let old = state.placement.group(2).unwrap();
        assert!(!old.locked && !old.output_lock);
        assert_eq!(old.track_children, Some(true));
        let rule = Rule::launch(&["workspace=8", "output=1"]).unwrap();
        let group = state.make_group(&rule, String::new(), true);
        state.place_app(3, "steam".into(), None, None, None, Some(group));
        assert_eq!(state.desktop.locate(3), Some(7));
        assert!(!state.placement.group(3).unwrap().locked);
        state.place_app(4, "steam_app_123".into(), None, None, None, None);
        assert_ne!(state.placement.members[&4], group);
        state.place_app(5, "dialog".into(), Some(3), Some(3), None, None);
        assert_eq!(state.desktop.locate(5), Some(7));
    }

    #[test]
    fn output_lock_survives_a_launch_without_mapped_windows() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        state.outputs(2, false).unwrap();
        let rule = Rule::launch(&["workspace=2", "output=2", "lock"]).unwrap();
        let group = state.make_group(&rule, String::new(), true);
        state.placement.launches.insert(42, group);
        state.place_app(1, "launcher".into(), None, None, None, Some(group));
        state.desktop.spaces[1].remove(1);
        state.placement.members.remove(&1);
        state.placement.prune();
        assert_eq!(state.desktop.assigned[1], 1);

        state.config.rules.push(Rule {
            app_id: "game".into(),
            output: Some(1),
            fullscreen: true,
            ..Default::default()
        });
        state.place_app(2, "game".into(), None, None, None, Some(group));
        assert_eq!(state.desktop.assigned[1], 1);
        assert_eq!(state.desktop.spaces[1].fullscreen, Some(2));
        state.desktop.select(2);
        assert!(state.command("workspace output 1").is_err());
        state.command("unlock").unwrap();
        state.command("workspace output 1").unwrap();
        assert_eq!(state.desktop.assigned[1], 0);

        // A new unrelated group still applies its initial output rule.
        state.config.rules.push(Rule {
            app_id: "other".into(),
            workspace: Some(3),
            output: Some(2),
            lock: true,
            ..Default::default()
        });
        state.place_app(3, "other".into(), None, None, None, None);
        assert_eq!(state.desktop.assigned[2], 1);
        assert!(state.placement.group(3).unwrap().output_lock);
    }

    #[test]
    fn detached_client_matches_only_its_launch_and_follows_unlock() {
        let display = Display::<ServerState>::new().unwrap();
        let mut state = ServerState::new(&display.handle()).unwrap();
        state.socket_name = Some("picklede-test".into());
        state.outputs(2, false).unwrap();
        state
            .command("launch workspace=6 output=2 lock floating -- /bin/cat")
            .unwrap();
        // Cat sees EOF. Retain the same input in a separate process group to model setsid.
        let input = state.placement.inputs[0]._reader.try_clone().unwrap();
        let mut game = Command::new("/bin/sleep")
            .arg("10")
            .stdin(input)
            .process_group(0)
            .spawn()
            .unwrap();
        assert!(state.children[0].wait().unwrap().success());
        state.reap();
        assert!(state.placement.launches.is_empty());
        assert!(state.placement.groups.is_empty());
        assert!(state.can_exchange(5, 0));
        state.outputs(1, false).unwrap();
        assert_eq!(state.placement.inherited_launch(std::process::id()), None);
        let id = state.placement.inherited_launch(game.id()).unwrap();
        state.place_app(7, "game".into(), None, None, Some(game.id()), Some(id));
        assert_eq!(state.desktop.locate(7), Some(5));
        assert_eq!(state.desktop.assigned[5], 0);
        assert!(state.desktop.spaces[5].floating(7));
        assert!(state.placement.group(7).unwrap().locked);
        state.desktop.select(7);
        assert!(state.move_unlocked(2).is_err());
        state.command("unlock").unwrap();
        state.move_unlocked(2).unwrap();
        let inherited = state.placement.inherited_launch(game.id());
        state.place_app(8, "dialog".into(), None, None, Some(game.id()), inherited);
        assert_eq!(state.desktop.locate(8), Some(2));
        assert!(!state.placement.group(8).unwrap().locked);
        state.placement.members.clear();
        state.placement.prune();
        assert_eq!(state.placement.inherited_launch(game.id()), None);
        game.kill().unwrap();
        game.wait().unwrap();
        state.placement.inputs[0].expires = Instant::now();
        state.idle();
        assert!(state.placement.inputs.is_empty());
        assert!(state.placement.groups.is_empty());
    }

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
        state.place_app(7, "test-game".into(), None, None, Some(game.id()), None);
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

#[cfg(test)]
#[path = "../tests/hard_rules/placement.rs"]
mod placement_rules;

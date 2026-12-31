use crate::tree::{Direction, Id, Mode, Rect, Scene, Tree};

#[derive(Default, Clone, Debug)]
pub struct Space {
    tree: Tree,
    default_layout: Mode,
    pub tab_height: Option<i32>,
    pub effects: crate::config::Effects,
    pub title_bar: crate::titlebar::Mode,
    pub maximized: Option<Id>,
    // Each floating editor keeps its own Restore state, including across workspace moves.
    pub expanded_settings: std::collections::BTreeSet<Id>,
    order: Vec<Id>,
    recent: Vec<Id>,
    switching: Option<Id>,
    floats: Vec<(Id, Rect)>,
    pub(super) transient_for: std::collections::BTreeMap<Id, Id>,
    scratch: Vec<Id>,
    pub focus: Option<Id>,
    pub fullscreen: Option<Id>,
}

pub fn fit(mut rect: Rect, area: Rect) -> Rect {
    rect.size.w = rect.size.w.clamp(1, area.size.w);
    rect.size.h = rect.size.h.clamp(1, area.size.h);
    rect.loc.x = rect
        .loc
        .x
        .clamp(area.loc.x, area.loc.x + area.size.w - rect.size.w);
    rect.loc.y = rect
        .loc
        .y
        .clamp(area.loc.y, area.loc.y + area.size.h - rect.size.h);
    rect
}

impl Space {
    pub fn is_maximized(&self, id: Id) -> bool {
        self.maximized == Some(id) || self.expanded_settings.contains(&id)
    }

    pub fn tab_height(&self) -> i32 {
        let height = self.tab_height.unwrap_or(18);
        if self.title_bar == crate::titlebar::Mode::Thin3d {
            height.min(24)
        } else {
            height
        }
    }

    pub fn set_default_layout(&mut self, mode: Mode) {
        self.default_layout = mode;
        if self.order.is_empty() {
            self.tree = Tree::with_mode(mode);
        }
    }

    pub fn contains(&self, id: Id) -> bool {
        self.order.contains(&id)
    }
    pub fn floating(&self, id: Id) -> bool {
        self.floats.iter().any(|(i, _)| *i == id)
    }
    pub(super) fn float_rect_mut(&mut self, id: Id) -> Option<&mut Rect> {
        self.floats
            .iter_mut()
            .find(|(i, _)| *i == id)
            .map(|(_, rect)| rect)
    }

    pub fn float_window(&mut self, id: Id, area: Rect) {
        if !self.floating(id) {
            let (w, h) = (area.size.w, area.size.h);
            self.floats.push((
                id,
                Rect::new(
                    (area.loc.x + w / 4, area.loc.y + h / 4).into(),
                    ((w / 2).max(1), (h / 2).max(1)).into(),
                ),
            ));
        }
    }
    pub fn float_centered(&mut self, id: Id, area: Rect, [width, height]: [i32; 2]) {
        if !self.floating(id) {
            let w = width.clamp(1, (area.size.w - 40).max(area.size.w.min(480)));
            let h = height.clamp(1, (area.size.h - 40).max(area.size.h.min(480)));
            let x = area.loc.x + (area.size.w - w) / 2;
            let y = area.loc.y + (area.size.h - h) / 2;
            self.floats
                .push((id, Rect::new((x, y).into(), (w, h).into())));
        }
    }
    pub fn hidden(&self, id: Id) -> bool {
        self.scratch.contains(&id)
    }
    pub fn reveal(&mut self, id: Id) {
        self.scratch.retain(|item| *item != id);
    }
    pub fn insert(&mut self, id: Id) {
        let near = self.focus.filter(|i| !self.floating(*i));
        self.tree.insert(id, near, self.floating(id));
        self.order.push(id);
        if self.fullscreen.is_none() {
            self.select(id);
        } else {
            self.recent.insert(0, id);
        }
    }

    fn fallback(&mut self) {
        self.focus = None;
        // Keep Alt+Tab order intact and skip parked scratchpad windows.
        if let Some(id) = self
            .recent
            .iter()
            .rev()
            .copied()
            .find(|&id| !self.hidden(id))
        {
            self.select(id);
        }
    }

    pub fn remove(&mut self, id: Id) {
        self.expanded_settings.remove(&id);
        if self.maximized == Some(id) {
            self.maximized = None;
        }
        self.tree.remove(id);
        self.order.retain(|i| *i != id);
        self.recent.retain(|i| *i != id);
        if self.switching == Some(id) {
            self.switching = None;
        }
        if self.order.is_empty() {
            self.tree = Tree::with_mode(self.default_layout);
        }
        self.floats.retain(|(i, _)| *i != id);
        self.scratch.retain(|i| *i != id);
        if self.fullscreen == Some(id) {
            self.fullscreen = None
        }
        if self.focus == Some(id) {
            if let Some(&parent) = self.transient_for.get(&id)
                && self.contains(parent)
                && !self.hidden(parent)
            {
                self.select(parent);
            } else {
                self.fallback();
            }
        }
    }

    pub fn transfer(&mut self, id: Id, target: &mut Space) {
        let hidden = self.hidden(id);
        let previous_focus = target.focus;
        let float = self.floats.iter().find(|(i, _)| *i == id).copied();
        let fullscreen = self.fullscreen == Some(id);
        if self.expanded_settings.contains(&id) {
            target.expanded_settings.insert(id);
        }
        if let Some(parent) = self.transient_for.remove(&id) {
            target.transient_for.insert(id, parent);
        }
        self.remove(id);
        if let Some(pair) = float {
            target.floats.push(pair)
        }
        target.insert(id);
        if hidden {
            target.scratch.push(id);
            if let Some(previous) = previous_focus {
                target.select(previous);
            } else {
                target.focus = None;
            }
        }
        if fullscreen {
            target.set_fullscreen(id, true);
        }
    }

    pub fn select(&mut self, id: Id) {
        if self.hidden(id) || !self.contains(id) {
            return;
        }
        self.focus = Some(id);
        if self.switching != Some(id) {
            self.switching = None;
            self.promote(id);
        }
        if let Some(i) = self.floats.iter().position(|(i, _)| *i == id) {
            let pair = self.floats.remove(i);
            self.floats.push(pair);
            // Raise the parent's dialogs in their existing order. Each link points to an older window.
            if self.transient_for.values().any(|&parent| parent == id) {
                self.floats.sort_by_key(|&(mut child, _)| {
                    while let Some(&parent) = self.transient_for.get(&child) {
                        if parent == id {
                            return true;
                        }
                        child = parent;
                    }
                    false
                });
            }
        } else {
            if self.maximized != Some(id) {
                self.maximized = None;
            }
            self.tree.select(id);
        }
    }

    fn promote(&mut self, id: Id) {
        if self.recent.last() != Some(&id) {
            self.recent.retain(|item| *item != id);
            self.recent.push(id);
        }
    }

    // Keep one entry per live window. While Alt is held, do not reorder the
    // traversal by promoting every intermediate selection.
    pub fn switch_recent(&mut self, reverse: bool, held: bool) -> Result<(), &'static str> {
        let id = self.focus.ok_or("no focused window")?;
        let start = self
            .recent
            .iter()
            .position(|&item| item == id)
            .ok_or("unknown window")?;
        let count = self.recent.len();
        for step in 1..count {
            let offset = if reverse { step } else { count - step };
            let next = self.recent[(start + offset) % count];
            if self.hidden(next) {
                continue;
            }
            self.fullscreen = None;
            self.switching = held.then_some(next);
            self.select(next);
            break;
        }
        Ok(())
    }

    pub fn finish_switch(&mut self) {
        if let Some(id) = self.switching.take()
            && self.focus == Some(id)
        {
            self.promote(id);
        }
    }

    fn skipped(&self) -> Vec<Id> {
        self.scratch
            .iter()
            .copied()
            .chain(self.floats.iter().map(|(i, _)| *i))
            .collect()
    }

    pub fn scene(&self, area: Rect) -> Scene {
        if let Some(id) = self.fullscreen {
            let mut scene = Scene::default();
            scene.windows.push((id, area));
            return scene;
        }
        if let Some(id) = self.maximized {
            // Keep the tree intact so restoring also recovers unequal split ratios.
            let mut scene = Scene::default();
            let mut body = area;
            if self.title_bar.enabled() {
                self.title_strip(id, &mut body, &mut scene.headers);
            }
            scene.windows.push((id, body));
            self.append_floats(area, &mut scene);
            return scene;
        }
        self.regular_scene(area)
    }

    fn title_strip(&self, id: Id, body: &mut Rect, headers: &mut Vec<(Id, Rect, bool)>) {
        let height = self.tab_height().min(body.size.h - 1);
        if height >= 16 {
            let mut strip = *body;
            strip.size.h = height;
            headers.push((id, strip, self.focus == Some(id)));
            body.loc.y += height;
            body.size.h -= height;
        }
    }

    pub fn regular_scene(&self, area: Rect) -> Scene {
        let mut scene = Scene::default();
        let skipped = self.skipped();
        let outer = i32::from(self.effects.outer_gap);
        let inner = i32::from(self.effects.inner_gap);
        let tiles = if self.effects.smart_gaps && self.order.len() == 1 {
            area
        } else {
            crate::effects::inset(area, outer)
        };
        self.tree
            .arrange(tiles, &skipped, &mut scene, self.tab_height(), inner);
        if self.effects.smart_gaps && tiles != area && scene.windows.len() == 1 {
            scene.windows.clear();
            scene.headers.clear();
            self.tree
                .arrange(area, &skipped, &mut scene, self.tab_height(), inner);
        }
        if self.title_bar.enabled() {
            // A tab or stack row already provides a title for that window.
            let existing = scene.headers.len();
            for (id, body) in &mut scene.windows {
                if !scene.headers[..existing]
                    .iter()
                    .any(|(owner, _, _)| owner == id)
                {
                    self.title_strip(*id, body, &mut scene.headers);
                }
            }
        }
        self.append_floats(area, &mut scene);
        scene
    }

    fn append_floats(&self, area: Rect, scene: &mut Scene) {
        for &(i, rect) in &self.floats {
            if !self.hidden(i) {
                // Keep the saved floating rectangle for Restore.
                let bounds = if self.expanded_settings.contains(&i) {
                    area
                } else {
                    fit(rect, area)
                };
                scene.windows.push((i, bounds))
            }
        }
    }

    pub fn set_fullscreen(&mut self, id: Id, enable: bool) {
        if self.hidden(id) || !self.contains(id) {
            return;
        }
        if enable {
            self.fullscreen = Some(id);
            self.select(id);
        } else if self.fullscreen == Some(id) {
            self.fullscreen = None;
        }
    }

    fn nearest(&self, id: Id, dir: Direction, area: Rect) -> Option<Id> {
        let scene = self.scene(area);
        let (_, r) = scene.windows.iter().find(|(i, _)| *i == id)?;
        scene
            .windows
            .iter()
            .filter_map(|(i, s)| {
                let x = (s.loc.x - r.loc.x) * 2 + s.size.w - r.size.w;
                let y = (s.loc.y - r.loc.y) * 2 + s.size.h - r.size.h;
                let (distance, offset) = match dir {
                    Direction::Left => (-x, y),
                    Direction::Right => (x, y),
                    Direction::Up => (-y, x),
                    Direction::Down => (y, x),
                };
                (distance > 0).then_some((distance + offset.abs(), *i))
            })
            .min()
            .map(|(_, i)| i)
    }

    pub fn apply(&mut self, cmd: Command, area: Rect) -> Result<(), &'static str> {
        use Command::*;
        if cmd == Recall {
            let id = self.scratch.pop().ok_or("scratchpad is empty")?;
            self.fullscreen = None;
            self.select(id);
            return Ok(());
        }
        let id = self.focus.ok_or("no focused window")?;
        let skip = self.skipped();
        if self.fullscreen.is_some() && !matches!(cmd, Fullscreen | Hide) {
            return Err("exit fullscreen first");
        }
        match cmd {
            Fullscreen => self.set_fullscreen(id, self.fullscreen.is_none()),
            Hide => {
                self.fullscreen = None;
                if self.maximized == Some(id) {
                    self.maximized = None;
                }
                self.scratch.push(id);
                self.fallback();
            }
            Float => {
                if let Some(at) = self.floats.iter().position(|(i, _)| *i == id) {
                    self.floats.remove(at);
                    self.expanded_settings.remove(&id);
                } else {
                    if self.maximized == Some(id) {
                        self.maximized = None;
                    }
                    self.float_window(id, area);
                }
                self.select(id);
            }
            Offset(dx, dy) | Size(dx, dy) => {
                let (_, rect) = self
                    .floats
                    .iter_mut()
                    .find(|(i, _)| *i == id)
                    .ok_or("window is tiled")?;
                if matches!(cmd, Offset(..)) {
                    rect.loc.x = rect.loc.x.saturating_add(dx);
                    rect.loc.y = rect.loc.y.saturating_add(dy);
                } else {
                    rect.size.w = rect.size.w.saturating_add(dx);
                    rect.size.h = rect.size.h.saturating_add(dy);
                }
                *rect = fit(*rect, area);
            }
            Focus(dir) => {
                let next = self
                    .tree
                    .neighbor(id, dir, &skip)
                    .or_else(|| self.nearest(id, dir, area));
                self.select(next.ok_or("no window in that direction")?);
            }
            ToggleFocus => {
                let next = self
                    .recent
                    .iter()
                    .rev()
                    .copied()
                    .find(|&other| !self.hidden(other) && self.floating(other) != self.floating(id))
                    .ok_or("no window in the other layer")?;
                self.select(next);
            }
            Cycle => {
                let next = self
                    .order
                    .iter()
                    .cycle()
                    .skip_while(|&&i| i != id)
                    .skip(1)
                    .find(|i| !self.hidden(**i))
                    .copied()
                    .unwrap();
                self.select(next);
            }
            _ if self.floating(id) => return Err("window is floating"),
            ToggleSplit => self.tree.toggle_split(id)?,
            Layout(mode, split) => self.tree.set_mode(id, mode, split)?,
            Move(dir) => {
                let target = self
                    .tree
                    .neighbor(id, dir, &skip)
                    .ok_or("no adjacent tile")?;
                self.tree.relocate(
                    id,
                    target,
                    matches!(dir, Direction::Right | Direction::Down),
                );
            }
            Resize(dir, amount) => {
                let bounds = crate::effects::inset(area, self.effects.outer_gap.into());
                let spacing = (self.tab_height(), self.effects.inner_gap.into());
                if !self.tree.resize(id, dir, amount, bounds, &skip, spacing) {
                    return Err("invalid size or missing neighbor");
                }
            }
            Close | Recall => return Err("unsupported layout command"),
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    Layout(Mode, bool),
    ToggleSplit,
    ToggleFocus,
    Focus(Direction),
    Move(Direction),
    Resize(Direction, i32),
    Cycle,
    Float,
    Offset(i32, i32),
    Size(i32, i32),
    Fullscreen,
    Hide,
    Recall,
    Close,
}

pub fn parse(words: &[&str]) -> Result<Command, &'static str> {
    use Command::*;
    let direction = |s: &str| match s {
        "left" => Ok(Direction::Left),
        "right" => Ok(Direction::Right),
        "up" => Ok(Direction::Up),
        "down" => Ok(Direction::Down),
        _ => Err("expected left, right, up or down"),
    };
    let number = |s: &str| s.parse().map_err(|_| "expected an integer pixel count");
    Ok(match words {
        ["layout", "toggle"] => ToggleSplit,
        ["focus", "mode_toggle"] => ToggleFocus,
        ["layout" | "split", mode] => Layout(
            match *mode {
                "horizontal" => Mode::Horizontal,
                "vertical" => Mode::Vertical,
                "tabbed" => Mode::Tabbed,
                "stacked" => Mode::Stacked,
                _ => return Err("unknown layout"),
            },
            words[0] == "split",
        ),
        ["focus", "next"] => Cycle,
        ["focus", d] => Focus(direction(d)?),
        ["move", d] => Move(direction(d)?),
        ["resize", d, n] if direction(d).is_ok() => Resize(direction(d)?, number(n)?),
        ["floating"] => Float,
        ["move", x, y] => Offset(number(x)?, number(y)?),
        ["resize", w, h] => Size(number(w)?, number(h)?),
        ["fullscreen"] => Fullscreen,
        ["scratchpad", "hide"] => Hide,
        ["scratchpad", "show"] => Recall,
        ["close"] => Close,
        _ => return Err("unknown window command or wrong argument count"),
    })
}

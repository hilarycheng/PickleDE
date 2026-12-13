use crate::tree::{Direction, Id, Mode, Rect, Scene, Tree};

#[derive(Default, Clone, Debug)]
pub struct Space {
    tree: Tree,
    default_layout: Mode,
    pub tab_height: Option<i32>,
    order: Vec<Id>,
    recent: Vec<Id>,
    switching: Option<Id>,
    floats: Vec<(Id, Rect)>,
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
    pub fn tab_height(&self) -> i32 {
        self.tab_height.unwrap_or(18)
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
        self.tree.insert(id, near);
        self.order.push(id);
        if self.fullscreen.is_none() {
            self.select(id);
        } else {
            self.recent.insert(0, id);
        }
    }

    fn fallback(&mut self) {
        self.focus = None;
        if let Some(id) = self.order.iter().rev().find(|i| !self.hidden(**i)).copied() {
            self.select(id);
        }
    }

    pub fn remove(&mut self, id: Id) {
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
            self.fallback()
        }
    }

    pub fn transfer(&mut self, id: Id, target: &mut Space) {
        let hidden = self.hidden(id);
        let previous_focus = target.focus;
        let float = self.floats.iter().find(|(i, _)| *i == id).copied();
        let fullscreen = self.fullscreen == Some(id);
        self.remove(id);
        target.insert(id);
        if let Some(pair) = float {
            target.floats.push(pair)
        }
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
        } else {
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
        self.regular_scene(area)
    }

    pub fn regular_scene(&self, area: Rect) -> Scene {
        let mut scene = Scene::default();
        self.tree
            .arrange(area, &self.skipped(), &mut scene, self.tab_height());
        for &(i, rect) in &self.floats {
            if !self.hidden(i) {
                scene.windows.push((i, fit(rect, area)))
            }
        }
        scene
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
                self.scratch.push(id);
                self.fallback();
            }
            Float => {
                if let Some(at) = self.floats.iter().position(|(i, _)| *i == id) {
                    self.floats.remove(at);
                } else {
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
                if !self
                    .tree
                    .resize(id, dir, amount, area, &skip, self.tab_height())
                {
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

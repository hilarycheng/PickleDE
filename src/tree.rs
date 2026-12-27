use smithay::utils::{Logical, Rectangle};

pub type Rect = Rectangle<i32, Logical>;
pub type Id = u64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Horizontal,
    Vertical,
    Tabbed,
    Stacked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    fn axis(self) -> Mode {
        match self {
            Self::Left | Self::Right => Mode::Horizontal,
            _ => Mode::Vertical,
        }
    }

    fn forward(self) -> bool {
        matches!(self, Self::Right | Self::Down)
    }
}

#[derive(Clone, Debug)]
enum Node {
    Leaf(Id),
    Group(Tree),
}

impl Node {
    fn contains(&self, id: Id) -> bool {
        match self {
            Self::Leaf(i) => *i == id,
            Self::Group(t) => t.index(id).is_some(),
        }
    }

    fn visible(&self, skip: &[Id]) -> bool {
        match self {
            Self::Leaf(i) => !skip.contains(i),
            Self::Group(t) => t.children.iter().any(|n| n.visible(skip)),
        }
    }
}

#[derive(Default, Clone, Debug)]
pub struct Tree {
    mode: Mode,
    children: Vec<Node>,
    // Empty means equal shares. Explicit weights are pixel spans at the last resize.
    weights: Vec<i32>,
    selected: Option<Id>,
}

#[derive(Default, Debug)]
pub struct Scene {
    pub windows: Vec<(Id, Rect)>,
    pub headers: Vec<(Id, Rect, bool)>,
}

impl Tree {
    pub fn with_mode(mode: Mode) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }

    fn index(&self, id: Id) -> Option<usize> {
        self.children.iter().position(|c| c.contains(id))
    }

    fn container(&mut self, id: Id) -> Option<&mut Self> {
        let index = self.index(id)?;
        if matches!(self.children[index], Node::Leaf(_)) {
            return Some(self);
        }
        let Node::Group(child) = &mut self.children[index] else {
            unreachable!()
        };
        child.container(id)
    }

    pub fn select(&mut self, id: Id) {
        if let Some(index) = self.index(id) {
            self.selected = Some(id);
            if let Node::Group(child) = &mut self.children[index] {
                child.select(id);
            }
        }
    }

    pub fn insert(&mut self, id: Id, near: Option<Id>, floating: bool) {
        if let Some(group) = near.and_then(|other| self.container(other)) {
            group.children.push(Node::Leaf(id));
            group.weights.clear();
        } else {
            self.children.push(Node::Leaf(id));
            self.weights.clear();
        }
        // A float keeps its place for retiling without changing the tab behind it.
        if !floating {
            self.select(id);
        }
    }

    pub fn remove(&mut self, id: Id) {
        let Some(index) = self.index(id) else { return };
        if self.selected == Some(id) {
            self.selected = None;
        }
        if let Node::Group(child) = &mut self.children[index] {
            child.remove(id);
            if child.children.len() == 1 {
                self.children[index] = child.children.remove(0);
                return;
            }
            if !child.children.is_empty() {
                return;
            }
        }
        self.children.remove(index);
        self.weights.clear();
    }

    pub fn set_mode(&mut self, id: Id, mode: Mode, split: bool) -> Result<(), &'static str> {
        let group = self.container(id).ok_or("window not found")?;
        if split && group.children.len() > 1 {
            let index = group.index(id).unwrap();
            group.children[index] = Node::Group(Tree {
                mode,
                children: vec![Node::Leaf(id)],
                selected: Some(id),
                ..Tree::default()
            });
        } else {
            group.mode = mode;
            group.weights.clear();
        }
        self.select(id);
        Ok(())
    }

    pub fn toggle_split(&mut self, id: Id) -> Result<(), &'static str> {
        let group = self.container(id).ok_or("window not found")?;
        group.mode = if group.mode == Mode::Horizontal {
            Mode::Vertical
        } else {
            Mode::Horizontal
        };
        group.weights.clear();
        self.select(id);
        Ok(())
    }

    fn active(&self, skip: &[Id]) -> Option<Id> {
        self.selected
            .filter(|i| !skip.contains(i))
            .or_else(|| self.children.iter().find_map(|n| n.active(skip)))
    }

    fn visible(&self, skip: &[Id]) -> Vec<usize> {
        self.children
            .iter()
            .enumerate()
            .filter_map(|(i, n)| n.visible(skip).then_some(i))
            .collect()
    }

    fn spans(&self, indices: &[usize], length: i32) -> Vec<(i32, i32)> {
        let weight = |i: usize| i64::from(self.weights.get(i).copied().unwrap_or(1));
        let total: i64 = indices.iter().map(|&i| weight(i)).sum();
        let mut sum = 0;
        indices
            .iter()
            .map(|&i| {
                let from = sum * i64::from(length) / total;
                sum += weight(i);
                let to = sum * i64::from(length) / total;
                (from as i32, (to - from) as i32)
            })
            .collect()
    }

    // Split odd gaps consistently for layout and resize calculations.
    fn gap_insets(pos: usize, count: usize, gap: i32) -> (i32, i32) {
        let before = if pos == 0 { 0 } else { gap / 2 };
        let after = if pos + 1 == count { 0 } else { gap - gap / 2 };
        (before, after)
    }

    pub fn arrange(&self, area: Rect, skip: &[Id], scene: &mut Scene, tab_height: i32, gap: i32) {
        let indices = self.visible(skip);
        if indices.is_empty() || area.is_empty() {
            return;
        }
        let tab = self.mode == Mode::Tabbed;
        let vertical = self.mode == Mode::Vertical;
        let deck = tab || self.mode == Mode::Stacked;
        let count = indices.len() as i32;
        let height = if tab { 1 } else { count };
        let row = tab_height.min((area.size.h - 1) / height);
        let active = self.active(skip);
        let spans = self.spans(&indices, if vertical { area.size.h } else { area.size.w });
        for (pos, (&i, (start, extent))) in indices.iter().zip(spans).enumerate() {
            let mut rect = area;
            let node = &self.children[i];
            if deck {
                let chosen = active.is_some_and(|id| node.contains(id));
                let mut label = area;
                label.size.h = row;
                if tab {
                    label.loc.x += start;
                    label.size.w = extent;
                } else {
                    label.loc.y += pos as i32 * row;
                }
                if let Some(id) = node.active(skip) {
                    scene.headers.push((id, label, chosen));
                }
                if !chosen {
                    continue;
                }
                rect.loc.y += row * height;
                rect.size.h -= row * height;
            } else if vertical {
                rect.loc.y += start;
                rect.size.h = extent;
            } else {
                rect.loc.x += start;
                rect.size.w = extent;
            }
            if !deck && gap > 0 && extent > 0 {
                let (before, after) = Self::gap_insets(pos, indices.len(), gap);
                let inset = (before + after).min(extent - 1);
                if vertical {
                    rect.loc.y += before.min(inset);
                    rect.size.h -= inset;
                } else {
                    rect.loc.x += before.min(inset);
                    rect.size.w -= inset;
                }
            }
            if rect.is_empty() {
                continue;
            }
            match node {
                Node::Leaf(id) => scene.windows.push((*id, rect)),
                Node::Group(child) => child.arrange(rect, skip, scene, tab_height, gap),
            }
        }
    }

    pub fn resize(
        &mut self,
        id: Id,
        dir: Direction,
        delta: i32,
        area: Rect,
        skip: &[Id],
        (tab_height, gap): (i32, i32),
    ) -> bool {
        let Some(i) = self.index(id) else {
            return false;
        };
        let indices = self.visible(skip);
        let Some(pos) = indices.iter().position(|x| *x == i) else {
            return false;
        };
        let horizontal = self.mode == Mode::Horizontal;
        let spans = self.spans(&indices, if horizontal { area.size.w } else { area.size.h });
        if let Node::Group(child) = &mut self.children[i] {
            let mut rect = area;
            let (before, after) = Self::gap_insets(pos, indices.len(), gap);
            let length = (spans[pos].1 - before - after).max(1);
            match self.mode {
                Mode::Horizontal => rect.size.w = length,
                Mode::Vertical => rect.size.h = length,
                Mode::Tabbed => rect.size.h = (area.size.h - tab_height).max(1),
                Mode::Stacked => {
                    let rows = indices.len() as i32;
                    rect.size.h -= rows * tab_height.min((area.size.h - 1) / rows);
                }
            }
            if child.resize(id, dir, delta, rect, skip, (tab_height, gap)) {
                return true;
            }
        }
        if self.mode != dir.axis() {
            return false;
        }
        let Some(j) = adjacent(pos, indices.len(), dir.forward()) else {
            return false;
        };
        let a = spans[pos].1.saturating_add(delta);
        let b = spans[j].1.saturating_sub(delta);
        if a < 1 || b < 1 {
            return false;
        }
        self.weights = vec![1; self.children.len()];
        for (&idx, (_, span)) in indices.iter().zip(spans) {
            self.weights[idx] = span.max(1);
        }
        self.weights[i] = a;
        self.weights[indices[j]] = b;
        true
    }

    pub fn neighbor(&self, id: Id, dir: Direction, skip: &[Id]) -> Option<Id> {
        let i = self.index(id)?;
        if let Node::Group(child) = &self.children[i]
            && let Some(found) = child.neighbor(id, dir, skip)
        {
            return Some(found);
        }
        let axis = match self.mode {
            Mode::Tabbed => Mode::Horizontal,
            Mode::Stacked => Mode::Vertical,
            other => other,
        };
        if dir.axis() != axis {
            return None;
        }
        let indices = self.visible(skip);
        let pos = indices.iter().position(|x| *x == i)?;
        let j = adjacent(pos, indices.len(), dir.forward())?;
        self.children[indices[j]].active(skip)
    }

    pub fn relocate(&mut self, id: Id, target: Id, after: bool) {
        if id == target {
            return;
        }
        self.remove(id);
        if let Some(group) = self.container(target) {
            let at = group.index(target).unwrap() + usize::from(after);
            group.children.insert(at, Node::Leaf(id));
            group.weights.clear();
            self.select(id);
        } else {
            self.insert(id, None, false);
        }
    }
}

fn adjacent(index: usize, len: usize, forward: bool) -> Option<usize> {
    if forward {
        (index + 1 < len).then_some(index + 1)
    } else {
        index.checked_sub(1)
    }
}

impl Node {
    fn active(&self, skip: &[Id]) -> Option<Id> {
        match self {
            Self::Leaf(id) => (!skip.contains(id)).then_some(*id),
            Self::Group(group) => group.active(skip),
        }
    }
}

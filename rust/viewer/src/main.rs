#![cfg_attr(windows, windows_subsystem = "windows")]
slint::slint! {export { Viewer, Row, Mark } from "ui.slint";}
mod features;
mod jobs;
#[cfg(test)]
mod keyboard_tests;
use jobs::{Answer, Job, Pending, Task, Worker};
use picklede_viewer::{search::Pattern, watch::Watch, *};
use picklede_viewer::{
    selection::{Cursor, Kind},
    wrap::Fragment,
};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::{
    cell::RefCell,
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::Ordering,
};

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    Rc::new(VecModel::from(rows)).into()
}
fn row(a: impl Into<SharedString>, b: impl Into<SharedString>, tone: i32) -> Row {
    Row {
        a: a.into(),
        b: b.into(),
        tone,
        caret: -1,
        ..Default::default()
    }
}
fn absolute(p: &Path) -> Result<PathBuf> {
    std::path::absolute(p)
}
fn path_text(p: &Path) -> SharedString {
    p.to_string_lossy().as_ref().into()
}

struct Page {
    cursor: Cursor,
    pane: usize,
    visible: Vec<[Option<Fragment>; 3]>,
    plan: Option<review::Plan>,
    pan: usize,
    top: [usize; 3],
    third: Option<Source>,
    results: Vec<u64>,
    tabs: Vec<features::Tab>,
    current: usize,
    origin: Option<(u64, usize, usize)>,
    display: Vec<Row>,
    worker: Worker,
    work: Option<Pending>,
    left: Option<Source>,
    right: Option<Source>,
    paths: [PathBuf; 2],
    enc: Encoding,
    at: u64,
    marks: Vec<u64>,
    last: Option<u64>,
    g: bool,
    watch: Option<Watch>,
    dir: PathBuf,
    choices: Vec<PathBuf>,
    skip: usize,
    side: usize,
    tree_start: usize,
    more: bool,
    changes: bool,
}
impl Page {
    fn new() -> Self {
        Self {
            worker: Worker::new(),
            cursor: Cursor::default(),
            pane: 0,
            visible: vec![],
            plan: None,
            pan: 0,
            top: [0; 3],
            third: None,
            results: vec![],
            tabs: vec![Default::default()],
            current: 0,
            origin: None,
            display: vec![],
            work: None,
            left: None,
            right: None,
            paths: Default::default(),
            enc: Encoding::Utf8,
            at: 0,
            marks: Vec::new(),
            last: None,
            g: false,
            watch: None,
            dir: PathBuf::new(),
            choices: vec![],
            skip: 0,
            side: 0,
            tree_start: 0,
            more: false,
            changes: false,
        }
    }
    fn binary(ui: &Viewer) -> bool {
        ui.get_mode() == 2 || ui.get_mode() == 3 && ui.get_binary()
    }
    fn wrap(ui: &Viewer) -> bool {
        ui.get_wrap_lines() && !Self::binary(ui) && !ui.get_tree()
    }
    fn count(ui: &Viewer) -> usize {
        ui.get_capacity().clamp(1, HEX_ROWS as i32) as usize
    }
    fn len(&self) -> u64 {
        [&self.left, &self.right, &self.third]
            .into_iter()
            .flatten()
            .map(|s| s.stamp.len)
            .max()
            .unwrap_or(0)
    }
    fn stop(&mut self, ui: &Viewer) {
        self.work = None;
        ui.set_busy(false);
    }
    fn pause(&mut self, ui: &Viewer) {
        self.watch = None;
        ui.set_following(false);
    }
    fn submit(&mut self, ui: &Viewer, task: Task, at: u64) {
        self.stop(ui);
        self.pause(ui);
        self.work = Some(self.worker.submit(Job {
            task,
            at,
            a: self.paths[0].clone(),
            b: self.paths[1].clone(),
            encoding: self.enc,
            stamp: self.left.as_ref().map(|s| s.stamp.clone()),
            other: self.right.as_ref().map(|s| s.stamp.clone()),
        }));
        ui.set_note("Scanning…".into());
        ui.set_busy(true);
    }
    fn pick(&mut self, ui: &Viewer) -> Result<()> {
        let mut items = Vec::new();
        let mut choices = Vec::new();
        for entry in fs::read_dir(&self.dir)?.skip(self.skip).take(200) {
            let entry = entry?;
            let name = entry.file_name();
            items.push(SharedString::from(format!(
                "{}{}",
                name.to_string_lossy(),
                if entry.file_type()?.is_dir() { "/" } else { "" }
            )));
            choices.push(entry.path());
        }
        if items.is_empty() && self.skip > 0 {
            self.skip -= 200;
            return Ok(());
        }
        self.choices = choices;
        ui.set_folder(path_text(&self.dir));
        ui.set_choices(model(items));
        ui.set_picking(true);
        Ok(())
    }
    fn choose(&mut self, ui: &Viewer, path: PathBuf) -> Result<()> {
        if self.side == 2 {
            ui.set_third_path(path_text(&path))
        } else if self.side == 1 {
            ui.set_right_path(path_text(&path))
        } else {
            ui.set_left_path(path_text(&path))
        }
        ui.set_picking(false);
        if ui.get_mode() != 3 {
            self.action(ui, "open")?
        }
        Ok(())
    }
    fn tree(&mut self, ui: &Viewer) {
        ui.set_rows(model(vec![]));
        ui.set_status("Folder comparison • Pending".into());
        self.submit(
            ui,
            Task::Tree(
                self.tree_start,
                self.changes,
                ui.get_include_mask().to_string(),
                ui.get_exclude_mask().to_string(),
            ),
            0,
        )
    }
    fn open(&mut self, ui: &Viewer, reset: bool) -> Result<()> {
        self.stop(ui);
        self.pause(ui);
        self.last = None;
        ui.set_picking(false);
        ui.set_tree(false);
        ui.set_rows(model(vec![]));
        ui.set_status("".into());
        self.cursor = Cursor::default();
        self.pane = 0;
        self.visible.clear();
        self.display.clear();
        self.third = None;
        ui.set_needs_index(false);
        ui.set_third_open(false);
        self.pan = 0;
        self.plan = None;
        self.origin = None;
        self.top = [0; 3];
        self.results.clear();
        ui.set_results(model(vec![]));
        ui.set_overview(model(vec![]));
        self.left = None;
        self.right = None;
        if reset {
            self.at = 0;
            self.marks.clear();
        }
        if ui.get_left_path().is_empty() {
            return Ok(());
        }
        let a = absolute(Path::new(ui.get_left_path().as_str()))?;
        let compare = ui.get_mode() == 3;
        if compare && ui.get_right_path().is_empty() {
            return Err(invalid("Choose a second file or folder"));
        }
        let b = if compare {
            absolute(Path::new(ui.get_right_path().as_str()))?
        } else {
            PathBuf::new()
        };
        self.paths = [a, b];
        if compare && self.paths.iter().all(|p| p.is_dir()) {
            ui.set_tree(true);
            self.tree_start = 0;
            self.changes = false;
            self.tree(ui);
            return Ok(());
        }
        let mut left = Source::open(&self.paths[0])?;
        if compare {
            self.right = Some(Source::open(&self.paths[1])?);
            if ui.get_triple() && !Self::binary(ui) {
                if ui.get_third_path().is_empty() {
                    return Err(invalid("Choose a third file"));
                }
                self.third = Some(Source::open(&absolute(Path::new(
                    ui.get_third_path().as_str(),
                ))?)?);
                ui.set_third_open(true);
            }
        }
        self.enc = match ui.get_codec() {
            1 => Encoding::Utf8,
            2 => Encoding::Le,
            3 => Encoding::Be,
            4 => Encoding::Big5,
            _ => Encoding::detect(&left.read(0, 4)?),
        };
        self.left = Some(left);
        self.tab_labels(ui);
        self.at = self.at.min(self.len());
        ui.set_note(
            if compare {
                "Byte-aligned preview • Use Next diff to scan"
            } else {
                "h j k l   Move     v   Select     V   Lines     Ctrl+V   Block     y   Copy     /   Search     :   Jump     p   Paste"
            }
            .into(),
        );
        if reset && ui.get_mode() == 0 {
            if let Err(error) = self.follow(ui) {
                self.pause(ui);
                self.end(ui)?;
                ui.set_note(format!("Follow unavailable • {error}").into());
            }
        }
        self.paint(ui)
    }
    fn paint(&mut self, ui: &Viewer) -> Result<()> {
        let count = Self::count(ui);
        let len = self.len();
        let at = self.at;
        let binary = Self::binary(ui);
        let enc = self.enc;
        let cols = Self::cols(ui);
        if self.right.is_some() && !binary && (!ui.get_raw() || self.third.is_some()) {
            if self.plan.as_ref().is_none_or(|p| p.columns != cols) {
                return self.prepare_plan(ui);
            }
            return self.aligned(ui);
        }
        self.position(ui)?;
        let Some(left) = self.left.as_mut() else {
            return Ok(());
        };
        let mut pairs = std::collections::BTreeMap::new();
        for (side, f) in std::iter::once(left)
            .chain(self.right.iter_mut())
            .enumerate()
        {
            let mut index = 0;
            let mut prior = None;
            for part in f.fragments(at, enc, cols, binary, ROWS)? {
                if prior != Some(part.line) {
                    index = 0;
                    prior = Some(part.line);
                }
                let pair = pairs
                    .entry((part.line, index))
                    .or_insert_with(|| [None, None, None]);
                pair[side] = Some(part);
                index += 1;
            }
        }
        let mut visible = Vec::new();
        let mut rows = Vec::new();
        let q = ui.get_needle().to_string();
        let regex = if ui.get_mode() == 0 && ui.get_pattern() && !q.is_empty() {
            Some(
                regex::RegexBuilder::new(&q)
                    .size_limit(1 << 20)
                    .build()
                    .map_err(io::Error::other)?,
            )
        } else {
            None
        };
        for mut pair in pairs.into_values() {
            let [a, b, _] = pair.each_ref().map(|p| p.as_ref().map(|r| r.text.as_str()));
            let text = a.unwrap_or("");
            let hit = !q.is_empty()
                && regex
                    .as_ref()
                    .map_or_else(|| text.contains(&q), |r| r.is_match(text));
            if ui.get_mode() == 0 && ui.get_filtered() && !hit {
                continue;
            }
            let tone = if ui.get_mode() == 3 && a != b {
                1
            } else if hit
                || ui.get_mode() == 0 && ["ERROR", "WARN", "FATAL"].iter().any(|t| text.contains(t))
            {
                2
            } else {
                0
            };
            let mut view = row(text, b.unwrap_or(""), tone);
            if !binary {
                for part in pair.iter_mut().flatten() {
                    part.line = self.origin.map_or(0, |p| p.1 + part.line);
                }
                Self::decorate(ui, &pair, &mut view, false);
            }
            rows.push(view);
            visible.push(pair);
            if visible.len() == count {
                break;
            }
        }
        if rows.is_empty() {
            rows.push(row(
                if at >= len {
                    "End of file"
                } else {
                    "No matches on this page. Use Next to search ahead."
                },
                "",
                2,
            ))
        }
        self.present(ui, rows, visible)
    }
    fn present(
        &mut self,
        ui: &Viewer,
        rows: Vec<Row>,
        visible: Vec<[Option<Fragment>; 3]>,
    ) -> Result<()> {
        self.display = rows;
        self.visible = visible;
        if !self.visible.is_empty() {
            if !self.visible.iter().any(|pair| pair[self.pane].is_some()) {
                self.pane = (0..3)
                    .find(|&side| self.visible.iter().any(|p| p[side].is_some()))
                    .unwrap_or(0);
                self.cursor = Cursor::default();
            }
            let locate = |offset| {
                self.visible
                    .iter()
                    .filter_map(|pair| pair[self.pane].as_ref()?.locate(offset))
                    .next()
            };
            if let Some((_, ref mut anchor)) = self.cursor.anchor {
                if let Some(p) = locate(anchor.cell.start) {
                    *anchor = p
                } else {
                    anchor.line = usize::MAX
                }
            }
            if let Some(point) = locate(self.cursor.point.cell.start) {
                self.cursor.point = point;
            } else if let Some(first) = self
                .visible
                .iter()
                .find_map(|pair| pair[self.pane].as_ref())
            {
                self.cursor.vertical(first);
            }
        }
        self.draw(ui);
        Ok(())
    }
    fn cols(ui: &Viewer) -> usize {
        if Self::wrap(ui) {
            ui.get_columns() as usize
        } else {
            0
        }
    }
    fn caret_offset(&self) -> u64 {
        // A jump into a multibyte character must round-trip through Hex exactly.
        let cell = self.cursor.point.cell;
        if self.visible.is_empty() || (cell.start..cell.end).contains(&self.at) {
            self.at
        } else {
            cell.start
        }
    }
    fn draw(&mut self, ui: &Viewer) {
        let mut rows = self.display.clone();
        for (view, pair) in rows.iter_mut().zip(&self.visible) {
            let Some(part) = &pair[self.pane] else {
                continue;
            };
            view.right = self.pane == 1;
            view.side = self.pane as i32;
            if self.cursor.point.row == part.at {
                view.caret = self.cursor.point.cell.col as i32;
            }
            if let Some(range) = self.cursor.highlight(part) {
                view.begin = range.start as i32;
                view.finish = range.end as i32;
            }
        }
        ui.set_rows(model(rows));
        let at = self.caret_offset();
        let len = self.len();
        let label = match self.enc {
            Encoding::Utf8 => "UTF-8",
            Encoding::Le => "UTF-16 LE",
            Encoding::Be => "UTF-16 BE",
            Encoding::Big5 => "Big5",
        };
        let detail = self.details(ui);
        ui.set_status(
            format!(
                "{detail}Byte {at} / {len}     0x{at:X}     {label}     {} bookmarks     {}",
                self.marks.len(),
                match self.cursor.anchor {
                    Some((Kind::Character, _)) => "Visual",
                    Some((Kind::Line, _)) => "Visual line",
                    Some((Kind::Block, _)) => "Visual block",
                    None if ui.get_following() => "Following",
                    None => "Read only",
                }
            )
            .into(),
        );
    }
    fn point(&mut self, ui: &Viewer, y: i32, x: i32, right: bool, drag: bool) {
        self.pick_point(ui, y, x, right as usize, drag)
    }
    fn pick_point(&mut self, ui: &Viewer, y: i32, x: i32, side: usize, drag: bool) {
        if self.visible.is_empty() || (drag && self.pane != side) {
            return;
        }
        let index = (y.max(0) as usize).min(self.visible.len() - 1);
        let Some(part) = &self.visible[index][side] else {
            return;
        };
        let point = part.hit(x.max(0) as usize, Self::binary(ui));
        self.stop(ui);
        self.pause(ui);
        self.pane = side;
        self.cursor.place(point, drag);
        self.draw(ui);
    }
    fn motion(&mut self, ui: &Viewer, key: &str) -> Result<()> {
        let index = self
            .visible
            .iter()
            .position(|pair| {
                pair[self.pane]
                    .as_ref()
                    .is_some_and(|row| row.at == self.cursor.point.row)
            })
            .ok_or_else(|| invalid("No text at the cursor"))?;
        let row = self.visible[index][self.pane].as_ref().unwrap();
        match key {
            "v" => self.cursor.select(Kind::Character),
            "V" => self.cursor.select(Kind::Line),
            "block" => self.cursor.select(Kind::Block),
            "y" | "copy" => {
                let source = if self.pane == 2 {
                    &mut self.third
                } else if self.pane == 0 {
                    &mut self.left
                } else {
                    &mut self.right
                };
                let value = source.as_mut().unwrap().copy_selection(
                    &self.cursor,
                    self.enc,
                    Self::cols(ui),
                    Self::binary(ui),
                )?;
                if value.is_empty() {
                    return Err(invalid("Selection is empty"));
                }
                ui.invoke_copy_text(value.into());
                self.cursor.anchor = None;
                ui.set_note("Copied to clipboard".into());
            }
            "h" | "l" => {
                let right = key == "l";
                let before = self.cursor.point.cell;
                self.cursor.horizontal(row, right);
                if before == self.cursor.point.cell && (Self::wrap(ui) || Self::binary(ui)) {
                    let neighbour = if right {
                        self.visible.get(index + 1)
                    } else {
                        index.checked_sub(1).map(|i| &self.visible[i])
                    };
                    if let Some(part) = neighbour.and_then(|pair| pair[self.pane].as_ref())
                        && (Self::binary(ui) || row.line == part.line)
                    {
                        self.cursor
                            .move_to(part.hit(if right { 0 } else { usize::MAX }, false));
                    }
                }
                if !Self::wrap(ui)
                    && !Self::binary(ui)
                    && self.cursor.point.cell.col >= ui.get_columns() as usize
                {
                    self.at = self.caret_offset();
                    return self.paint(ui);
                }
            }
            "j" | "k" => {
                let down = key == "j";
                let next = if down {
                    self.visible[index + 1..]
                        .iter()
                        .find_map(|p| p[self.pane].as_ref())
                } else {
                    self.visible[..index]
                        .iter()
                        .rev()
                        .find_map(|p| p[self.pane].as_ref())
                };
                if let Some(part) = next {
                    self.cursor.vertical(part);
                } else {
                    if self.plan.is_some() {
                        return self.plan_motion(ui, if down { "wheel-down" } else { "wheel-up" });
                    }
                    let old = self.at;
                    let source = if self.pane == 2 {
                        &mut self.third
                    } else if self.pane == 0 {
                        &mut self.left
                    } else {
                        &mut self.right
                    };
                    let f = source.as_mut().unwrap();
                    let delta = if down { 1 } else { -1 };
                    let next = if Self::binary(ui) {
                        old.saturating_add_signed(delta as i64 * 16)
                    } else if Self::wrap(ui) {
                        f.step_rows(old, self.enc, Self::cols(ui), delta)?
                    } else {
                        f.move_lines(old, delta, self.enc)?
                    };
                    if next == old
                        || next >= f.stamp.len
                        || down && self.visible.len() < Self::count(ui)
                    {
                        return Ok(());
                    }
                    self.at = next;
                    self.paint(ui)?;
                    let edge = if down {
                        self.visible.last()
                    } else {
                        self.visible.first()
                    };
                    if let Some(part) = edge.and_then(|p| p[self.pane].as_ref()) {
                        self.cursor.vertical(part)
                    }
                }
            }
            _ => {}
        }
        self.draw(ui);
        Ok(())
    }
    fn end(&mut self, ui: &Viewer) -> Result<()> {
        let count = Self::count(ui);
        self.at = if Self::binary(ui) {
            self.len().saturating_sub((count * 16) as u64)
        } else if let Some(f) = self
            .left
            .iter_mut()
            .chain(self.right.iter_mut())
            .max_by_key(|f| f.stamp.len)
        {
            if Self::wrap(ui) {
                f.step_rows(
                    f.stamp.len,
                    self.enc,
                    ui.get_columns() as usize,
                    -(count as i32),
                )?
            } else {
                f.tail(self.enc, count)?
            }
        } else {
            0
        };
        Ok(())
    }
    fn follow(&mut self, ui: &Viewer) -> Result<()> {
        self.watch = Some(Watch::new(
            self.paths[0]
                .parent()
                .ok_or_else(|| invalid("Open a file first"))?,
        )?);
        ui.set_following(true);
        self.update(ui, true)?;
        Ok(())
    }
    fn update(&mut self, ui: &Viewer, force: bool) -> Result<()> {
        let next = Source::open(&self.paths[0])?;
        let old = &self
            .left
            .as_ref()
            .ok_or_else(|| invalid("Open a file"))?
            .stamp;
        if next.stamp != *old {
            let change = old.change(&next.stamp);
            if change != "Appended" {
                self.marks.clear();
                ui.set_note(format!("Log {change} • Previous bookmarks cleared").into());
            }
            self.last = None;
        } else if !force {
            return Ok(());
        }
        self.cursor = Cursor::default();
        self.left = Some(next);
        self.end(ui)?;
        self.paint(ui)
    }
    fn tick(&mut self, ui: &Viewer) -> Result<()> {
        if let Some(w) = &mut self.watch
            && w.changed()?
        {
            self.update(ui, false)?
        }
        let Some(p) = self.work.as_ref() else {
            return Ok(());
        };
        let answer = match p.response.try_recv() {
            Ok(answer) => answer,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                let at = p.progress.load(Ordering::Relaxed);
                if !ui.get_tree() {
                    ui.set_note(format!("Scanning at byte {at} of {}…", self.len()).into())
                }
                return Ok(());
            }
            Err(_) => Err(invalid("Worker stopped")),
        };
        self.stop(ui);
        match answer? {
            Answer::Plan(plan) => {
                file_check(&self.left)?;
                file_check(&self.right)?;
                file_check(&self.third)?;
                self.install_plan(ui, plan)?;
            }
            Answer::Position(at, line, col) => {
                file_check(&self.left)?;
                if self.at == at {
                    self.origin = Some((at, line, col));
                    self.paint(ui)?;
                    ui.set_note("Position indexed".into());
                }
            }
            Answer::Results(mut hits) => {
                file_check(&self.left)?;
                let more = hits.len() > review::MAX_RESULTS;
                hits.truncate(review::MAX_RESULTS);
                ui.set_results(model(
                    hits.iter()
                        .enumerate()
                        .map(|(i, n)| format!("{}    Byte {}    0x{:X}", i + 1, n, n).into())
                        .collect(),
                ));
                self.results = hits;
                ui.set_note(
                    format!(
                        "{} matches{}",
                        self.results.len(),
                        if more { " • showing first 500" } else { "" }
                    )
                    .into(),
                );
            }
            Answer::Offset(result) => {
                if let Some(f) = &self.left {
                    f.verify()?
                }
                if let Some(f) = &self.right {
                    f.verify()?
                }
                if let Some(offset) = result {
                    self.cursor = Cursor::default();
                    self.at = offset;
                    self.seek_plan(offset);
                    self.last = Some(offset);
                    ui.set_note(format!("Found at byte {offset}").into());
                    self.paint(ui)?;
                } else {
                    ui.set_note("No match in the scanned range".into())
                }
            }
            Answer::Entries(entries, more) => {
                self.more = more;
                let mut rows = Vec::new();
                for (path, status) in entries.iter().take(Self::count(ui)) {
                    rows.push(row(
                        format!("{status:?}    {}", path.display()),
                        "",
                        if *status == compare::Status::Equal {
                            0
                        } else {
                            2
                        },
                    ));
                }
                if rows.is_empty() {
                    rows.push(row("No entries in this range", "", 0))
                }
                ui.set_rows(model(rows));
                ui.set_note("Left → right    •    Added means present only on the right".into());
                ui.set_status(
                    format!(
                        "{}    •    From entry {}    •    {}",
                        if self.changes {
                            "Differences"
                        } else {
                            "All entries"
                        },
                        self.tree_start + 1,
                        if more || entries.len() > Self::count(ui) {
                            "More available"
                        } else {
                            "Complete"
                        }
                    )
                    .into(),
                );
                self.more |= entries.len() > Self::count(ui);
            }
        }
        Ok(())
    }
    fn action(&mut self, ui: &Viewer, key: &str) -> Result<()> {
        let gg = self.g && key == "g";
        self.g = key == "g" && !gg;
        if self.g {
            return Ok(());
        }
        let key = if gg { "start" } else { key };
        let count = Self::count(ui);
        if key == "display" {
            if self.left.is_some() {
                return self.paint(ui);
            }
            return Ok(());
        }
        if key == "hide-results" {
            ui.set_results(model(vec![]));
            return Ok(());
        }
        if key == "third" {
            if !ui.get_triple() && self.right.is_some() {
                return self.open(ui, false);
            }
            return Ok(());
        }
        if key == "wrap" {
            self.pan = 0;
            if !self.visible.is_empty() {
                self.at = self.caret_offset();
            }
            ui.set_note(
                if ui.get_wrap_lines() {
                    "Wrap on • Scroll by visual line"
                } else {
                    "Wrap off • Use ← and → to move horizontally"
                }
                .into(),
            );
            return self.paint(ui);
        }
        self.stop(ui);
        match key {
            "browse-left" | "browse-right" | "browse-third" => {
                self.side = if key == "browse-third" {
                    2
                } else {
                    usize::from(key == "browse-right")
                };
                let path = if self.side == 2 {
                    ui.get_third_path()
                } else if self.side == 0 {
                    ui.get_left_path()
                } else {
                    ui.get_right_path()
                };
                let path = if path.is_empty() {
                    std::env::current_dir()?
                } else {
                    absolute(Path::new(path.as_str()))?
                };
                self.dir = if path.is_dir() {
                    path
                } else {
                    path.parent()
                        .filter(|p| p.is_dir())
                        .map(Path::to_owned)
                        .unwrap_or(std::env::current_dir()?)
                };
                self.skip = 0;
                return self.pick(ui);
            }
            "parent" => {
                self.dir.pop();
                self.skip = 0;
                return self.pick(ui);
            }
            "pick-next" | "pick-prev" => {
                self.skip = if key == "pick-next" {
                    self.skip + 200
                } else {
                    self.skip.saturating_sub(200)
                };
                return self.pick(ui);
            }
            "folder" => return self.choose(ui, self.dir.clone()),
            "dismiss" | "cancel" => {
                ui.set_picking(false);
                self.cursor.anchor = None;
                if self.left.is_some() {
                    self.draw(ui)
                }
                ui.set_note("Cancelled".into());
                return Ok(());
            }
            "open" => return self.open(ui, true),
            "refresh" | "codec" | "mode" => {
                let changed = absolute(Path::new(ui.get_left_path().as_str()))
                    .ok()
                    .as_ref()
                    != Some(&self.paths[0]);
                if changed || key == "refresh" {
                    self.marks.clear()
                }
                if !self.visible.is_empty() {
                    self.at = self.caret_offset();
                }
                return self.open(ui, false);
            }
            _ => {}
        }
        if ui.get_tree() {
            match key {
                "start" => {
                    self.tree_start = 0;
                    self.changes = false;
                }
                "diff" | "prior-diff" => {
                    if !self.changes {
                        self.tree_start = 0;
                        self.changes = true
                    } else if key == "prior-diff" {
                        self.tree_start = self.tree_start.saturating_sub(count)
                    } else if self.more {
                        self.tree_start += count
                    }
                }
                "up" | "k" | "wheel-up" | "prev" | "N" => {
                    self.tree_start = self.tree_start.saturating_sub(count)
                }
                "down" | "j" | "wheel-down" | "next" | "n" if self.more => self.tree_start += count,
                _ => return Err(invalid("Use Page up, Page down or Next diff for folders")),
            }
            self.tree(ui);
            return Ok(());
        }
        let Some(_) = &self.left else {
            return Err(invalid("Open a file first"));
        };
        if key == "follow" && !ui.get_following() {
            self.follow(ui)?;
            return self.paint(ui);
        }
        if !matches!(key, "mark" | "filter") {
            self.pause(ui)
        }
        if ui.get_mode() == 0 {
            // A paused log keeps its cursor while new output arrives.
            let src = self.left.as_mut().unwrap();
            let current = Source::open(&src.path)?;
            if src.stamp.change(&current.stamp) == "Appended" {
                *src = current;
            }
        }
        file_check(&self.left)?;
        file_check(&self.right)?;
        file_check(&self.third)?;
        if self.plan.is_some()
            && matches!(
                key,
                "pane0"
                    | "pane1"
                    | "pane2"
                    | "start"
                    | "G"
                    | "up"
                    | "down"
                    | "wheel-up"
                    | "wheel-down"
                    | "sync"
                    | "changes"
                    | "diff"
                    | "prior-diff"
            )
        {
            return self.plan_motion(ui, key);
        }
        let binary = Self::binary(ui);
        let len = self.len();
        let key = match key {
            "left" if binary || Self::wrap(ui) => "h",
            "right" if binary || Self::wrap(ui) => "l",
            k => k,
        };
        if matches!(
            key,
            "h" | "j" | "k" | "l" | "v" | "V" | "block" | "copy" | "y"
        ) {
            return self.motion(ui, key);
        }
        if self.plan.is_some() && !Self::wrap(ui) && matches!(key, "left" | "right") {
            let step = (ui.get_columns() as usize / 2).clamp(1, 32);
            if key == "left" {
                self.pan = self.pan.saturating_sub(step);
            } else if self
                .visible
                .iter()
                .flatten()
                .flatten()
                .any(|p| p.cells.last().is_some_and(|c| c.edge() > step))
            {
                self.pan += step;
            }
            self.cursor = Cursor::default();
            return self.aligned(ui);
        }
        let caret = self.caret_offset();
        match key {
            "index" => {
                self.submit(ui, Task::Position, self.at);
                return Ok(());
            }
            "follow" | "filter" => {}
            "all" => {
                let p = Pattern::new(
                    ui.get_needle().as_str(),
                    self.enc,
                    binary,
                    ui.get_pattern() && ui.get_mode() < 2,
                )?;
                self.submit(ui, Task::All(p), 0);
                return Ok(());
            }
            "bracket" if !binary => {
                self.submit(ui, Task::Bracket, caret);
                return Ok(());
            }
            "mark" => {
                if let Ok(idx) = self.marks.binary_search(&caret) {
                    self.marks.remove(idx);
                } else {
                    if self.marks.len() >= 256 {
                        return Err(invalid("Bookmark limit reached"));
                    }
                    self.marks.push(caret);
                    self.marks.sort_unstable();
                }
            }
            "recall" => {
                self.at = *self
                    .marks
                    .iter()
                    .find(|&&n| n > caret)
                    .or(self.marks.first())
                    .ok_or_else(|| invalid("No bookmarks"))?
            }
            "left" => self.at = self.at.saturating_sub(if binary { 1 } else { 32 }),
            "right" => self.at = self.at.saturating_add(if binary { 1 } else { 32 }).min(len),
            "G" => self.end(ui)?,
            "start" => self.at = 0,
            "wheel-down" | "wheel-up" | "down" | "up" => {
                let mut delta = if matches!(key, "down" | "up") {
                    count as i32
                } else {
                    1
                };
                if matches!(key, "up" | "wheel-up") {
                    delta = -delta;
                }
                if binary {
                    self.at = self.at.saturating_add_signed(delta as i64 * 16).min(len)
                } else if let Some(f) = self
                    .left
                    .iter_mut()
                    .chain(self.right.iter_mut())
                    .max_by_key(|f| f.stamp.len)
                {
                    self.at = if Self::wrap(ui) {
                        f.step_rows(self.at, self.enc, ui.get_columns() as usize, delta)?
                    } else {
                        f.move_lines(self.at, delta, self.enc)?
                    };
                }
            }
            "jump" => {
                let jump = ui.get_jump();
                if let Some(line) = jump.trim().strip_prefix(':') {
                    self.submit(ui, Task::Line(offset(line)?), 0);
                    return Ok(());
                }
                let n = offset(jump.as_str())?;
                if n > len {
                    return Err(invalid("Offset exceeds file size"));
                }
                self.at = n;
                self.seek_plan(n);
            }
            "find" | "n" | "N" | "next" | "prev" | "diff" | "prior-diff" => {
                let rev = matches!(key, "N" | "prev" | "prior-diff");
                let start = if !rev && key != "find" && self.last == Some(caret) {
                    caret.saturating_add(1)
                } else {
                    caret
                };
                let task = if matches!(key, "diff" | "prior-diff") {
                    if self.right.is_none() {
                        return Err(invalid("Choose two files first"));
                    }
                    Task::Difference(rev)
                } else {
                    Task::Find(
                        Pattern::new(
                            ui.get_needle().as_str(),
                            self.enc,
                            binary,
                            ui.get_pattern() && ui.get_mode() < 2,
                        )?,
                        rev,
                    )
                };
                self.submit(ui, task, start);
                return Ok(());
            }
            _ => return Ok(()),
        }
        if !matches!(key, "mark" | "follow") {
            if matches!(key, "up" | "down" | "wheel-down" | "wheel-up") {
                self.cursor.point = Default::default();
            } else {
                self.cursor = Cursor::default();
            }
        }
        self.last = None;
        ui.set_note("Read only".into());
        self.paint(ui)
    }
}
fn file_check(file: &Option<Source>) -> Result<()> {
    if let Some(f) = file {
        f.verify()?
    }
    Ok(())
}

fn theme(ui: &Viewer) {
    let themes: serde_json::Value =
        serde_json::from_str(include_str!("../../../session/themes.json")).unwrap();
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")));
    let settings: serde_json::Value = base
        .and_then(|root| {
            use std::io::Read;
            let f = fs::File::open(root.join("picklede/desktop.json")).ok()?;
            serde_json::from_reader(f.take(65536)).ok()
        })
        .unwrap_or_default();
    let name = settings["theme"].as_str().unwrap_or("Cinder");
    for set in [&themes[name], &settings["custom_themes"][name]] {
        let color = |i: usize| {
            let v = set[i].as_str()?;
            if v.len() != 6 {
                return None;
            }
            Some(slint::Color::from_argb_encoded(
                0xff000000 | u32::from_str_radix(v, 16).ok()?,
            ))
        };
        if let (Some(a), Some(b), Some(c), Some(d)) = (color(0), color(1), color(2), color(3)) {
            ui.set_dark(
                u32::from(a.red()) * 299 + u32::from(a.green()) * 587 + u32::from(a.blue()) * 114
                    < 128000,
            );
            ui.set_paper(a);
            ui.set_ink(b);
            ui.set_accent(c);
            ui.set_surface(d);
            break;
        }
    }
    if cfg!(windows) {
        ui.set_mono("Consolas".into())
    }
}
fn report(ui: &Viewer, result: Result<()>) {
    if let Err(err) = result {
        ui.set_note(err.to_string().into());
    }
}
fn main() -> std::result::Result<(), slint::PlatformError> {
    let ui = Viewer::new()?;
    #[cfg(unix)]
    slint::set_xdg_app_id("org.picklede.Viewer")?;
    theme(&ui);
    let state = Rc::new(RefCell::new(Page::new()));
    let handle = ui.as_weak();
    let s = state.clone();
    features::callbacks(&ui, &state);
    ui.on_act(move |key| {
        let Some(ui) = handle.upgrade() else { return };
        if key == "refresh" {
            theme(&ui)
        }
        report(&ui, s.borrow_mut().action(&ui, key.as_str()));
        if !ui.get_picking() {
            ui.invoke_focus_page();
        }
    });
    let handle = ui.as_weak();
    let s = state.clone();
    ui.on_point(move |y, x, right, drag| {
        if let Some(ui) = handle.upgrade() {
            s.borrow_mut().point(&ui, y, x, right, drag);
        }
    });
    let handle = ui.as_weak();
    let s = state.clone();
    ui.on_choose(move |index| {
        let Some(ui) = handle.upgrade() else { return };
        let mut page = s.borrow_mut();
        let Some(path) = page.choices.get(index as usize).cloned() else {
            return;
        };
        if path.is_dir() {
            page.dir = path;
            page.skip = 0;
            report(&ui, page.pick(&ui))
        } else {
            report(&ui, page.choose(&ui, path));
            ui.invoke_focus_page();
        }
    });
    let mut args = std::env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|p| p == "--") {
        args.next();
    }
    if let Some(path) = args.next() {
        let p = PathBuf::from(path);
        ui.set_left_path(path_text(&p));
        if let Some(other) = args.next() {
            if let Some(third) = args.next() {
                ui.set_triple(true);
                ui.set_third_path(path_text(Path::new(&third)));
            }
            ui.set_right_path(path_text(Path::new(&other)));
            ui.set_mode(3)
        } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("log")) {
            ui.set_mode(0)
        }
        report(&ui, state.borrow_mut().action(&ui, "open"));
    } else {
        ui.set_note("Open a file to start. Choose Compare for two files or folders.".into());
    }
    let handle = ui.as_weak();
    let s = state.clone();
    ui.on_resized(move || {
        let Some(ui) = handle.upgrade() else { return };
        if ui.get_picking() {
            return;
        }
        if let Ok(mut page) = s.try_borrow_mut() {
            if ui.get_following() {
                report(&ui, page.end(&ui).and_then(|_| page.paint(&ui)));
            } else if !ui.get_tree() && page.left.is_some() {
                let cursor = page.caret_offset();
                let was_visible = !page.visible.is_empty();
                report(&ui, page.paint(&ui));
                if was_visible && page.caret_offset() != cursor {
                    page.at = cursor;
                    page.cursor = Cursor::default();
                    report(&ui, page.paint(&ui));
                }
            }
        }
    });
    let handle = ui.as_weak();
    state.borrow().tab_labels(&ui);
    ui.on_pulse(move || {
        if let Some(ui) = handle.upgrade() {
            report(&ui, state.borrow_mut().tick(&ui))
        }
    });
    ui.run()
}

use super::*;
use unicode_segmentation::UnicodeSegmentation;
#[derive(Default)]
pub(super) struct Tab {
    paths: [SharedString; 3],
    mode: i32,
    codec: i32,
    at: u64,
    wrap: bool,
    binary: bool,
    triple: bool,
    marks: Vec<u64>,
    raw: bool,
    changes_only: bool,
    spaces: bool,
    fold_case: bool,
    empty_lines: bool,
    eol: bool,
    synced: bool,
    pattern: bool,
    ignore: SharedString,
    include_mask: SharedString,
    exclude_mask: SharedString,
    needle: SharedString,
}
impl Page {
    pub(super) fn tab_labels(&self, ui: &Viewer) {
        let names = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let path = if self.current == i {
                    ui.get_left_path()
                } else {
                    t.paths[0].clone()
                };
                let name = Path::new(path.as_str())
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("New");
                format!("{} {}", i + 1, name.chars().take(10).collect::<String>()).into()
            })
            .collect();
        ui.set_tabs(model(names));
        ui.set_current_tab(self.current as i32)
    }
    fn switch(&mut self, ui: &Viewer, index: i32) -> Result<()> {
        if index == -1 && self.tabs.len() >= 6 {
            return Err(invalid("Six tabs already open"));
        }
        if index >= 0 && index as usize >= self.tabs.len() {
            return Ok(());
        }
        self.tabs[self.current] = Tab {
            paths: [ui.get_left_path(), ui.get_right_path(), ui.get_third_path()],
            mode: ui.get_mode(),
            codec: ui.get_codec(),
            at: self.caret_offset(),
            wrap: ui.get_wrap_lines(),
            binary: ui.get_binary(),
            triple: ui.get_triple(),
            marks: std::mem::take(&mut self.marks),
            raw: ui.get_raw(),
            changes_only: ui.get_changes_only(),
            spaces: ui.get_spaces(),
            fold_case: ui.get_fold_case(),
            empty_lines: ui.get_empty_lines(),
            eol: ui.get_eol(),
            synced: ui.get_synced(),
            pattern: ui.get_pattern(),
            ignore: ui.get_ignore(),
            include_mask: ui.get_include_mask(),
            exclude_mask: ui.get_exclude_mask(),
            needle: ui.get_needle(),
        };
        if index == -2 {
            self.tabs.remove(self.current);
            self.current = self.current.saturating_sub(1);
        }
        if index == -1 || self.tabs.is_empty() {
            self.current = self.tabs.len();
            self.tabs.push(Tab {
                mode: 1,
                synced: true,
                wrap: true,
                ..Default::default()
            })
        }
        if index >= 0 {
            self.current = index as usize;
        }
        let t = &mut self.tabs[self.current];
        ui.set_mode(t.mode);
        ui.set_codec(t.codec);
        ui.set_wrap_lines(t.wrap);
        ui.set_binary(t.binary);
        ui.set_triple(t.triple);
        ui.set_left_path(t.paths[0].clone());
        ui.set_right_path(t.paths[1].clone());
        ui.set_third_path(t.paths[2].clone());
        ui.set_raw(t.raw);
        ui.set_changes_only(t.changes_only);
        ui.set_spaces(t.spaces);
        ui.set_fold_case(t.fold_case);
        ui.set_empty_lines(t.empty_lines);
        ui.set_eol(t.eol);
        ui.set_synced(t.synced);
        ui.set_pattern(t.pattern);
        ui.set_ignore(t.ignore.clone());
        ui.set_include_mask(t.include_mask.clone());
        ui.set_exclude_mask(t.exclude_mask.clone());
        ui.set_needle(t.needle.clone());
        ui.set_jump("".into());
        self.at = t.at;
        self.marks = std::mem::take(&mut t.marks);
        self.tab_labels(ui);
        ui.set_note("Open a file or choose Browse".into());
        self.open(ui, false)
    }
    pub(super) fn position(&mut self, ui: &Viewer) -> Result<()> {
        ui.set_needs_index(false);
        if Self::binary(ui) || self.origin.is_some_and(|p| p.0 == self.at) {
            return Ok(());
        }
        let Some(file) = self.left.as_mut() else {
            return Ok(());
        };
        if self.at <= WINDOW as u64 * 4 {
            let (line, col) = review::position(file, self.enc, self.at, |_| Ok(()))?;
            self.origin = Some((self.at, line, col));
        } else {
            self.origin = None;
            if self.at > review::MAX_DIFF_BYTES || ui.get_following() {
                ui.set_needs_index(true);
            } else if !ui.get_busy() {
                self.submit(ui, Task::Position, self.at)
            }
        }
        Ok(())
    }
    pub(super) fn details(&mut self, ui: &Viewer) -> String {
        let mut text = String::new();
        let point = self.cursor.point;
        if !Self::binary(ui)
            && let Some(p) = self
                .visible
                .iter()
                .filter_map(|r| r[self.pane].as_ref())
                .find(|r| r.at == point.row)
        {
            let offset = if self.plan.is_none() && self.origin.is_some_and(|o| o.1 == p.line) {
                self.origin.unwrap().2
            } else {
                0
            };
            if self.plan.is_some() || self.origin.is_some() {
                text = format!(
                    "Ln {}  Col {}    ",
                    p.line,
                    p.column + point.cell.col + offset + 1
                );
            }
        }
        if self.cursor.anchor.is_some() {
            let f = match self.pane {
                0 => &mut self.left,
                1 => &mut self.right,
                _ => &mut self.third,
            };
            if let Some(src) = f {
                match src.copy_selection(&self.cursor, self.enc, Self::cols(ui), Self::binary(ui)) {
                    Ok(s) if Self::binary(ui) => {
                        text += &format!("{} bytes selected    ", s.split_whitespace().count())
                    }
                    Ok(s) => {
                        let bytes = self.enc.encode(&s).map(|v| v.len()).unwrap_or(s.len());
                        text += &format!(
                            "Selected {} chars · {} lines · {} bytes    ",
                            s.graphemes(true).count(),
                            s.lines().count(),
                            bytes
                        );
                    }
                    Err(e) => text += &format!("{e}    "),
                }
            }
        }
        text
    }
    pub(super) fn decorate(ui: &Viewer, pair: &[Option<Fragment>; 3], view: &mut Row, diff: bool) {
        let strings = pair
            .each_ref()
            .map(|p| p.as_ref().map_or("", |p| p.text.as_str()));
        if diff {
            let mut marks = vec![];
            for side in 1..if ui.get_third_open() { 3 } else { 2 } {
                let ranges = review::inline(strings[0], strings[side]);
                for (pane, items) in [0, side].into_iter().zip(ranges) {
                    for (start, size) in items {
                        marks.push(Mark {
                            pane: pane as i32,
                            start: start as i32,
                            size: size as i32,
                        })
                    }
                }
            }
            view.marks = model(marks);
        }
        view.numbers = model(
            pair.iter()
                .map(|p| match p {
                    Some(p) if p.line > 0 => p.line.to_string().into(),
                    _ => "".into(),
                })
                .collect(),
        );
        if ui.get_symbols() {
            let [a, b, c] = pair.each_ref().map(|p| {
                p.as_ref().map_or_else(SharedString::default, |p| {
                    review::markers(p, p.ending).into()
                })
            });
            view.a = a;
            view.b = b;
            view.c = c;
        }
    }
    pub(super) fn prepare_plan(&mut self, ui: &Viewer) -> Result<()> {
        let opts = review::Options {
            case: ui.get_fold_case(),
            spaces: ui.get_spaces(),
            eol: ui.get_eol(),
            empty: ui.get_empty_lines(),
            ignore: ui.get_ignore().to_string(),
        };
        let cols = Self::cols(ui);
        if self.len() > review::MAX_DIFF_BYTES && self.third.is_none() {
            ui.set_raw(true);
            ui.set_note("Over 4 MiB • byte comparison only".into());
            self.plan = None;
            return self.paint(ui);
        }
        if self.len() > 8192 {
            self.submit(
                ui,
                Task::Align(
                    opts,
                    cols,
                    self.third
                        .as_ref()
                        .map(|f| (f.path.clone(), f.stamp.clone())),
                ),
                0,
            );
            return Ok(());
        }
        let mut files = vec![self.left.as_mut().unwrap(), self.right.as_mut().unwrap()];
        if let Some(f) = self.third.as_mut() {
            files.push(f)
        }
        let plan = review::align(&mut files, self.enc, &opts, cols, |_| Ok(()))?;
        self.install_plan(ui, plan)
    }
    pub(super) fn install_plan(&mut self, ui: &Viewer, plan: review::Plan) -> Result<()> {
        ui.set_overview(model(plan.overview()));
        ui.set_note(
            format!(
                "{} difference groups   •   {} aligned rows   •   first file is the base",
                plan.starts.len(),
                plan.rows.len()
            )
            .into(),
        );
        self.top = [if self.at == 0 {
            0
        } else {
            plan.locate(0, self.at)
        }; 3];
        self.plan = Some(plan);
        ui.set_needs_index(false);
        self.paint(ui)
    }
    pub(super) fn seek_plan(&mut self, at: u64) {
        if let Some(plan) = &self.plan {
            self.top = [plan.locate(0, at); 3];
            self.pane = 0;
        }
    }
    pub(super) fn plan_motion(&mut self, ui: &Viewer, key: &str) -> Result<()> {
        let plan = self.plan.as_ref().unwrap();
        if let Some(n) = key.strip_prefix("pane") {
            self.pane = n.parse().unwrap_or(0);
            return Ok(());
        }
        let old = plan
            .view(self.top[self.pane], ui.get_changes_only(), 1)
            .first()
            .copied()
            .unwrap_or(0);
        let count = Self::count(ui) as i32;
        let changes = ui.get_changes_only();
        let new = match key {
            "sync" => old,
            "start" | "changes" => 0,
            "G" => plan.scroll(plan.rows.len(), changes, -count),
            "diff" => plan
                .starts
                .iter()
                .copied()
                .find(|&i| i > old)
                .or(plan.starts.first().copied())
                .unwrap_or(old),
            "prior-diff" => plan
                .starts
                .iter()
                .rev()
                .copied()
                .find(|&i| i < old)
                .or(plan.starts.last().copied())
                .unwrap_or(old),
            _ => plan.scroll(
                old,
                changes,
                match key {
                    "up" => -count,
                    "down" => count,
                    "wheel-up" => -1,
                    _ => 1,
                },
            ),
        };
        if ui.get_synced() || matches!(key, "sync" | "changes" | "diff" | "prior-diff") {
            self.top = [new; 3]
        } else {
            self.top[self.pane] = new
        }
        self.cursor = Cursor::default();
        self.aligned(ui)
    }
    pub(super) fn aligned(&mut self, ui: &Viewer) -> Result<()> {
        let plan = self.plan.as_ref().unwrap();
        let count = Self::count(ui);
        let mut visible: Vec<[Option<Fragment>; 3]> =
            (0..count).map(|_| Default::default()).collect();
        let mut changed = vec![false; count];
        for (side, src) in [&mut self.left, &mut self.right, &mut self.third]
            .into_iter()
            .enumerate()
        {
            let Some(file) = src else { continue };
            file.verify()?;
            let mut cache = std::collections::HashMap::new();
            for (i, n) in plan
                .view(self.top[side], ui.get_changes_only(), count)
                .into_iter()
                .enumerate()
            {
                changed[i] |= plan.rows[n].changed;
                if let Some(loc) = plan.rows[n].cells[side] {
                    if !cache.contains_key(&loc.at) {
                        cache.clear();
                        for p in file.fragments(loc.at, self.enc, plan.columns, false, count - i)? {
                            cache.insert(p.at, p);
                        }
                    }
                    let mut part = cache
                        .remove(&loc.at)
                        .ok_or_else(|| invalid("File layout changed. Refresh."))?;
                    if plan.columns == 0 && self.pan > 0 {
                        let mut skipped = 0;
                        while skipped < self.pan {
                            let Some(last) = part.cells.last() else { break };
                            if let Some(cell) =
                                part.cells.iter().find(|c| c.col >= self.pan - skipped)
                            {
                                skipped += cell.col;
                                part = file
                                    .fragments(cell.start, self.enc, 0, false, 1)?
                                    .pop()
                                    .ok_or_else(|| invalid("File layout changed. Refresh."))?;
                                break;
                            }
                            if !part.clipped || last.edge() == 0 || last.end >= file.stamp.len {
                                part.at = last.end;
                                part.cells.clear();
                                part.tabs.clear();
                                part.text.clear();
                                break;
                            }
                            skipped += last.edge();
                            part = file
                                .fragments(last.end, self.enc, 0, false, 1)?
                                .pop()
                                .ok_or_else(|| invalid("File layout changed. Refresh."))?;
                        }
                        part.column = skipped;
                    } else {
                        part.column = loc.column;
                    }
                    part.line = loc.number;
                    part.ending = if part.clipped { "" } else { loc.ending };
                    visible[i][side] = Some(part)
                }
            }
        }
        while visible
            .last()
            .is_some_and(|r| r.iter().all(Option::is_none))
        {
            visible.pop();
        }
        let mut rows = vec![];
        for (i, pair) in visible.iter().enumerate() {
            let [a, b, c] = pair
                .each_ref()
                .map(|p| p.as_ref().map_or("", |p| p.text.as_str()));
            let mut view = row(a, b, i32::from(changed[i]));
            view.c = c.into();
            Self::decorate(ui, pair, &mut view, changed[i] && ui.get_synced());
            rows.push(view)
        }
        if rows.is_empty() {
            rows.push(row("No differences to display", "", 0))
        }
        self.at = visible
            .iter()
            .find_map(|p| p[0].as_ref().map(|p| p.at))
            .unwrap_or(0);
        self.present(ui, rows, visible)
    }
}

pub(super) fn callbacks(ui: &Viewer, state: &Rc<RefCell<Page>>) {
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_tab(move |i| {
        if let Some(ui) = weak.upgrade() {
            report(&ui, s.borrow_mut().switch(&ui, i));
            ui.invoke_focus_page();
        }
    });
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_third_point(move |y, x, drag| {
        if let Some(ui) = weak.upgrade() {
            s.borrow_mut().pick_point(&ui, y, x, 2, drag)
        }
    });
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_result(move |i| {
        if let Some(ui) = weak.upgrade() {
            let mut p = s.borrow_mut();
            if let Some(at) = p.results.get(i as usize).copied() {
                p.at = at;
                p.cursor = Cursor::default();
                p.seek_plan(at);
                report(&ui, p.paint(&ui));
                ui.invoke_focus_page()
            }
        }
    });
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_overview_click(move |bin| {
        if let Some(ui) = weak.upgrade() {
            let mut p = s.borrow_mut();
            if let Some(plan) = &p.plan {
                let n = plan.rows.len() * bin.clamp(0, 127) as usize / 128;
                let at = plan
                    .starts
                    .iter()
                    .min_by_key(|x| x.abs_diff(n))
                    .copied()
                    .unwrap_or(n);
                p.top = [at; 3];
                p.cursor = Cursor::default();
                report(&ui, p.aligned(&ui));
                ui.invoke_focus_page()
            }
        }
    });
}

//! A visual column is distinct from a source byte and a Unicode scalar.
use crate::{wrap::Fragment, *};
use std::ops::Range;

pub const COPY_LIMIT: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cell {
    pub start: u64,
    pub end: u64,
    pub col: usize,
    pub width: usize,
}
impl Cell {
    pub fn edge(self) -> usize {
        self.col + self.width.max(1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Character,
    Line,
    Block,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Point {
    pub cell: Cell,
    pub row: u64,
    pub line: usize,
}

impl Fragment {
    pub fn bytes(at: u64, data: &[u8]) -> Self {
        let cells = (0..data.len())
            .map(|i| Cell {
                start: at + i as u64,
                end: at + i as u64 + 1,
                col: 18 + i * 3,
                width: 2,
            })
            .collect();
        Self {
            at,
            line: 0,
            text: hex(at, data),
            cells,
            ..Default::default()
        }
    }
    pub fn hit(&self, col: usize, binary: bool) -> Point {
        let col = if binary && col >= 67 {
            18 + 3 * (col - 67)
        } else {
            col
        };
        let cell = self
            .cells
            .iter()
            .find(|c| c.edge() > col || c.col == col)
            .or(self.cells.last())
            .copied()
            .unwrap_or(Cell {
                start: self.at,
                end: self.at,
                ..Cell::default()
            });
        Point {
            cell,
            row: self.at,
            line: self.line,
        }
    }
    pub fn locate(&self, offset: u64) -> Option<Point> {
        if offset == self.at {
            return Some(self.hit(0, false));
        }
        self.cells
            .iter()
            .find(|c| c.start <= offset && offset < c.end)
            .map(|&cell| Point {
                cell,
                row: self.at,
                line: self.line,
            })
    }
}

#[derive(Default)]
pub struct Cursor {
    pub point: Point,
    pub anchor: Option<(Kind, Point)>,
    goal: usize,
}
impl Cursor {
    pub fn place(&mut self, point: Point, drag: bool) {
        if drag {
            self.anchor.get_or_insert((Kind::Character, self.point));
        } else {
            self.anchor = None;
        }
        self.move_to(point);
    }
    pub fn move_to(&mut self, point: Point) {
        self.point = point;
        self.goal = point.cell.col;
    }
    pub fn select(&mut self, kind: Kind) {
        self.anchor = match self.anchor {
            Some((old, _)) if old == kind => None,
            Some((_, start)) => Some((kind, start)),
            None => Some((kind, self.point)),
        };
    }
    pub fn vertical(&mut self, row: &Fragment) {
        self.point = row.hit(self.goal, false);
    }
    pub fn horizontal(&mut self, row: &Fragment, right: bool) {
        let at = self.point.cell.start;
        let next = if right {
            row.cells.iter().find(|c| c.start > at)
        } else {
            row.cells.iter().rev().find(|c| c.start < at)
        };
        if let Some(&cell) = next {
            self.point.cell = cell;
            self.goal = cell.col;
        }
    }
    pub fn highlight(&self, row: &Fragment) -> Option<Range<usize>> {
        let (kind, start) = self.anchor?;
        let end = self.point;
        let lo = start.row.min(end.row);
        let hi = start.row.max(end.row);
        let first = row.hit(0, false).cell.col;
        let last = row.cells.last().map_or(first + 1, |c| c.edge());
        match kind {
            Kind::Line
                if (lo..=hi).contains(&row.at)
                    || row.line == end.line
                    || row.line == start.line =>
            {
                Some(first..last)
            }
            Kind::Block if (lo..=hi).contains(&row.at) => {
                let cols = block_columns(start, end);
                let mut selected = row
                    .cells
                    .iter()
                    .filter(|c| c.edge() > cols.start && c.col < cols.end);
                let a = selected.next()?;
                Some(a.col..selected.next_back().unwrap_or(a).edge())
            }
            Kind::Character if (lo..=hi).contains(&row.at) => {
                let (a, b) = if start.cell.start <= end.cell.start {
                    (start, end)
                } else {
                    (end, start)
                };
                Some(
                    (if row.at == a.row { a.cell.col } else { first })..(if row.at == b.row {
                        b.cell.edge()
                    } else {
                        last
                    }),
                )
            }
            _ => None,
        }
    }
}
fn block_columns(a: Point, b: Point) -> Range<usize> {
    a.cell.col.min(b.cell.col)..a.cell.edge().max(b.cell.edge())
}

fn too_large() -> io::Error {
    invalid("Selection exceeds the 1 MiB copy limit")
}

impl Source {
    fn whole_lines(&mut self, mut lo: u64, mut hi: u64, enc: Encoding) -> Result<Range<u64>> {
        while lo > 0 {
            let base = lo.saturating_sub(WINDOW as u64);
            let buf = self.read(base, (lo - base) as usize)?;
            let last = enc.endings(&buf).last();
            lo = base + last.unwrap_or(0) as u64;
            if hi - lo > COPY_LIMIT {
                return Err(too_large());
            }
            if last.is_some() {
                break;
            }
        }
        while hi < self.stamp.len {
            let buf = self.read(hi, WINDOW)?;
            let next = enc.endings(&buf).next();
            hi += next.unwrap_or(buf.len()) as u64;
            if hi - lo > COPY_LIMIT {
                return Err(too_large());
            }
            if next.is_some() {
                break;
            }
        }
        Ok(lo..hi)
    }
    pub fn copy_selection(
        &mut self,
        cursor: &Cursor,
        enc: Encoding,
        cols: usize,
        binary: bool,
    ) -> Result<String> {
        self.verify()?;
        let end = cursor.point;
        let (kind, start) = cursor.anchor.unwrap_or((Kind::Line, end));
        let (a, b) = if start.cell.start <= end.cell.start {
            (start, end)
        } else {
            (end, start)
        };
        let mut range = a.cell.start..b.cell.end;
        if range.end < range.start
            || range.end > self.stamp.len
            || range.end - range.start > COPY_LIMIT
        {
            return Err(too_large());
        }
        if kind == Kind::Line {
            range = if binary {
                a.row..(b.row + 16).min(self.stamp.len)
            } else {
                self.whole_lines(range.start, b.cell.start, enc)?
            };
        }
        if range.end - range.start > COPY_LIMIT {
            return Err(too_large());
        }
        let mut out = String::new();
        if kind == Kind::Block {
            let wanted = block_columns(a, b);
            let mut at = a.row;
            'pages: loop {
                let rows = self.fragments(at, enc, cols, binary, ROWS + 1)?;
                if rows.is_empty() {
                    return Err(invalid("Selection is outside the file"));
                }
                for (i, row) in rows.iter().enumerate() {
                    if i == ROWS {
                        at = row.at;
                        continue 'pages;
                    }
                    if row.at > b.row {
                        return Err(invalid("Selection layout changed. Select again."));
                    }
                    if row.at != a.row {
                        out.push('\n')
                    }
                    if binary {
                        let values = row
                            .cells
                            .iter()
                            .filter(|c| wanted.contains(&c.col))
                            .map(|c| &row.text[c.col..c.edge()])
                            .collect::<Vec<_>>();
                        out.push_str(&values.join(" "));
                    } else {
                        use unicode_segmentation::UnicodeSegmentation;
                        use unicode_width::UnicodeWidthStr;
                        let mut x = 0;
                        for g in row.text.graphemes(true) {
                            let next = x + g.width();
                            if x < wanted.end && next > wanted.start {
                                out.push_str(g)
                            }
                            x = next;
                        }
                    }
                    if out.len() > COPY_LIMIT as usize {
                        return Err(too_large());
                    }
                    if row.at == b.row {
                        break 'pages;
                    }
                }
                return Err(invalid("Selection layout changed. Select again."));
            }
        } else {
            let mut bytes = Vec::new();
            let mut at = range.start;
            while at < range.end {
                let part = self.read(at, (range.end - at).min(WINDOW as u64) as usize)?;
                at += part.len() as u64;
                bytes.extend_from_slice(&part);
            }
            if binary {
                use std::fmt::Write;
                for (i, v) in bytes.iter().enumerate() {
                    if i > 0 {
                        out.push(if (i as u64 + range.start - a.row).is_multiple_of(16) {
                            '\n'
                        } else {
                            ' '
                        })
                    }
                    let _ = write!(out, "{v:02X}");
                    if out.len() > COPY_LIMIT as usize {
                        return Err(too_large());
                    }
                }
            } else {
                out = enc.decode(&bytes);
                if range.start == 0 && out.starts_with('\u{feff}') {
                    out.remove(0);
                }
            }
        }
        if out.len() > COPY_LIMIT as usize {
            return Err(too_large());
        }
        self.verify()?;
        Ok(out)
    }
    pub fn fragments(
        &mut self,
        at: u64,
        enc: Encoding,
        cols: usize,
        binary: bool,
        count: usize,
    ) -> Result<Vec<Fragment>> {
        if !binary {
            return Ok(self.wrapped(at, enc, cols, count)?.into());
        }
        let buf = self.read(at, count.min(ROWS + 1) * 16)?;
        Ok(buf
            .chunks(16)
            .enumerate()
            .map(|(i, data)| {
                let mut row = Fragment::bytes(at + 16 * i as u64, data);
                row.line = i;
                row
            })
            .collect())
    }
}

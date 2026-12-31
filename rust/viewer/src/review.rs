//! Read-only text analysis. Positions always refer to the original file.
use super::*;
use regex::Regex;
use similar::{Algorithm, DiffTag, capture_diff_slices_deadline};
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub const MAX_DIFF_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_DIFF_ROWS: usize = 65536;
pub const MAX_RESULTS: usize = 500;
#[derive(Clone, Default)]
pub struct Options {
    pub spaces: bool,
    pub case: bool,
    pub empty: bool,
    pub eol: bool,
    pub ignore: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Location {
    pub number: usize,
    pub at: u64,
    pub column: usize,
    pub ending: &'static str,
}
struct Line {
    key: String,
    parts: Vec<Location>,
}
#[derive(Debug)]
pub struct Aligned {
    pub cells: [Option<Location>; 3],
    pub changed: bool,
}
#[derive(Default, Debug)]
pub struct Plan {
    pub rows: Vec<Aligned>,
    pub starts: Vec<usize>,
    pub columns: usize,
}

fn ops<T: std::hash::Hash + Eq + Ord>(x: &[T], y: &[T]) -> Vec<similar::DiffOp> {
    capture_diff_slices_deadline(
        Algorithm::Myers,
        x,
        y,
        Some(Instant::now() + Duration::from_millis(250)),
    )
}
fn lines(
    file: &mut Source,
    enc: Encoding,
    opts: &Options,
    cols: usize,
    ignore: Option<&Regex>,
    step: &impl Fn(u64) -> Result<()>,
) -> Result<Vec<Line>> {
    if file.stamp.len > MAX_DIFF_BYTES {
        return Err(invalid(
            "Text alignment limit is 4 MiB per file. Use byte comparison.",
        ));
    }
    let mut data = Vec::new();
    while (data.len() as u64) < file.stamp.len {
        step(data.len() as u64)?;
        data.extend(file.read(data.len() as u64, WINDOW)?);
    }
    let mut out = vec![];
    let mut start = 0;
    let mut count = 0;
    for (i, end) in enc.endings(&data).chain([data.len()]).enumerate() {
        if start == end {
            break;
        }
        if i % 256 == 0 {
            step(start as u64)?
        }
        let base = start;
        start = end;
        let raw = &data[base..end];
        let decoded = enc.decode(raw);
        let text = decoded
            .strip_suffix("\r\n")
            .or_else(|| decoded.strip_suffix('\n'))
            .unwrap_or(&decoded);
        let ending = match &decoded[text.len()..] {
            "\r\n" => "CRLF",
            "\n" => "LF",
            _ => "",
        };
        let mut key = if let Some(re) = ignore {
            re.replace_all(text, "").into_owned()
        } else {
            text.to_owned()
        };
        if opts.spaces {
            key.retain(|c| !c.is_whitespace())
        }
        if opts.empty && key.trim().is_empty() {
            continue;
        }
        if opts.case {
            key = key.to_lowercase()
        }
        if !opts.eol && ending == "CRLF" {
            key.push('\r')
        }
        if !ending.is_empty() {
            key.push('\n')
        }
        let mut parts = vec![Location {
            number: i + 1,
            at: base as u64,
            column: 0,
            ending,
        }];
        if cols > 0 {
            let (mut n, mut x, mut column) = (0, 0, 0);
            for g in text.graphemes(true) {
                let mut width = if g == "\t" { 4 - x % 4 } else { g.width() };
                if x > 0 && x + width > cols {
                    parts.last_mut().unwrap().ending = "";
                    parts.push(Location {
                        number: i + 1,
                        at: (base + n) as u64,
                        column,
                        ending,
                    });
                    if parts.len() > MAX_DIFF_ROWS {
                        return Err(invalid("Too many wrapped rows for alignment"));
                    }
                    x = 0;
                    if g == "\t" {
                        width = 4
                    }
                }
                n += wrap::source_len(enc, &raw[n..], g);
                x += width;
                column += width;
            }
        }
        count += parts.len();
        if count > MAX_DIFF_ROWS {
            return Err(invalid(
                "Text alignment exceeds 65,536 rows. Use byte comparison.",
            ));
        }
        out.push(Line { key, parts });
    }
    file.verify()?;
    Ok(out)
}
// Bucket insertions before the next base line, including insertions at EOF.
fn against(base: &[Line], other: &[Line]) -> Vec<(Vec<usize>, Option<usize>)> {
    let keys = |v: &[Line]| v.iter().map(|l| l.key.clone()).collect::<Vec<_>>();
    let mut map = vec![(vec![], None); base.len() + 1];
    for op in ops(&keys(base), &keys(other)) {
        let a = op.old_range();
        let b = op.new_range();
        for (x, y) in a.clone().zip(b.clone()) {
            map[x].1 = Some(y)
        }
        map[a.end].0.extend(b.skip(a.len()));
    }
    map
}
pub fn align(
    files: &mut [&mut Source],
    enc: Encoding,
    opts: &Options,
    cols: usize,
    step: impl Fn(u64) -> Result<()>,
) -> Result<Plan> {
    if !(2..=3).contains(&files.len()) {
        return Err(invalid("Choose two or three files"));
    }
    let ignore = if opts.ignore.is_empty() {
        None
    } else {
        Some(
            regex::RegexBuilder::new(&opts.ignore)
                .size_limit(1 << 20)
                .build()
                .map_err(io::Error::other)?,
        )
    };
    let mut docs = vec![];
    for f in files.iter_mut() {
        docs.push(lines(f, enc, opts, cols, ignore.as_ref(), &step)?)
    }
    let base = &docs[0];
    let right = against(base, &docs[1]);
    let third = docs.get(2).map(|d| against(base, d));
    let mut plan = Plan {
        columns: cols,
        ..Default::default()
    };
    let mut emit = |ids: [Option<usize>; 3]| -> Result<()> {
        let get = |i: usize| ids[i].map(|n| &docs[i][n]);
        let changed = (1..docs.len()).any(|i| get(i).map(|l| &l.key) != get(0).map(|l| &l.key));
        if changed && !plan.rows.last().is_some_and(|r| r.changed) {
            plan.starts.push(plan.rows.len())
        }
        let height = (0..docs.len())
            .filter_map(|i| get(i).map(|l| l.parts.len()))
            .max()
            .unwrap_or(0);
        if height + plan.rows.len() > MAX_DIFF_ROWS {
            return Err(invalid("Too many aligned rows"));
        }
        for j in 0..height {
            plan.rows.push(Aligned {
                changed,
                cells: std::array::from_fn(|i| get(i).and_then(|l| l.parts.get(j).copied())),
            });
        }
        Ok(())
    };
    for i in 0..=base.len() {
        if i % 256 == 0 {
            step(i as u64)?
        }
        let t = third.as_ref().map(|x| &x[i]);
        for j in 0..right[i].0.len().max(t.map_or(0, |x| x.0.len())) {
            emit([
                None,
                right[i].0.get(j).copied(),
                t.and_then(|x| x.0.get(j).copied()),
            ])?;
        }
        if i < base.len() {
            emit([Some(i), right[i].1, t.and_then(|x| x.1)])?
        }
    }
    for file in files {
        file.verify()?
    }
    Ok(plan)
}
impl Plan {
    pub fn locate(&self, side: usize, at: u64) -> usize {
        self.rows
            .iter()
            .rposition(|r| r.cells[side].is_some_and(|l| l.at <= at))
            .unwrap_or(0)
    }
    pub fn view(&self, top: usize, changes: bool, count: usize) -> Vec<usize> {
        (top..self.rows.len())
            .filter(|&n| !changes || self.rows[n].changed)
            .take(count)
            .collect()
    }
    pub fn scroll(&self, top: usize, changes: bool, delta: i32) -> usize {
        let mut n = top;
        for _ in 0..delta.unsigned_abs() {
            let next = if delta > 0 {
                (n + 1..self.rows.len()).find(|&i| !changes || self.rows[i].changed)
            } else {
                (0..n).rev().find(|&i| !changes || self.rows[i].changed)
            };
            if let Some(i) = next { n = i } else { break }
        }
        n
    }
    pub fn overview(&self) -> Vec<i32> {
        let mut bins = vec![0; 128];
        for (i, r) in self.rows.iter().enumerate() {
            if r.changed {
                bins[i * 128 / self.rows.len()] = 1
            }
        }
        bins
    }
}
pub fn inline(a: &str, b: &str) -> [Vec<(usize, usize)>; 2] {
    let parts = [
        a.graphemes(true).collect::<Vec<_>>(),
        b.graphemes(true).collect::<Vec<_>>(),
    ];
    let mut result: [Vec<_>; 2] = Default::default();
    for op in ops(&parts[0], &parts[1]) {
        let (tag, x, y) = op.as_tag_tuple();
        if tag == DiffTag::Equal {
            continue;
        }
        for (side, r) in [x, y].into_iter().enumerate() {
            if r.is_empty() {
                continue;
            }
            let width = |p: &[&str]| p.iter().map(|s| s.width()).sum::<usize>();
            result[side].push((width(&parts[side][..r.start]), width(&parts[side][r])));
        }
    }
    result
}
pub fn path_matches(path: &Path, include: &[glob::Pattern], exclude: &[glob::Pattern]) -> bool {
    let matches = |p: &glob::Pattern| {
        p.matches_path(path)
            || path
                .file_name()
                .is_some_and(|name| p.matches_path(Path::new(name)))
    };
    (include.is_empty() || include.iter().any(matches))
        && !exclude.iter().any(|p| {
            path.ancestors().any(|part| {
                !part.as_os_str().is_empty()
                    && (p.matches_path(part)
                        || part
                            .file_name()
                            .is_some_and(|name| p.matches_path(Path::new(name))))
            })
        })
}
pub fn globs(s: &str) -> Result<Vec<glob::Pattern>> {
    s.split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|p| glob::Pattern::new(p).map_err(io::Error::other))
        .collect()
}

pub fn position(
    f: &mut Source,
    enc: Encoding,
    at: u64,
    step: impl Fn(u64) -> Result<()>,
) -> Result<(usize, usize)> {
    let (mut offset, mut line, mut start) = (0u64, 1usize, 0u64);
    let at = at.min(f.stamp.len);
    while offset < at {
        step(offset)?;
        let data = f.read(offset, (at - offset).min(WINDOW as u64) as usize)?;
        for end in enc.endings(&data) {
            line += 1;
            start = offset + end as u64
        }
        offset += data.len() as u64;
    }
    let mut col = 0;
    while start < at {
        step(start)?;
        let data = f.read(start, (at - start).min(WINDOW as u64) as usize)?;
        for g in enc.decode(&data).graphemes(true) {
            col += if g == "\t" { 4 - col % 4 } else { g.width() }
        }
        start += data.len() as u64;
    }
    Ok((line, col))
}
pub fn bracket(
    file: &mut Source,
    enc: Encoding,
    at: u64,
    step: impl Fn(u64) -> Result<()>,
) -> Result<Option<u64>> {
    let w = enc.width();
    let first = enc.decode(&file.read(at, w)?);
    let Some(index) = "()[]{}".find(&first).filter(|_| !first.is_empty()) else {
        return Err(invalid("Place the cursor on a bracket"));
    };
    let reverse = index % 2 == 1;
    let pair = b"()[]{}";
    let mut depth = 0usize;
    let mut cursor = if reverse { at + w as u64 } else { at };
    while if reverse {
        cursor > 0
    } else {
        cursor < file.stamp.len
    } {
        step(cursor)?;
        let base = if reverse {
            cursor.saturating_sub(WINDOW as u64)
        } else {
            cursor
        };
        let buf = file.read(
            base,
            if reverse {
                (cursor - base) as usize
            } else {
                WINDOW
            },
        )?;
        for i in 0..buf.len() / w {
            let n = if reverse { buf.len() / w - 1 - i } else { i };
            let word = &buf[n * w..(n + 1) * w];
            let ch = if enc == Encoding::Be {
                word[1]
            } else {
                word[0]
            };
            if w == 2 && word[usize::from(enc != Encoding::Be)] != 0 {
                continue;
            }
            if ch == pair[index] {
                depth += 1
            }
            if ch == pair[index ^ 1] {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    file.verify()?;
                    return Ok(Some(base + (n * w) as u64));
                }
            }
        }
        cursor = if reverse {
            base
        } else {
            base + buf.len() as u64
        };
    }
    Ok(None)
}
pub fn markers(part: &wrap::Fragment, ending: &str) -> String {
    let mut text = part.text.clone();
    for &n in part.tabs.iter().rev() {
        text.replace_range(n..n + 1, "→")
    }
    let mut text = text.replace(' ', "·");
    text.push_str(match ending {
        "CRLF" => "␍␊",
        "LF" => "␊",
        _ => "",
    });
    text
}

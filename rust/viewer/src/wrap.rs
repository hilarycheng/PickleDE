//! Soft lines refer to file bytes. A resize never rewrites the selected offset.
use super::*;
use std::collections::VecDeque;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::selection::Cell;

#[derive(Default, Debug)]
pub struct Fragment {
    pub clipped: bool,
    pub column: usize,
    pub ending: &'static str,
    pub tabs: Vec<usize>,
    pub cells: Vec<Cell>,
    pub at: u64,
    pub line: usize,
    pub text: String,
}

// Map grapheme boundaries back to source bytes, including malformed sequences.
pub(crate) fn source_len(enc: Encoding, raw: &[u8], text: &str) -> usize {
    if enc == Encoding::Utf8 && !text.contains('�') {
        return text.len();
    }
    if enc.width() == 2 {
        return (2 * text.encode_utf16().count()).min(raw.len());
    }
    let mut n = 0;
    for ch in text.chars() {
        if n >= raw.len() {
            break;
        }
        n += match enc {
            Encoding::Utf8 if ch == '�' => std::str::from_utf8(&raw[n..raw.len().min(n + 4)])
                .map_or_else(
                    |e| {
                        if e.valid_up_to() > 0 {
                            3
                        } else {
                            e.error_len().unwrap_or(raw.len() - n)
                        }
                    },
                    |_| 3,
                ),
            Encoding::Big5
                if raw[n] >= 0x81
                    && n + 1 < raw.len()
                    && (matches!(raw[n+1],0x40..=0x7e|0xa1..=0xfe)) =>
            {
                2
            }
            Encoding::Big5 => 1,
            _ => ch.len_utf8(),
        };
    }
    n.min(raw.len())
}

impl Source {
    fn layout(
        &mut self,
        at: u64,
        enc: Encoding,
        cols: usize,
        limit: usize,
        back: bool,
    ) -> Result<VecDeque<Fragment>> {
        let mut rows = VecDeque::new();
        let at = at.min(self.stamp.len);
        if limit == 0 || (!back && at == self.stamp.len) || back && at == 0 {
            return Ok(rows);
        }
        let nowrap = cols == 0;
        let cols = cols.clamp(1, 512);
        let limit = limit.min(ROWS + 1);
        let base = at.saturating_sub(if back { WINDOW as u64 } else { 4 }) & !1;
        let data = self.read(
            base,
            if back {
                (at - base) as usize
            } else {
                WINDOW + 8
            },
        )?;
        let mut first = if back { 0 } else { (at - base) as usize };
        if enc.width() == 2 {
            first &= !1;
            if first >= 2 && first + 2 <= data.len() {
                let pair = data[first..first + 2].try_into().unwrap();
                let word = if enc == Encoding::Le {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                };
                if (0xdc00..=0xdfff).contains(&word) {
                    first -= 2
                }
            }
        } else if enc == Encoding::Utf8 {
            for k in 1..=first.min(3) {
                let start = first - k;
                let need = match data[start] {
                    0xc2..=0xdf => 2,
                    0xe0..=0xef => 3,
                    0xf0..=0xf4 => 4,
                    _ => continue,
                };
                if need > k
                    && data
                        .get(start..start + need)
                        .is_some_and(|b| std::str::from_utf8(b).is_ok())
                {
                    first = start;
                    break;
                }
            }
        } else if enc == Encoding::Big5
            && first > 0
            && first < data.len()
            && data[first - 1] >= 0x81
            && !enc.decode(&data[first - 1..=first]).contains('�')
        {
            first -= 1
        }
        // An unbroken line can begin gigabytes before the backward window.
        // Anchor it at the cursor so a full page back reverses a page forward.
        if back && base > 0 && enc.endings(&data).next().is_none() {
            let text = enc.decode(&data);
            let mut cells = 0;
            let mut consumed = 0;
            for g in text.graphemes(true).rev() {
                let w = if g == "\t" { 4 } else { g.width() };
                if cells + w > cols * limit {
                    break;
                }
                consumed += g.len();
                cells += w;
            }
            first = source_len(enc, &data, &text[..text.len() - consumed]);
        }
        let mut start = first;
        for (line, end) in enc
            .endings(&data)
            .chain(std::iter::once(data.len()))
            .filter(|&n| n > first)
            .enumerate()
        {
            if end <= start {
                continue;
            }
            let raw = &data[start..end];
            let decoded = enc.decode(raw);
            let text = decoded.trim_end_matches(['\r', '\n']);
            let mut offset = 0;
            let mut part = Fragment {
                clipped: false,
                cells: vec![],
                column: 0,
                ending: "",
                tabs: vec![],
                at: base + start as u64,
                line,
                text: String::new(),
            };
            let mut width = 0;
            for g in text.graphemes(true) {
                let size = source_len(enc, &raw[offset..], g);
                if g == "\u{feff}" && part.at == 0 && offset == 0 {
                    offset += size;
                    continue;
                }
                let mut cells = if g == "\t" { 4 - width % 4 } else { g.width() };
                if nowrap && width + cells > 512 {
                    part.clipped = true;
                    part.text.push('…');
                    break;
                }
                if !nowrap && width + cells > cols && !part.text.is_empty() {
                    let column = part.column + width;
                    rows.push_back(part);
                    if !back && rows.len() == limit {
                        return Ok(rows);
                    }
                    if rows.len() > limit {
                        rows.pop_front();
                    }
                    part = Fragment {
                        clipped: false,
                        cells: vec![],
                        column: 0,
                        ending: "",
                        tabs: vec![],
                        at: base + (start + offset) as u64,
                        line,
                        text: String::new(),
                    };
                    part.column = column;
                    width = 0;
                    if g == "\t" {
                        cells = 4;
                    }
                }
                let begin = base + (start + offset) as u64;
                part.cells.push(Cell {
                    start: begin,
                    end: begin + size as u64,
                    col: width,
                    width: cells,
                });
                if g == "\t" {
                    part.tabs.push(part.text.len())
                }
                match g {
                    "\t" => part.text.push_str(&"    "[..cells]),
                    "\0" => part.text.push('␀'),
                    _ => part.text.push_str(g),
                }
                offset += size;
                width += cells;
            }
            part.ending = if decoded.ends_with("\r\n") {
                "CRLF"
            } else if decoded.ends_with('\n') {
                "LF"
            } else {
                ""
            };
            rows.push_back(part);
            if !back && rows.len() == limit {
                return Ok(rows);
            }
            if rows.len() > limit {
                rows.pop_front();
            }
            start = end;
        }
        Ok(rows)
    }
    pub fn wrapped(
        &mut self,
        at: u64,
        enc: Encoding,
        cols: usize,
        count: usize,
    ) -> Result<VecDeque<Fragment>> {
        self.layout(at, enc, cols, count, false)
    }
    pub fn step_rows(&mut self, at: u64, enc: Encoding, cols: usize, delta: i32) -> Result<u64> {
        if delta == 0 {
            return Ok(at);
        }
        let n = (delta.unsigned_abs() as usize).min(ROWS);
        if delta < 0 {
            Ok(self
                .layout(at, enc, cols, n, true)?
                .front()
                .map_or(0, |r| r.at))
        } else {
            Ok(self
                .layout(at, enc, cols, n + 1, false)?
                .get(n)
                .map_or(self.stamp.len, |r| r.at))
        }
    }
}

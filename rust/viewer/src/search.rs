//! Scan a bounded range at a time. The overlap belongs to the following range.
use super::*;
use regex::bytes::{Regex, RegexBuilder};

pub enum Pattern {
    Bytes(Vec<u8>, usize),
    Regex(Regex, usize),
}
impl Pattern {
    pub fn new(query: &str, encoding: Encoding, hex: bool, regex: bool) -> Result<Self> {
        if query.is_empty() || query.len() > 8192 {
            return Err(invalid("Enter 1 to 8192 bytes"));
        }
        if hex {
            let compact: String = query.chars().filter(|c| !c.is_whitespace()).collect();
            if compact.is_empty()
                || compact.len() % 2 != 0
                || !compact.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(invalid("Use hexadecimal pairs such as 00 FF"));
            }
            let mut bytes = Vec::new();
            for i in (0..compact.len()).step_by(2) {
                bytes.push(u8::from_str_radix(&compact[i..i + 2], 16).unwrap());
            }
            Ok(Self::Bytes(bytes, 1))
        } else if regex {
            if encoding != Encoding::Utf8 {
                return Err(invalid(
                    "Regex requires UTF-8. Use literal search for other encodings.",
                ));
            }
            let hir = regex_syntax::parse(query).map_err(io::Error::other)?;
            let p = hir.properties();
            let Some(max) = p.maximum_len().filter(|&len| len <= 8192) else {
                return Err(invalid("Use bounded regex repetitions up to 8192 bytes"));
            };
            if p.minimum_len() == Some(0) {
                return Err(invalid("Regex must consume at least one byte"));
            }
            let re = RegexBuilder::new(query)
                .size_limit(1 << 20)
                .dfa_size_limit(1 << 20)
                .build()
                .map_err(io::Error::other)?;
            Ok(Self::Regex(re, max))
        } else {
            Ok(Self::Bytes(encoding.encode(query)?, encoding.width()))
        }
    }
    fn width(&self) -> usize {
        match self {
            Self::Bytes(bytes, _) => bytes.len(),
            Self::Regex(_, w) => *w,
        }
    }
    fn locate(&self, buf: &[u8], base: u64, lo: usize, hi: usize, reverse: bool) -> Option<usize> {
        match self {
            Self::Bytes(bytes, align) => {
                let mut it = (lo..hi).filter(|&n| {
                    (base + n as u64).is_multiple_of(*align as u64) && buf[n..].starts_with(bytes)
                });
                if reverse { it.next_back() } else { it.next() }
            }
            Self::Regex(re, _) => {
                let mut from = lo;
                let mut last = None;
                while let Some(m) = re.find_at(buf, from) {
                    if m.start() >= hi {
                        break;
                    }
                    last = Some(m.start());
                    if !reverse {
                        break;
                    }
                    from = m.start() + 1;
                }
                last
            }
        }
    }
}

pub fn find(
    file: &mut Source,
    pattern: &Pattern,
    start: u64,
    reverse: bool,
    mut step: impl FnMut(u64) -> Result<()>,
) -> Result<Option<u64>> {
    let size = file.stamp.len;
    let mut at = start.min(size);
    while if reverse { at > 0 } else { at < size } {
        step(at)?;
        let (lo, hi) = if reverse {
            (at.saturating_sub(WINDOW as u64), at)
        } else {
            (at, at.saturating_add(WINDOW as u64).min(size))
        };
        let base = lo.saturating_sub(4);
        let bytes = file.read(base, (hi - base) as usize + pattern.width() + 4)?;
        if let Some(pos) = pattern.locate(
            &bytes,
            base,
            (lo - base) as usize,
            (hi - base) as usize,
            reverse,
        ) {
            file.verify()?;
            return Ok(Some(base + pos as u64));
        }
        at = if reverse { lo } else { hi };
    }
    file.verify()?;
    Ok(None)
}

pub fn line(
    file: &mut Source,
    encoding: Encoding,
    number: u64,
    mut step: impl FnMut(u64) -> Result<()>,
) -> Result<Option<u64>> {
    if number == 0 {
        return Err(invalid("Line numbers start at 1"));
    }
    if number == 1 {
        return Ok(Some(0));
    }
    let mut at = 0;
    let mut current = 1u64;
    while at < file.stamp.len {
        step(at)?;
        let bytes = file.read(at, WINDOW)?;
        for end in encoding.endings(&bytes) {
            current += 1;
            if current == number {
                file.verify()?;
                return Ok(Some(at + end as u64));
            }
        }
        at += bytes.len() as u64;
    }
    file.verify()?;
    Ok(None)
}

pub fn all(
    file: &mut Source,
    pattern: &Pattern,
    mut step: impl FnMut(u64) -> Result<()>,
) -> Result<Vec<u64>> {
    let mut hits = vec![];
    let mut at = 0;
    while at < file.stamp.len {
        step(at)?;
        let base = at.saturating_sub(4);
        let bytes = file.read(base, WINDOW + pattern.width() + 8)?;
        let mut lo = (at - base) as usize;
        let hi = (lo + WINDOW).min(bytes.len());
        while let Some(n) = pattern.locate(&bytes, base, lo, hi, false) {
            hits.push(base + n as u64);
            if hits.len() > review::MAX_RESULTS {
                file.verify()?;
                return Ok(hits);
            }
            lo = n + 1;
            if lo >= hi {
                break;
            }
        }
        at = base + hi as u64;
    }
    file.verify()?;
    Ok(hits)
}

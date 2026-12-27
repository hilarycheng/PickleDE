//! Bounded reader for the all-day VEVENTs in the 1823 public holiday calendar.
use super::{Days, LIMIT};

fn date(value: &str) -> Option<glib::DateTime> {
    if value.len() != 8 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year = value[..4].parse().ok()?;
    let month = value[4..6].parse().ok()?;
    let day = value[6..].parse().ok()?;
    // A DATE is a civil day. Never convert it between Hong Kong and local time.
    glib::DateTime::from_utc(year, month, day, 12, 0, 0.).ok()
}

fn title(value: &str) -> Option<String> {
    let mut text = String::new();
    let mut chars = value.trim().chars();
    while let Some(c) = chars.next() {
        text.push(match c {
            '\\' => match chars.next()? {
                'n' | 'N' => ' ',
                c @ ('\\' | ',' | ';') => c,
                _ => return None,
            },
            c if c.is_control() => return None,
            c => c,
        });
        if text.len() > 192 {
            return None;
        }
    }
    (!text.trim().is_empty()).then_some(text)
}

pub(super) fn parse(bytes: &[u8]) -> Option<Days> {
    if bytes.len() > LIMIT {
        return None;
    }
    // Unfold before decoding. A line break can split a UTF-8 character.
    let mut unfolded = Vec::with_capacity(bytes.len() + 1);
    for line in bytes.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if let [b' ' | b'\t', rest @ ..] = line {
            unfolded.extend_from_slice(rest);
        } else {
            unfolded.push(b'\n');
            unfolded.extend_from_slice(line);
        }
    }
    let source = std::str::from_utf8(&unfolded)
        .ok()?
        .trim()
        .trim_start_matches('\u{feff}');
    let mut lines = source.lines();
    if lines.next()? != "BEGIN:VCALENDAR" || lines.next_back()? != "END:VCALENDAR" {
        return None;
    }
    let mut days = Days::new();
    let (mut event, mut name) = (false, None);
    let mut start: Option<glib::DateTime> = None;
    let mut end = None;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (field, value) = line.split_once(':')?;
        let key = field.split(';').next()?;
        match (key, value) {
            ("BEGIN", "VEVENT") if !event => event = true,
            ("END", "VEVENT") if event => {
                let day = start.take()?;
                // DTEND is exclusive. 1823 supplies a single date for each day off.
                if let Some(stop) = end.take()
                    && day.add_days(1).ok()? != stop
                {
                    return None;
                }
                if days.insert(day.ymd(), name.take()?).is_some() || days.len() > 512 {
                    return None;
                }
                event = false;
            }
            ("BEGIN" | "END", _) => return None,
            ("DTSTART" | "DTEND", _) => {
                let target = if key == "DTSTART" {
                    &mut start
                } else {
                    &mut end
                };
                if !event
                    || target.is_some()
                    || !(field == key || matches!(field, "DTSTART;VALUE=DATE" | "DTEND;VALUE=DATE"))
                {
                    return None;
                }
                *target = Some(date(value)?);
            }
            ("SUMMARY", _) => {
                if !event || name.is_some() {
                    return None;
                }
                name = Some(title(value)?);
            }
            ("RRULE" | "RDATE" | "EXDATE" | "DURATION", _) | ("STATUS", "CANCELLED") => {
                return None;
            }
            _ => {}
        }
    }
    (!event && !days.is_empty()).then_some(days)
}

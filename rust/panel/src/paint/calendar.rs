//! Month view for the panel clock. Only an open popup owns a calendar.
use super::{Chip, Glyph, Kind, Node, Scene, Target, Tone};
use crate::holidays::Schedule;
use glib::DateTime;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEK: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

pub struct Calendar {
    first: DateTime,
    today: (i32, i32, i32),
    pub holidays: Option<Schedule>,
    selected: Option<i32>,
}

impl Calendar {
    pub fn new(local: &DateTime) -> Option<Self> {
        // Take the civil date from the clock. UTC arithmetic avoids DST gaps and repeated hours.
        let (year, month, day) = local.ymd();
        Some(Self {
            first: DateTime::from_utc(year, month, 1, 12, 0, 0.).ok()?,
            today: (year, month, day),
            holidays: None,
            selected: None,
        })
    }

    pub fn navigate(&mut self, step: i8) -> bool {
        let next = if step == 0 {
            DateTime::from_utc(self.today.0, self.today.1, 1, 12, 0, 0.)
        } else {
            self.first.add_months(i32::from(step))
        };
        let Ok(next) = next else { return false };
        if next == self.first {
            return step == 0 && self.selected.take().is_some();
        }
        self.selected = None;
        self.first = next;
        true
    }

    pub fn select(&mut self, day: i32) -> bool {
        let Some(Schedule::Dates { days, .. }) = &self.holidays else {
            return false;
        };
        if !days.contains_key(&(self.first.year(), self.first.month(), day)) {
            return false;
        }
        self.selected.replace(day) != Some(day)
    }

    fn details(&self, year: i32, month: i32) -> Option<(Option<i32>, String, String)> {
        let heading = "Hong Kong holidays";
        let (days, saved) = match self.holidays.as_ref()? {
            Schedule::Loading => return Some((None, heading.into(), "Checking 1823…".into())),
            Schedule::Unavailable => {
                return Some((None, heading.into(), "No saved dates available".into()));
            }
            Schedule::Dates { days, saved } => (days, *saved),
        };
        let source = if saved { "  ·  Saved" } else { "" };
        let selected = self.selected.unwrap_or(self.today.2);
        let chosen = self.selected.is_some() || (year, month) == (self.today.0, self.today.1);
        let first = (year, month, 1);
        let last = (year, month, 31);
        let event = days
            .get_key_value(&(year, month, selected))
            .filter(|_| chosen)
            .or_else(|| days.range(first..=last).next());
        if let Some(((_, _, day), title)) = event {
            let label = &MONTHS[month as usize - 1][..3];
            return Some((
                Some(*day),
                format!("{day} {label}  ·  Hong Kong{source}"),
                title.clone(),
            ));
        }
        let message = if days.range((year, 1, 1)..=(year, 12, 31)).next().is_some() {
            "No public holidays this month".into()
        } else {
            format!("No dates available for {year}")
        };
        Some((None, format!("{heading}{source}"), message))
    }

    pub fn refresh(&mut self, local: &DateTime) -> bool {
        if self.today == local.ymd() {
            return false;
        }
        let follow = self.first.year() == self.today.0 && self.first.month() == self.today.1;
        self.today = local.ymd();
        if follow {
            self.navigate(0);
        }
        true
    }

    fn footer(font: i32) -> i32 {
        3 * font.clamp(13, 18) + 26
    }

    pub fn size(font: i32, width: i32, height: i32, holidays: bool) -> (i32, i32) {
        let font = font.clamp(13, 18);
        let footer = if holidays { Self::footer(font) } else { 0 };
        (
            (7 * (font + 30) + 32).min(width),
            (8 * (font + 22) + 24 + footer).min(height),
        )
    }

    pub fn scene(&self, w: i32, h: i32, font: i32) -> Scene {
        let pad = (w / 20).min(16);
        let inner = w - 2 * pad;
        let (year, month, _) = self.first.ymd();
        let details = self.details(year, month);
        let footer = if details.is_some() {
            Self::footer(font).min(h / 4)
        } else {
            0
        };
        let row = ((h - 2 * pad - footer) / 8).max(1);
        let font = font.clamp(13, 18).min(row - 3).min(inner / 18).max(1);
        let nav = row.min(inner / 8);
        let today_w = (font * 5).min(inner / 4);
        let label = Target::CalendarLabel;
        let mut nodes = Vec::with_capacity(53 + 2 * usize::from(details.is_some()));
        let mut add = |target, text: String, tone, x, y, w, h, font, bold| {
            nodes.push(Node {
                chip: Chip::new(target, text, "", Glyph::None, tone),
                x,
                y,
                w,
                h,
                font,
                bold,
                pad: 0,
                chart: 0,
                icon: 0,
                hot: false,
                scroll: None,
            })
        };
        let name = MONTHS[month as usize - 1];
        let heading = if w < 310 { &name[..3] } else { name };
        let controls = w - pad - 2 * nav - today_w;
        add(
            label,
            format!("{heading} {year}"),
            Tone::Normal,
            pad,
            pad,
            controls - pad - 2,
            row,
            font + 3,
            true,
        );
        add(
            Target::Month(-1),
            "‹".into(),
            Tone::Normal,
            controls,
            pad,
            nav,
            row,
            font + 9,
            true,
        );
        add(
            Target::Month(0),
            "Today".into(),
            Tone::Active,
            controls + nav,
            pad,
            today_w,
            row,
            font - 1,
            true,
        );
        add(
            Target::Month(1),
            "›".into(),
            Tone::Normal,
            w - pad - nav,
            pad,
            nav,
            row,
            font + 9,
            true,
        );
        let column = |i| (pad + inner * i / 7, inner * (i + 1) / 7 - inner * i / 7);
        for (i, name) in WEEK.iter().enumerate() {
            let (x, width) = column(i as i32);
            let name = if width < 30 { &name[..1] } else { name };
            add(
                label,
                name.to_string(),
                Tone::Muted,
                x,
                pad + row,
                width,
                row,
                (font - 2).max(1),
                true,
            );
        }
        let start = self.first.day_of_week() - 1;
        // Six rows keep the popup anchored while navigating shorter months.
        for i in 0..42 {
            let (x, width) = column(i % 7);
            let y = pad + (2 + i / 7) * row;
            let Ok(date) = self.first.add_days(i - start) else {
                continue;
            };
            let current = date.month() == month;
            let today = current && date.ymd() == self.today;
            let holiday = current
                && matches!(&self.holidays, Some(Schedule::Dates { days, .. }) if days.contains_key(&date.ymd()));
            let day = date.day_of_month();
            let selected = holiday && details.as_ref().is_some_and(|d| d.0 == Some(day));
            let tone = if today {
                Tone::Launch
            } else if selected {
                Tone::Active
            } else if holiday {
                Tone::Accent
            } else if current {
                Tone::Normal
            } else {
                Tone::Muted
            };
            let side = width.min(row);
            add(
                if holiday { Target::Holiday(day) } else { label },
                day.to_string(),
                tone,
                x + (width - side) / 2,
                y,
                side,
                row,
                font,
                today || holiday,
            );
        }
        if let Some((_, title, body)) = details {
            let y = pad + 8 * row + (footer / 12);
            let heading_h = (font + 9).min(footer / 3);
            add(
                Target::HolidayHeading,
                title,
                Tone::Accent,
                pad,
                y,
                inner,
                heading_h,
                (font - 2).max(1),
                true,
            );
            add(
                Target::HolidayName,
                body,
                Tone::Normal,
                pad,
                y + heading_h,
                inner,
                (h - y - pad - heading_h).max(1),
                font,
                false,
            );
        }
        Scene {
            kind: Kind::Calendar,
            w,
            h,
            nodes,
            overflow: vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn date(year: i32, month: i32, day: i32) -> DateTime {
        DateTime::from_utc(year, month, day, 23, 59, 0.).unwrap()
    }

    #[test]
    fn leap_days_and_six_week_months_align_with_monday() {
        let mut cal = Calendar::new(&date(2024, 2, 29)).unwrap();
        let scene = cal.scene(340, 312, 14);
        let days = &scene.nodes[11..];
        assert_eq!(days.len(), 42);
        assert_eq!(days[3].chip.text, "1");
        assert_eq!(days[31].chip.tone, Tone::Launch);
        assert_eq!(days[32].chip.tone, Tone::Muted);
        assert!(cal.navigate(1));
        assert!(cal.navigate(1));
        let april = cal.scene(340, 312, 14);
        assert_eq!(april.nodes[11].chip.text, "1");
        assert!(cal.navigate(5));
        let september = cal.scene(340, 312, 14);
        assert_eq!(september.nodes[11 + 6].chip.text, "1");
        assert_eq!(september.nodes[11 + 35].chip.text, "30");
        assert!(cal.navigate(0));
        assert_eq!(cal.scene(340, 312, 14), scene);
    }

    #[test]
    fn today_follows_midnight_unless_browsing_another_month() {
        let mut cal = Calendar::new(&date(2025, 12, 31)).unwrap();
        assert!(!cal.refresh(&date(2025, 12, 31)));
        assert!(cal.refresh(&date(2026, 1, 1)));
        assert_eq!(cal.first.ymd(), (2026, 1, 1));
        assert!(cal.navigate(-1));
        assert!(cal.refresh(&date(2026, 1, 2)));
        assert_eq!(cal.first.ymd(), (2025, 12, 1));
        assert!(cal.navigate(0));
        assert_eq!(cal.first.ymd(), (2026, 1, 1));
        assert!(!cal.navigate(0));
    }

    #[test]
    fn holiday_selection_follows_the_displayed_month() {
        let mut cal = Calendar::new(&date(2026, 12, 26)).unwrap();
        assert_eq!(cal.details(2026, 12), None);
        assert!(!cal.select(25));
        cal.holidays = Some(Schedule::Dates {
            days: std::rc::Rc::new(std::collections::BTreeMap::from([
                ((2026, 12, 25), "Christmas Day".into()),
                (
                    (2026, 12, 26),
                    "The first weekday after Christmas Day".into(),
                ),
                ((2027, 1, 1), "The first day of January".into()),
            ])),
            saved: true,
        });
        let (w, h) = Calendar::size(14, 1920, 1080, true);
        let first = cal.scene(w, h, 14);
        assert_eq!(first.nodes[53].chip.text, "26 Dec  ·  Hong Kong  ·  Saved");
        let holidays: Vec<_> = first
            .nodes
            .iter()
            .filter_map(|node| {
                let Target::Holiday(day) = node.chip.target else {
                    return None;
                };
                let hit = first.hit((node.x + node.w / 2) as f64, (node.y + node.h / 2) as f64);
                assert_eq!(hit.unwrap().target, Target::Holiday(day));
                Some(day)
            })
            .collect();
        assert_eq!(holidays, [25, 26]);
        assert!(!cal.select(24));
        assert!(cal.select(25));
        assert!(!cal.select(25));
        assert_eq!(cal.scene(w, h, 14).nodes[54].chip.text, "Christmas Day");
        assert!(cal.navigate(0));
        assert_eq!(cal.scene(w, h, 14), first);
        assert!(cal.navigate(1));
        assert!(!cal.select(25));
        assert_eq!(cal.details(2027, 1).unwrap().0, Some(1));
        assert_eq!(
            cal.details(2027, 2).unwrap().2,
            "No public holidays this month"
        );
        assert_eq!(
            cal.details(2028, 1).unwrap().2,
            "No dates available for 2028"
        );
    }

    #[test]
    fn holiday_status_stays_inside_the_popup() {
        let mut cal = Calendar::new(&date(2026, 9, 6)).unwrap();
        for status in [Schedule::Loading, Schedule::Unavailable] {
            cal.holidays = Some(status);
            for (font, width, height) in [(10, 240, 175), (14, 320, 310), (32, 3840, 2100)] {
                let (w, h) = Calendar::size(font, width, height, true);
                let view = cal.scene(w, h, font);
                assert_eq!(view.nodes[53].chip.text, "Hong Kong holidays");
                assert!(!view.nodes[54].chip.text.is_empty());
                for node in &view.nodes {
                    assert!(
                        node.x >= 0 && node.y >= 0 && node.x + node.w <= w && node.y + node.h <= h
                    );
                }
            }
        }
    }

    #[test]
    fn header_targets_fit_small_and_large_displays() {
        let cal = Calendar::new(&date(2026, 9, 6)).unwrap();
        for (font, width, height) in [(10, 240, 175), (14, 320, 310), (32, 3840, 2100)] {
            let (w, h) = Calendar::size(font, width, height, false);
            let view = cal.scene(w, h, font);
            assert!(w <= width && h <= height);
            for node in &view.nodes {
                assert!(node.x >= 0 && node.y >= 0 && node.x + node.w <= w && node.y + node.h <= h);
            }
            for (node, step) in view.nodes[1..4].iter().zip([-1, 0, 1]) {
                let hit = view.hit((node.x + node.w / 2) as f64, (node.y + node.h / 2) as f64);
                assert_eq!(hit.unwrap().target, Target::Month(step));
            }
        }
    }
}

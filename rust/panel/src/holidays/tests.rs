use super::*;
use std::{os::unix::fs::symlink, path::PathBuf};

const SAMPLE: &[u8] = b"BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\n\
DTSTART;VALUE=DATE:20260217\r\nDTEND;VALUE=DATE:20260218\r\n\
SUMMARY:Example holiday\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("picklede-1823-{}", glib::uuid_string_random()));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn expire(path: &Path) {
    let file = File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() - DAY - Duration::from_secs(60))
        .unwrap();
}

#[test]
fn civil_dates_and_folded_utf8_keep_their_meaning() {
    let calendar = b"\xef\xbb\xbfBEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
        BEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20240229\r\nDTEND;VALUE=DATE:20240301\r\n\
        SUMMARY;LANGUAGE=en:Sample\xe2\r\n \x80\x99s\\, Holiday\\;\\n\
        Name\r\n\t: Day 1\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nDTSTART:20251231\r\nDTEND:20260101\r\n\
        SUMMARY:A\\\\B\r\nEND:VEVENT\r\nEND:VCALENDAR";
    let days = ical::parse(calendar).unwrap();
    assert_eq!(days.len(), 2);
    assert_eq!(days[&(2024, 2, 29)], "Sample’s, Holiday; Name: Day 1");
    assert_eq!(days[&(2025, 12, 31)], "A\\B");
}

#[test]
fn reject_incomplete_and_unsupported_events_as_a_whole() {
    let sample = std::str::from_utf8(SAMPLE).unwrap();
    for (from, to) in [
        ("20260217", "20260229"),
        ("20260217", "20260217T120000Z"),
        ("20260218", "20260219"),
        (";VALUE=DATE", ";TZID=Asia/Hong_Kong"),
        ("SUMMARY:", "X-NAME:"),
        ("Example holiday", "   "),
        ("Example holiday", "bad\0text"),
        ("Example holiday", "bad\\escape"),
        ("END:VEVENT", "BEGIN:VEVENT"),
        ("END:VEVENT", "RRULE:FREQ=YEARLY\nEND:VEVENT"),
        ("END:VEVENT", "SUMMARY:Repeated\nEND:VEVENT"),
        ("END:VCALENDAR", "BEGIN:VEVENT\nEND:VEVENT\nEND:VCALENDAR"),
        ("END:VCALENDAR", ""),
    ] {
        assert!(
            ical::parse(sample.replace(from, to).as_bytes()).is_none(),
            "{to:?}"
        );
    }
    let duplicate = sample.replace(
        "END:VCALENDAR",
        "BEGIN:VEVENT\nDTSTART:20260217\nSUMMARY:Duplicate\nEND:VEVENT\nEND:VCALENDAR",
    );
    assert!(ical::parse(duplicate.as_bytes()).is_none());
    assert!(ical::parse(b"BEGIN:VCALENDAR\nEND:VCALENDAR").is_none());
    assert!(ical::parse(b"<html>Error</html>").is_none());
    assert!(ical::parse(&[0xff]).is_none());
}

#[test]
fn bound_downloads_titles_and_event_counts() {
    let mut data = SAMPLE.to_vec();
    data.resize(LIMIT + 1, b'\n');
    assert!(ical::parse(&data).is_none());
    let title = std::str::from_utf8(SAMPLE)
        .unwrap()
        .replace("Example holiday", &"x".repeat(193));
    assert!(ical::parse(title.as_bytes()).is_none());
    let mut calendar = "BEGIN:VCALENDAR\n".to_owned();
    for year in 2000..2513 {
        calendar.push_str(&format!(
            "BEGIN:VEVENT\nDTSTART:{year}0101\nSUMMARY:Example\nEND:VEVENT\n"
        ));
    }
    calendar.push_str("END:VCALENDAR");
    assert!(ical::parse(calendar.as_bytes()).is_none());
}

#[test]
fn first_open_and_overlapping_requests_share_one_download() {
    let temp = Scratch::new();
    let dir = temp.0.join("1823");
    assert!(read_cache(&dir).is_none());
    let first = refresh(&dir, || {
        let _ = refresh(&dir, || panic!("overlapping download"));
        Some(SAMPLE.to_vec())
    })
    .unwrap();
    assert!(fresh(first.checked));
    assert_eq!(first.days.unwrap(), read_cache(&dir).unwrap().0);
    let next = refresh(&dir, || panic!("duplicate download")).unwrap();
    assert_eq!(next.checked, first.checked);
    assert_eq!(fs::read(dir.join("en.ics")).unwrap(), SAMPLE);
}

#[test]
fn a_failed_first_open_keeps_its_retry_time_after_restart() {
    let temp = Scratch::new();
    let dir = &temp.0;
    assert!(refresh(dir, || None).unwrap().days.is_none());
    assert!(read_cache(dir).is_none());
    let stamp = File::options()
        .write(true)
        .open(dir.join("last-check"))
        .unwrap();
    stamp
        .set_modified(SystemTime::now() - Duration::from_secs(23 * 3600))
        .unwrap();
    let expected = stamp.metadata().unwrap().modified().unwrap();
    let next = refresh(dir, || panic!("retried too early")).unwrap();
    assert_eq!(next.checked, expected);
    expire(&dir.join("last-check"));
    assert!(
        refresh(dir, || Some(SAMPLE.to_vec()))
            .unwrap()
            .days
            .is_some()
    );
}

#[test]
fn stale_data_survives_offline_and_malformed_responses() {
    let temp = Scratch::new();
    let dir = &temp.0;
    let path = dir.join("en.ics");
    fs::write(&path, SAMPLE).unwrap();
    expire(&path);
    let old = read_cache(dir).unwrap();
    assert!(!fresh(old.1));
    for result in [
        None,
        Some(b"BEGIN:VCALENDAR\nBEGIN:VEVENT\n".to_vec()),
        Some(vec![0; LIMIT + 1]),
    ] {
        assert!(refresh(dir, || result).unwrap().days.is_none());
        assert_eq!(read_cache(dir).unwrap(), old);
        assert_eq!(fs::read(&path).unwrap(), SAMPLE);
        expire(&dir.join("last-check"));
    }
    let new = std::str::from_utf8(SAMPLE)
        .unwrap()
        .replace("Example holiday", "Updated holiday");
    assert!(
        refresh(dir, || Some(new.into_bytes()))
            .unwrap()
            .days
            .is_some()
    );
    let (days, modified) = read_cache(dir).unwrap();
    assert!(fresh(modified));
    assert_eq!(days[&(2026, 2, 17)], "Updated holiday");
}

#[test]
fn unsafe_cache_entries_never_modify_another_file() {
    let temp = Scratch::new();
    let dir = &temp.0;
    let target = dir.join("target");
    fs::write(&target, SAMPLE).unwrap();
    let stamp = dir.join("last-check");
    let path = dir.join("en.ics");
    for link in [&stamp, &path] {
        symlink(&target, link).unwrap();
        assert!(read_cache(dir).is_none());
        assert!(refresh(dir, || panic!("unsafe cache path")).is_none());
        fs::remove_file(link).unwrap();
    }
    fs::hard_link(&target, &stamp).unwrap();
    expire(&stamp);
    assert!(refresh(dir, || panic!("hard-linked stamp")).is_none());
    assert_eq!(fs::read(&target).unwrap(), SAMPLE);
    fs::write(path, vec![0; LIMIT + 1]).unwrap();
    assert!(read_cache(dir).is_none());
}

#[test]
#[ignore = "Uses the official 1823 HTTPS calendar with PICKLEDE_TEST_1823=1"]
fn official_calendar() {
    assert_eq!(std::env::var("PICKLEDE_TEST_1823").as_deref(), Ok("1"));
    let bytes = download().expect("Cannot download the official English iCal");
    let days = ical::parse(&bytes).expect("Invalid 1823 calendar");
    println!(
        "1823 calendar, {} bytes, {} dates, {:?} to {:?}",
        bytes.len(),
        days.len(),
        days.first_key_value().unwrap().0,
        days.last_key_value().unwrap().0
    );
}

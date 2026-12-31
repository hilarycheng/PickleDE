use picklede_viewer::{compare::*, search::*, *};
use std::path::Path;
use std::{
    fs,
    io::{ErrorKind, Seek, SeekFrom, Write},
};

#[test]
fn sparse_100_gib_keeps_exact_positions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large");
    let mut f = fs::File::create(&path).unwrap();
    #[cfg(windows)]
    {
        use std::{
            os::windows::io::AsRawHandle,
            ptr::{null, null_mut},
        };
        use windows_sys::Win32::System::{IO::DeviceIoControl, Ioctl::FSCTL_SET_SPARSE};
        let mut returned = 0;
        // Never extend the fixture on a volume without sparse file support.
        let ok = unsafe {
            DeviceIoControl(
                f.as_raw_handle(),
                FSCTL_SET_SPARSE,
                null(),
                0,
                null_mut(),
                0,
                &mut returned,
                null_mut(),
            )
        };
        assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
    }
    let len = 100u64 << 30;
    for at in [(1u64 << 32) - 8, (1 << 32) + 1, len / 2, len - 4] {
        f.seek(SeekFrom::Start(at)).unwrap();
        f.write_all("中!".as_bytes()).unwrap();
    }
    drop(f);
    let mut src = Source::open(&path).unwrap();
    assert_eq!(src.stamp.len, len);
    for at in [(1u64 << 32) - 8, (1 << 32) + 1, len / 2, len - 4] {
        assert_eq!(src.read(at + 1, 1).unwrap(), [0xb8]);
        let rows = src.lines(at + 1, Encoding::Utf8).unwrap();
        assert!(rows[0].1.starts_with("中!"));
        assert!(rows[0].1.chars().count() <= 513);
        assert_eq!(src.read(at + 1, 1).unwrap(), [0xb8]);
    }
    assert_eq!(src.tail(Encoding::Utf8, 24).unwrap(), len - WINDOW as u64);
    assert!(src.read(0, usize::MAX).is_err());
    assert_eq!(offset("0x100000001").unwrap(), 4294967297);
    assert!(offset("18446744073709551616").is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn search_crosses_windows_and_cancels() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bytes");
    let pos = WINDOW - 2;
    let mut bytes = vec![0xff; pos];
    bytes.extend(b"abcd\n123\nabcd");
    fs::write(&path, &bytes).unwrap();
    let mut f = Source::open(&path).unwrap();
    for p in [
        Pattern::new("abcd", Encoding::Utf8, false, false),
        Pattern::new("61 62 63 64", Encoding::Utf8, true, false),
        Pattern::new("ab[c-d]{2}", Encoding::Utf8, false, true),
    ] {
        let p = p.unwrap();
        assert_eq!(
            find(&mut f, &p, 0, false, |_| Ok(())).unwrap(),
            Some(pos as u64)
        );
        assert_eq!(
            find(&mut f, &p, u64::MAX, true, |_| Ok(())).unwrap(),
            Some(pos as u64 + 9)
        );
        assert_eq!(
            find(&mut f, &p, pos as u64 + 9, true, |_| Ok(())).unwrap(),
            Some(pos as u64)
        );
    }
    assert!(Pattern::new(".*", Encoding::Utf8, false, true).is_err());
    assert!(Pattern::new("0x", Encoding::Utf8, true, false).is_err());
    assert_eq!(
        line(&mut f, Encoding::Utf8, 3, |_| Ok(())).unwrap(),
        Some(pos as u64 + 9)
    );
    let mut count = 0;
    assert_eq!(
        line(&mut f, Encoding::Utf8, 8, |_| {
            count += 1;
            if count > 1 {
                Err(ErrorKind::Interrupted.into())
            } else {
                Ok(())
            }
        })
        .unwrap_err()
        .kind(),
        ErrorKind::Interrupted
    );
    assert!(f.lines(0, Encoding::Utf8).unwrap()[0].1.contains('�'));
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn encodings_follow_rotation_and_truncation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("log");
    for enc in [Encoding::Utf8, Encoding::Le, Encoding::Be, Encoding::Big5] {
        fs::write(&path, enc.encode("甲\r\n乙").unwrap()).unwrap();
        let mut src = Source::open(&path).unwrap();
        let at = src.move_lines(0, 1, enc).unwrap();
        assert_eq!(src.lines(at, enc).unwrap()[0].1, "乙");
        assert_eq!(src.move_lines(at, -1, enc).unwrap(), 0);
    }
    let mut watch = watch::Watch::new(dir.path()).unwrap();
    let stamp = || Source::open(&path).unwrap().stamp;
    let old = Source::open(&path).unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"new")
        .unwrap();
    let grown = stamp();
    assert_eq!(old.stamp.change(&grown), "Appended");
    assert!(old.verify().is_err());
    fs::write(&path, b"").unwrap();
    let short = stamp();
    assert_eq!(grown.change(&short), "Truncated");
    fs::rename(&path, dir.path().join("old")).unwrap();
    fs::write(&path, b"new").unwrap();
    assert_eq!(short.change(&stamp()), "Replaced");
    assert!(watch.changed().unwrap());
}

#[test]
fn comparison_is_exact_and_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let left = dir.path().join("left");
    let right = dir.path().join("right");
    for d in [&left, &right] {
        fs::create_dir_all(d.join("nested")).unwrap();
        fs::write(d.join("nested/same"), b"test").unwrap();
    }
    fs::write(left.join("item"), b"ABC").unwrap();
    fs::write(right.join("item"), b"xBy").unwrap();
    fs::write(left.join("old"), b"").unwrap();
    fs::write(right.join("new"), b"").unwrap();
    let mut a = Source::open(&left.join("item")).unwrap();
    let mut b = Source::open(&right.join("item")).unwrap();
    assert_eq!(
        difference(&mut a, &mut b, 0, false, |_| Ok(())).unwrap(),
        Some(0)
    );
    assert_eq!(
        difference(&mut a, &mut b, 3, true, |_| Ok(())).unwrap(),
        Some(2)
    );
    let mut entries = std::collections::HashMap::new();
    tree(
        &left,
        &right,
        || Ok(()),
        |p, s| {
            entries.insert(p.to_owned(), s);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(entries[Path::new("item")], Status::Changed);
    assert_eq!(entries[Path::new("nested/same")], Status::Equal);
    assert_eq!(entries[Path::new("new")], Status::Added);
    assert_eq!(entries[Path::new("old")], Status::Missing);
    assert_eq!(fs::read(left.join("item")).unwrap(), b"ABC");
    assert_eq!(fs::read(right.join("item")).unwrap(), b"xBy");
}

#[test]
fn wrap_is_bounded_and_round_trips_mixed_width_offsets() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wide");
    for enc in [Encoding::Utf8, Encoding::Le, Encoding::Be, Encoding::Big5] {
        let text = "A中B文C\r\nD";
        fs::write(&path, enc.encode(text).unwrap()).unwrap();
        let mut file = Source::open(&path).unwrap();
        let rows = file.wrapped(0, enc, 4, 10).unwrap();
        assert_eq!(
            rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            ["A中B", "文C", "D"]
        );
        let next = enc.encode("A中B").unwrap().len() as u64;
        assert_eq!(rows[1].at, next);
        assert_eq!(file.step_rows(0, enc, 4, 1).unwrap(), next);
        assert_eq!(file.step_rows(next, enc, 4, -1).unwrap(), 0);
        assert_eq!(file.wrapped(next, enc, 10, 1).unwrap()[0].text, "文C");
        assert_eq!(file.lines(next, enc).unwrap()[0].1, "文C");
        assert_eq!(
            file.read(next, enc.width()).unwrap(),
            enc.encode("文").unwrap()[..enc.width()]
        );
    }
    fs::write(&path, "e\u{301}🙂中文\tA").unwrap();
    let mut src = Source::open(&path).unwrap();
    let rows = src.wrapped(0, Encoding::Utf8, 3, 4).unwrap();
    assert_eq!(rows[0].text, "e\u{301}🙂");
    assert_eq!(rows[1].at, 7);
    fs::write(&path, vec![b'x'; WINDOW * 5]).unwrap();
    let mut src = Source::open(&path).unwrap();
    let start = WINDOW as u64 - 3;
    let next = src.step_rows(start, Encoding::Utf8, 80, 22).unwrap();
    assert_eq!(next, start + 1760);
    assert_eq!(src.step_rows(next, Encoding::Utf8, 80, -22).unwrap(), start);
    let rows = src.wrapped(next, Encoding::Utf8, 80, usize::MAX).unwrap();
    assert!(rows.len() <= ROWS + 1);
    assert_eq!(rows[0].text.len(), 80);
    assert_eq!(
        src.wrapped(next, Encoding::Utf8, 40, 10).unwrap()[0].at,
        next
    );
}

#[test]
fn cursor_drag_and_line_selection_use_original_graphemes_and_line_endings() {
    use selection::{Cursor, Kind};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mixed");
    for enc in [Encoding::Utf8, Encoding::Le, Encoding::Be] {
        let original = enc.encode("\u{feff}A中e\u{301}🙂Z\r\n\tq\n\nlast").unwrap();
        fs::write(&path, &original).unwrap();
        let mut file = Source::open(&path).unwrap();
        let rows = file.fragments(0, enc, 4, false, 20).unwrap();
        let mut c = Cursor::default();
        c.place(rows[0].hit(2, false), false);
        assert_eq!(c.point.cell.col, 1);
        c.horizontal(&rows[0], true);
        assert_eq!(c.point.cell.col, 3);
        c.select(Kind::Character);
        assert_eq!(file.copy_selection(&c, enc, 4, false).unwrap(), "e\u{301}");
        c.place(rows[1].hit(0, false), false);
        c.place(rows[0].hit(1, false), true);
        assert_eq!(
            file.copy_selection(&c, enc, 4, false).unwrap(),
            "中e\u{301}🙂"
        );
        assert_eq!(c.highlight(&rows[0]), Some(1..4));
        c.place(rows[1].hit(0, false), false);
        c.select(Kind::Line);
        assert_eq!(c.highlight(&rows[0]), Some(0..4));
        assert_eq!(
            file.copy_selection(&c, enc, 4, false).unwrap(),
            "A中e\u{301}🙂Z\r\n"
        );
        c.vertical(&rows[3]);
        assert_eq!(
            file.copy_selection(&c, enc, 4, false).unwrap(),
            "A中e\u{301}🙂Z\r\n\tq\n"
        );
        c.place(rows[4].hit(0, false), false);
        c.select(Kind::Line);
        assert_eq!(file.copy_selection(&c, enc, 4, false).unwrap(), "\n");
        c.vertical(&rows[5]);
        assert_eq!(file.copy_selection(&c, enc, 4, false).unwrap(), "\nlast");
        assert_eq!(fs::read(&path).unwrap(), original);
    }
}

#[test]
fn block_selection_preserves_columns_across_short_wide_and_paged_rows() {
    use selection::{Cursor, Kind};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("block");
    for enc in [Encoding::Big5, Encoding::Le, Encoding::Utf8] {
        let text = format!("abcdef\nX\nA中d\n{}last", "123456\n".repeat(90));
        fs::write(&path, enc.encode(&text).unwrap()).unwrap();
        let mut file = Source::open(&path).unwrap();
        let rows = file.fragments(0, enc, 10, false, 4).unwrap();
        let mut c = Cursor::default();
        c.place(rows[0].hit(1, false), false);
        c.select(Kind::Block);
        c.vertical(&rows[1]);
        c.vertical(&rows[2]);
        assert_eq!(c.point.cell.col, 1);
        assert_eq!(c.highlight(&rows[1]), None);
        assert_eq!(c.highlight(&rows[2]), Some(1..3));
        assert_eq!(file.copy_selection(&c, enc, 10, false).unwrap(), "bc\n\n中");
        let last = file
            .fragments(file.stamp.len - 4 * enc.width() as u64, enc, 10, false, 1)
            .unwrap();
        c.vertical(&last[0]);
        c.horizontal(&last[0], true);
        assert_eq!(
            file.copy_selection(&c, enc, 10, false).unwrap(),
            format!("bc\n\n中\n{}as", "23\n".repeat(90))
        );
        c.select(Kind::Block);
        assert!(c.anchor.is_none());
    }
}

#[test]
fn hex_selection_copies_bytes_and_rejects_stale_or_oversized_ranges() {
    use selection::{Cursor, Kind};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("binary");
    let original: Vec<u8> = (0..32).collect();
    fs::write(&path, &original).unwrap();
    let mut file = Source::open(&path).unwrap();
    let rows = file.fragments(0, Encoding::Utf8, 0, true, 2).unwrap();
    let mut c = Cursor::default();
    c.place(rows[0].hit(68, true), false);
    assert_eq!(c.point.cell.start, 1);
    c.select(Kind::Block);
    c.vertical(&rows[1]);
    c.horizontal(&rows[1], true);
    assert_eq!(
        file.copy_selection(&c, Encoding::Utf8, 0, true).unwrap(),
        "01 02\n11 12"
    );
    c.select(Kind::Line);
    assert_eq!(
        file.copy_selection(&c, Encoding::Utf8, 0, true).unwrap(),
        "00 01 02 03 04 05 06 07 08 09 0A 0B 0C 0D 0E 0F\n10 11 12 13 14 15 16 17 18 19 1A 1B 1C 1D 1E 1F"
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    fs::write(&path, vec![b'x'; 1_048_577]).unwrap();
    assert!(file.copy_selection(&c, Encoding::Utf8, 0, true).is_err());
    let mut file = Source::open(&path).unwrap();
    let point = file.fragments(100, Encoding::Utf8, 40, false, 1).unwrap()[0].hit(0, false);
    c.place(point, false);
    c.select(Kind::Line);
    assert!(file.copy_selection(&c, Encoding::Utf8, 40, false).is_err());
}

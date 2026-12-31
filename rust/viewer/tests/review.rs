use picklede_viewer::{Encoding, Source, review::*, search};
use std::{fs, path::Path};

fn fixtures(data: &[&[u8]], check: impl FnOnce(&mut [&mut Source])) {
    let dir = tempfile::tempdir().unwrap();
    let paths: Vec<_> = data
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let path = dir.path().join(i.to_string());
            fs::write(&path, d).unwrap();
            let time = path.metadata().unwrap().modified().unwrap();
            (path, time)
        })
        .collect();
    let mut files: Vec<_> = paths
        .iter()
        .map(|(p, _)| Source::open(p).unwrap())
        .collect();
    check(&mut files.iter_mut().collect::<Vec<_>>());
    drop(files);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), data.len());
    for ((path, time), expected) in paths.iter().zip(data) {
        assert_eq!(fs::read(path).unwrap(), *expected);
        assert_eq!(path.metadata().unwrap().modified().unwrap(), *time);
    }
}
#[test]
fn three_way_alignment_preserves_original_locations() {
    fixtures(&[b"a\nb\nc\n", b"a\nx\nb\nc\n", b"a\nb\nz\n"], |files| {
        let p = align(files, Encoding::Utf8, &Options::default(), 40, |_| Ok(())).unwrap();
        assert_eq!(p.starts, [1, 3]);
        assert_eq!(p.view(0, true, 9), [1, 3]);
        assert_eq!(p.scroll(3, true, -1), 1);
        assert_eq!(p.overview().iter().sum::<i32>(), 2);
        assert_eq!(
            p.rows[1].cells.map(|v| v.map(|c| c.at)),
            [None, Some(2), None]
        );
        assert_eq!(
            p.rows[2].cells.map(|v| v.map(|c| c.number)),
            [Some(2), Some(3), Some(2)]
        );
        assert_eq!(p.locate(2, 4), 3);
        assert_eq!(inline("中a文", "中界文"), [vec![(2, 1)], vec![(2, 2)]]);
    });
}
#[test]
fn comparison_filters_are_opt_in_and_preserve_sources() {
    for (a, b, opt) in [
        (
            "a b",
            "ab",
            Options {
                spaces: true,
                ..Default::default()
            },
        ),
        (
            "abc",
            "AbC",
            Options {
                case: true,
                ..Default::default()
            },
        ),
        (
            "a\n\nb",
            "a\nb",
            Options {
                empty: true,
                ..Default::default()
            },
        ),
        (
            "a\r\n",
            "a\n",
            Options {
                eol: true,
                ..Default::default()
            },
        ),
        (
            "id=12",
            "id=3",
            Options {
                ignore: "[0-9]+".into(),
                ..Default::default()
            },
        ),
    ] {
        fixtures(&[a.as_bytes(), b.as_bytes()], |f| {
            let mut compare = |o| align(f, Encoding::Utf8, &o, 22, |_| Ok(()));
            assert!(!compare(Options::default()).unwrap().starts.is_empty());
            assert!(compare(opt).unwrap().starts.is_empty());
            assert!(
                compare(Options {
                    ignore: "[".into(),
                    ..Default::default()
                })
                .is_err()
            );
        });
    }
    let inc = globs("*.rs; *.txt").unwrap();
    let exc = globs("target;secret*").unwrap();
    for (name, ok) in [
        ("a/b.rs", true),
        ("a/doc.txt", true),
        ("target/a.rs", false),
        ("a/secret.txt", false),
        ("a.png", false),
    ] {
        assert_eq!(path_matches(Path::new(name), &inc, &exc), ok);
    }
    assert!(globs("[").is_err());
}
#[test]
fn navigation_and_find_all_respect_offsets_and_limits() {
    for enc in [Encoding::Le, Encoding::Be, Encoding::Utf8] {
        let data = enc.encode("A\r\n(中(x))\t ").unwrap();
        fixtures(&[&data], |f| {
            let at = enc.encode("A\r\n").unwrap().len() as u64;
            let end = enc.encode("A\r\n(中(x)").unwrap().len() as u64;
            assert_eq!(position(f[0], enc, at, |_| Ok(())).unwrap(), (2, 0));
            for (from, to) in [(at, end), (end, at)] {
                assert_eq!(bracket(f[0], enc, from, |_| Ok(())).unwrap(), Some(to));
            }
            let rows = f[0].fragments(0, enc, 40, false, 2).unwrap();
            assert_eq!(markers(&rows[0], rows[0].ending), "A␍␊");
            assert!(markers(&rows[1], "").contains("→·"));
        });
    }
    assert_eq!(MAX_RESULTS, 500);
    fixtures(&[&b"ab".repeat(700)], |f| {
        let pat = search::Pattern::new("b", Encoding::Utf8, false, false).unwrap();
        let hits = search::all(f[0], &pat, |_| Ok(())).unwrap();
        assert_eq!(hits, (0..=500).map(|i| 2 * i + 1).collect::<Vec<_>>());
        assert!(search::all(f[0], &pat, |_| Err(std::io::Error::other("cancel"))).is_err());
    });
}
#[test]
fn alignment_limits_never_truncate_the_original() {
    assert_eq!((MAX_DIFF_BYTES, MAX_DIFF_ROWS), (4194304, 65536));
    for data in [vec![b'a'; 4194305], vec![b'\n'; 65537]] {
        fixtures(&[&data, b""], |f| {
            assert!(align(f, Encoding::Utf8, &Options::default(), 80, |_| Ok(())).is_err())
        });
    }
}

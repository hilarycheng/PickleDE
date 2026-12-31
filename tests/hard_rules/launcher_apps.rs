use super::*;
use std::cell::Cell;

fn fixture(count: usize) -> Catalog {
    let items = (0..count)
        .map(|i| {
            [
                format!("app{i}.desktop"),
                format!("Example {i:04}"),
                format!("detail{i}"),
                format!("tag{i}"),
            ]
        })
        .collect();
    Catalog::new(items, &serde_json::Value::Null, &[])
}

#[test]
fn sp02_sp03_sp07_visible_rows_only_and_search_is_lazy_and_complete() {
    for count in [100, 180, 500, 1000] {
        let mut catalog = fixture(count);
        let calls = Cell::new(0);
        for text in ["", "   "] {
            catalog.filter(text, |_, _, _| {
                calls.set(calls.get() + 1);
                None
            });
            assert_eq!(calls.get(), 0);
            assert_eq!(catalog.len(), count);
            assert_eq!(catalog.rows(0, 7).count(), 7);
            assert_eq!(catalog.rows(7, 7).next().unwrap()[0], "app7.desktop");
        }
        let query = format!("tag{}", count - 1);
        catalog.filter(&query, |_, search, _| {
            calls.set(calls.get() + 1);
            search.split_whitespace().any(|s| s == query).then_some(3)
        });
        assert_eq!(calls.get(), count);
        assert_eq!(catalog.len(), 1);
        assert_eq!(
            catalog.rows(0, 6).next().unwrap()[0],
            format!("app{}.desktop", count - 1)
        );
        catalog.filter("", |_, _, _| panic!("clearing must not score any row"));
        assert_eq!(catalog.len(), count);
    }
}

#[test]
fn sp06_recent_successes_are_unique_bounded_and_respect_hidden_apps() {
    let mut ids = Vec::new();
    for i in 0..100 {
        promote(&mut ids, &format!("app{i}.desktop"));
    }
    promote(&mut ids, "app97.desktop");
    assert_eq!(ids.len(), 64);
    assert_eq!(ids[0], "app97.desktop");
    assert_eq!(ids.iter().filter(|v| *v == "app97.desktop").count(), 1);
    let options = serde_json::json!({"search_hidden":["app99.desktop"],"search_descriptions":false,"search_keywords":false});
    let mut catalog = Catalog::new(fixture(100).items, &options, &ids);
    assert_eq!(catalog.len(), 99);
    let order = catalog
        .rows(0, 100)
        .map(|r| r[0].as_str())
        .collect::<Vec<_>>();
    assert_eq!(&order[..2], ["app97.desktop", "app98.desktop"]);
    assert_eq!(
        &order[order.len() - 2..],
        ["app34.desktop", "app35.desktop"]
    );
    catalog.filter("tag", |_, s, _| {
        assert!(!s.contains("tag") && !s.contains("detail"));
        None
    });
    assert_eq!(catalog.len(), 0);
}

#[test]
fn sp09_oversized_cache_is_rejected_without_truncating_the_live_catalog() {
    let records = fixture(1000).items;
    let bytes = shared::encode(&records).unwrap();
    assert!(bytes.len() <= 2 * 1024 * 1024);
    assert_eq!(shared::decode(&bytes).unwrap(), records);
    assert!(shared::decode(&bytes[..bytes.len() - 1]).is_none());
    assert!(shared::decode(&vec![0; 2 * 1024 * 1024 + 1]).is_none());
    let mut large = records;
    large[0][1] = "x".repeat(2 * 1024 * 1024);
    assert!(shared::encode(&large).is_none());
    assert_eq!(
        Catalog::new(large, &serde_json::Value::Null, &[]).len(),
        1000
    );
}

#[test]
fn sp11_only_one_picker_per_display_and_exit_releases_it() {
    use crate::claim_picker;
    let tmp = std::env::temp_dir().join(format!("picklede-instance-{}", std::process::id()));
    std::fs::create_dir(&tmp).unwrap();
    let first = claim_picker(&tmp, "wayland-1").unwrap().unwrap();
    assert!(claim_picker(&tmp, "wayland-1").unwrap().is_none());
    let other = claim_picker(&tmp, "wayland-2").unwrap().unwrap();
    drop(first);
    assert!(claim_picker(&tmp, "wayland-1").unwrap().is_some());
    assert!(claim_picker(&tmp, "wayland-2").unwrap().is_none());
    drop(other);
    std::fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn sp12_rust_tests_run_on_one_logical_cpu() {
    let status = std::fs::read_to_string("/proc/thread-self/status").unwrap();
    let allowed = status
        .lines()
        .find_map(|line| line.strip_prefix("Cpus_allowed_list:"))
        .unwrap()
        .trim();
    assert!(
        allowed.parse::<usize>().is_ok(),
        "expected one CPU, got {allowed}"
    );
}

use super::*;

#[test]
fn the_median_is_the_middle_value_or_the_mean_of_two() {
    assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
    assert_eq!(median(&[4.0, 1.0, 3.0, 2.0]), Some(2.5));
    assert_eq!(median(&[7.0]), Some(7.0));
    assert_eq!(median(&[]), None);
}

#[test]
fn the_range_is_the_smallest_and_the_largest_value() {
    assert_eq!(range(&[2.0, 9.0, -1.0]), Some((-1.0, 9.0)));
    assert_eq!(range(&[]), None);
}

#[test]
fn mach_units_become_nanoseconds_with_the_timebase() {
    // Apple silicon: 125/3 ns per unit.
    assert_eq!(mach_units_to_ns(3, 125, 3), Some(125));
    // Intel: one unit is one nanosecond.
    assert_eq!(mach_units_to_ns(1_500, 1, 1), Some(1_500));
    assert_eq!(mach_units_to_ns(1, 1, 0), None);
}

#[test]
fn the_tick_count_is_the_window_over_the_interval_plus_or_minus_one() {
    assert!(tick_count_ok(40, 120, 3));
    assert!(tick_count_ok(39, 120, 3));
    assert!(tick_count_ok(41, 120, 3));
    assert!(!tick_count_ok(38, 120, 3));
    assert!(!tick_count_ok(0, 120, 3));
}

#[test]
fn the_runs_alternate_in_abba_order() {
    use App::{Gpui as A, Nsh as B};
    assert_eq!(schedule(5, A, B), vec![A, B, B, A, A, B, B, A, A, B]);
    assert_eq!(schedule(1, A, B), vec![A, B]);
    assert_eq!(
        schedule(2, App::NshA, App::NshB),
        vec![App::NshA, App::NshB, App::NshB, App::NshA]
    );
}

#[test]
fn ps_cputime_parses_minutes_hours_and_days() {
    assert_eq!(parse_cputime("0:12.34").unwrap(), 12.34);
    assert_eq!(parse_cputime("1:02:03").unwrap(), 3723.0);
    assert_eq!(parse_cputime("2-00:00:01").unwrap(), 172_801.0);
    assert!(parse_cputime("").is_err());
}

#[test]
fn the_summary_takes_medians_of_valid_runs_only() {
    let runs = vec![
        json!({"app": "gtop", "valid": true, "cpu_ms_per_s": 10.0, "binary_bytes": 100}),
        json!({"app": "gtop", "valid": true, "cpu_ms_per_s": 20.0, "binary_bytes": 100}),
        json!({"app": "gtop", "valid": false, "cpu_ms_per_s": 1000.0, "binary_bytes": 100}),
        json!({"app": "gtop-nsh", "valid": true, "cpu_ms_per_s": 5.0, "binary_bytes": 50}),
    ];
    let summary = summarize(&runs, &[App::Gpui, App::Nsh]);
    assert_eq!(summary["gtop"]["valid_runs"], 2);
    assert_eq!(summary["gtop"]["invalid_runs"], 1);
    assert_eq!(summary["gtop"]["metrics"]["cpu_ms_per_s"]["median"], 15.0);
    assert_eq!(summary["gtop"]["metrics"]["cpu_ms_per_s"]["max"], 20.0);
    assert_eq!(
        summary["gtop-nsh"]["metrics"]["cpu_ms_per_s"]["median"],
        5.0
    );
    assert_eq!(
        summary["gtop-nsh"]["metrics"]["binary_bytes"]["median"],
        50.0
    );
    assert_eq!(
        summary["gtop-nsh"]["metrics"]["wakeups_per_s"]["median"],
        Value::Null
    );
}

#[test]
fn the_content_size_is_the_one_each_app_logged() {
    assert_eq!(
        content_size("x\nperf window content=1480x916\n"),
        Some("1480x916".to_owned())
    );
    assert_eq!(
        content_size("perf window content=1480x930 scale=2\n"),
        Some("1480x930".to_owned())
    );
    assert_eq!(content_size("perf window content=wide\n"), None);
    assert_eq!(content_size("nothing here\n"), None);
}

#[test]
fn the_patch_covers_each_crate_that_the_lock_takes_from_nsh() {
    let lock = "[[package]]\nname = \"chrono\"\nversion = \"0.4.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n\
[[package]]\nname = \"nsh-core\"\nversion = \"0.9.0\"\nsource = \"git+https://github.com/longbridge/nsh?branch=main#cff5125\"\n\n\
[[package]]\nname = \"nsh-macros\"\nversion = \"0.9.0\"\nsource = \"git+https://github.com/longbridge/nsh?branch=main#cff5125\"\n";
    let source = nsh_source(lock).unwrap();
    assert_eq!(source, "https://github.com/longbridge/nsh");
    assert_eq!(
        nsh_crates(lock, &source),
        vec!["nsh-core".to_owned(), "nsh-macros".to_owned()]
    );
    assert_eq!(
        patch_flags(&source, Path::new("/src/nsh"), &["nsh-core".to_owned()]),
        vec![
            "--config".to_owned(),
            "patch.\"https://github.com/longbridge/nsh\".nsh-core.path=\"/src/nsh/crates/nsh-core\""
                .to_owned(),
        ]
    );
}

#[test]
fn the_workspace_lock_names_the_source_that_nsh_compare_patches() {
    let lock = include_str!("../../../../Cargo.lock");
    let source = nsh_source(lock).expect("Cargo.lock takes nsh-core from git");
    assert!(nsh_crates(lock, &source).contains(&"nsh-core".to_owned()));
}

#[test]
fn a_window_counts_only_when_it_is_on_screen_and_belongs_to_the_app() {
    assert!(owns_window_on_screen(&[(10, true)], 10));
    assert!(!owns_window_on_screen(&[(10, false)], 10));
    assert!(!owns_window_on_screen(&[(20, true)], 10));
    assert!(!owns_window_on_screen(&[], 10));
}

#[test]
fn the_runs_of_two_checkouts_must_log_the_first_runs_size() {
    let run = |size: Option<&str>| json!({"valid": true, "problems": [], "content_size": size});
    let mut runs = vec![
        run(Some("1480x916")),
        run(Some("1480x916")),
        run(Some("1480x930")),
        run(None),
    ];
    check_sizes(&mut runs);
    let valid: Vec<bool> = runs.iter().map(|run| run["valid"] == true).collect();
    assert_eq!(valid, vec![true, true, false, false]);
    assert_eq!(runs[2]["problems"].as_array().map(Vec::len), Some(1));
}

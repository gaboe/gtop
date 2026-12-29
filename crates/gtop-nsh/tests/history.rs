//! The history view proved headless: a store seeded through gtop_model's recorder,
//! the app mounted on the fixture source. LIVE shows its placeholder; a span shows
//! the metric tabs, the moment panel and the history grid; a tab changes the mark;
//! a sort by the title reorders the rows.
//!
//! What no headless run shows: how the tape looks, a press on a tape column (no
//! pointer position in the harness here), and a drag of a column's edge. Those are
//! the windowed measurement's step.

use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard, atomic::Ordering},
    time::{Duration, Instant},
};

use gtop_model::{format, history::History, test_data};
use gtop_nsh::{AppConfig, Probe, Source, theme::ARCHIVO_LABELS};
use nsh_core::{Bounds, Point, Points, Size, prelude::*};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

/// The config the next \`Shell\` mounts; one test at a time owns it.
static CONFIG: Mutex<Option<AppConfig>> = Mutex::new(None);
static ONE_APP: Mutex<()> = Mutex::new(());
/// Time between two samples.
const INTERVAL: Duration = Duration::from_millis(200);

#[component]
fn Shell() -> impl IntoElement {
    let config = CONFIG.lock().unwrap().clone().expect("a config to mount");
    gtop_nsh::screen(config)
}

/// The store the next `HeldShell` mounted, so a test can hold its lock and stall the reads.
static HELD: Mutex<Option<Arc<Mutex<History>>>> = Mutex::new(None);

#[component]
fn HeldShell() -> impl IntoElement {
    let config = CONFIG.lock().unwrap().clone().expect("a config to mount");
    let (model, events, settings_events) = gtop_nsh::AppModel::new(&config);
    gtop_nsh::refresh::start(&config, &model, events);
    gtop_nsh::refresh::start_settings_writer(config.support_dir.clone(), settings_events, &model);
    *HELD.lock().unwrap() = Some(model.history.clone());
    gtop_nsh::screen_with(&model, config)
}

fn launch(support_dir: &Path) -> (Headless, Arc<Probe>, MutexGuard<'static, ()>) {
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: test_data::snapshot,
        },
        support_dir: support_dir.to_path_buf(),
        interval: INTERVAL,
        probe: Default::default(),
    };
    let probe = config.probe.clone();
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    *CONFIG.lock().unwrap() = Some(config);
    let engine = EngineConfig {
        viewport: Size::new(px(1480.0), px(930.0)),
        ..EngineConfig::new(windowed_root::<Shell>())
    };
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    (app, probe, guard)
}

fn launch_held(support_dir: &Path) -> (Headless, Arc<Probe>, MutexGuard<'static, ()>) {
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: test_data::snapshot,
        },
        support_dir: support_dir.to_path_buf(),
        interval: INTERVAL,
        probe: Default::default(),
    };
    let probe = config.probe.clone();
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    *CONFIG.lock().unwrap() = Some(config);
    let engine = EngineConfig {
        viewport: Size::new(px(1480.0), px(930.0)),
        ..EngineConfig::new(windowed_root::<HeldShell>())
    };
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    (app, probe, guard)
}

/// Writes ten minutes of test snapshots into the history store of \`dir\`, the
/// way the app records them: a sample every 3 seconds, then saved.
fn seed(dir: &Path) {
    let now = format::now() as u64;
    let snapshot = test_data::snapshot();
    let mut history =
        History::open(&dir.join("history.sqlite"), &dir.join("history.json"), now).unwrap();
    let start = now as f64 - 600.0;
    for sample in 0..200 {
        history
            .record(&snapshot, start + sample as f64 * 3.0, 3.0)
            .unwrap();
    }
    history.persist(now).unwrap();
}

/// Lets the app run in real time until \`done\` holds or 30 seconds pass.
fn run_until(app: &mut Headless, what: &str, done: impl Fn(&Headless) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done(app) {
        assert!(Instant::now() < deadline, "{what} never happened");
        app.wait(Duration::from_millis(50)).unwrap();
    }
}

fn has_text(app: &Headless, text: &str) -> bool {
    app.screen().texts().contains(&text)
}

/// The position of each name in the texts, in screen order.
fn order_of(app: &Headless, names: &[&str]) -> Vec<usize> {
    let texts = app.screen().texts();
    names
        .iter()
        .map(|name| {
            texts
                .iter()
                .position(|shown| *shown == *name)
                .unwrap_or_else(|| panic!("{name} is not on screen: {texts:?}"))
        })
        .collect()
}

fn tracked(text: &str) -> String {
    format::tracked(text)
}

#[test]
fn live_shows_no_history_until_a_span_is_chosen() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch(dir.path());
    assert!(
        app.screen()
            .accessibility(Some("role:grid"))
            .unwrap()
            .is_none(),
        "LIVE shows the placeholder, not the history grid"
    );
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    run_until(&mut app, "the history grid", |app| {
        app.screen()
            .accessibility(Some("role:grid"))
            .unwrap()
            .is_some()
    });
    app.press(&format!("text:{}", tracked("LIVE"))).unwrap();
    run_until(&mut app, "the grid leaves with LIVE", |app| {
        app.screen()
            .accessibility(Some("role:grid"))
            .unwrap()
            .is_none()
    });
}

#[test]
fn a_span_lists_the_recorded_processes_and_their_moment() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch(dir.path());
    app.press(&format!("text:{}", tracked("8 H"))).unwrap();
    run_until(&mut app, "the recorded rustc row", |app| {
        has_text(app, "rustc")
    });
    for name in ["cargo", "quiet"] {
        assert!(has_text(&app, name), "{name} is in the table");
    }
    run_until(&mut app, "the moment panel", |app| {
        has_text(app, &tracked("RECORDED"))
            || app
                .screen()
                .texts()
                .iter()
                .any(|shown| shown.contains(&tracked("RECORDED")))
    });
}

#[test]
fn a_metric_tab_marks_the_metric_it_shows() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch(dir.path());
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    app.wait_for(&format!("text:{}", tracked("■ CPU"))).unwrap();
    app.press(&format!("text:{}", tracked("□ MEMORY"))).unwrap();
    app.wait_for(&format!("text:{}", tracked("■ MEMORY")))
        .unwrap();
    app.wait_for(&format!("text:{}", tracked("□ CPU"))).unwrap();
}

#[test]
fn a_sort_by_the_process_title_orders_the_rows_by_name() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch(dir.path());
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    app.wait_for("text:rustc").unwrap();
    // The default sort is core time, largest first: rustc (the two processes)
    // before cargo and quiet.
    let by_core = order_of(&app, &["rustc", "cargo", "quiet"]);
    assert!(
        by_core[0] < by_core[1] && by_core[1] < by_core[2],
        "{by_core:?}"
    );
    app.press(&format!("text:{}", tracked("PROCESS"))).unwrap();
    app.press_key("enter").unwrap();
    run_until(&mut app, "the name sort", |app| {
        let order = order_of(app, &["cargo", "quiet", "rustc"]);
        order[0] < order[1] && order[1] < order[2]
    });
}

/// A point in the view the press targets, in points from its top left corner.
fn at(x: f32, y: f32) -> Point<Points> {
    Point::new(px(x), px(y))
}

/// The layout box of the view with `id`.
fn frame(app: &Headless, id: &str) -> Bounds<Points> {
    app.screen()
        .layout(&format!("id:{id}"))
        .unwrap()
        .unwrap_or_else(|| panic!("{id} is not on screen"))
        .bounds
}

/// The texts on screen with the tracking spaces removed.
fn plain(app: &Headless) -> Vec<String> {
    app.screen()
        .texts()
        .iter()
        .map(|shown| shown.replace('\u{200a}', ""))
        .collect()
}

#[test]
fn the_live_strip_is_the_last_hour_with_a_54_point_tape() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch(dir.path());
    run_until(&mut app, "the LAST HOUR strip", |app| {
        has_text(app, &tracked("LAST HOUR"))
    });
    assert!(
        has_text(&app, &tracked("V SWITCHES · 1 OPENS THE FULL HOUR")),
        "the strip names its switch: {:?}",
        app.screen().texts()
    );
    run_until(&mut app, "the strip's tape", |app| {
        app.screen().layout("id:live-tape").ok().flatten().is_some()
    });
    assert_eq!(frame(&app, "live-tape").size.height.0, 54.0);
}

/// The core minutes the LAST HOUR strip shows for its leaders, such as `1.0m`.
fn leader_minutes(app: &Headless) -> Vec<String> {
    let minutes = |text: &String| {
        text.strip_suffix('m')
            .is_some_and(|n| n.contains('.') && n.parse::<f64>().is_ok())
    };
    plain(app).into_iter().filter(minutes).collect()
}

/// Waits for two samples.
fn two_samples(app: &mut Headless, probe: &Probe) {
    let ticks = || probe.ticks.load(Ordering::Acquire);
    let seen = ticks();
    run_until(app, "two samples", |_| ticks() >= seen + 2);
    app.wait(Duration::from_millis(500)).unwrap();
}

/// Moves the clock to its next minute and waits for two samples in it.
fn settle_in_a_minute(app: &mut Headless, probe: &Probe) {
    format::skip_to_next_minute();
    two_samples(app, probe);
}

/// Reading an hour costs more than taking a sample, so the strip reads the store with
/// the first sample of a minute only. A read that failed is made again with the next
/// sample, not with the next minute.
#[test]
fn the_live_strip_reads_the_store_once_a_minute() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, probe, _one) = launch(dir.path());
    settle_in_a_minute(&mut app, &probe);
    let shown = leader_minutes(&app);
    assert!(!shown.is_empty(), "the strip shows the leaders of the hour");
    alter_store(
        dir.path(),
        "UPDATE process SET cpu_seconds = cpu_seconds * 100;",
    );
    two_samples(&mut app, &probe);
    assert_eq!(leader_minutes(&app), shown, "a sample read the store again");

    // No process table: the first read of the next minute fails.
    alter_store(dir.path(), "ALTER TABLE process RENAME TO held_aside;");
    settle_in_a_minute(&mut app, &probe);
    assert_eq!(leader_minutes(&app), shown, "the read did not fail");
    alter_store(dir.path(), "ALTER TABLE held_aside RENAME TO process;");
    two_samples(&mut app, &probe);
    assert_ne!(
        leader_minutes(&app),
        shown,
        "the failed read was not made again"
    );
}

fn span_core_times(app: &Headless) -> Vec<String> {
    app.screen()
        .match_texts("id:history-cell-core_time >> text:/./")
        .unwrap()
}

#[test]
fn a_span_reads_the_store_once_a_minute() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, probe, _one) = launch(dir.path());
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    settle_in_a_minute(&mut app, &probe);
    let shown = span_core_times(&app);
    assert!(!shown.is_empty(), "the table shows core time");
    alter_store(
        dir.path(),
        "UPDATE process SET cpu_seconds = cpu_seconds * 100;",
    );
    two_samples(&mut app, &probe);
    assert_eq!(
        span_core_times(&app),
        shown,
        "a sample read the store again"
    );

    settle_in_a_minute(&mut app, &probe);
    assert_ne!(
        span_core_times(&app),
        shown,
        "the next minute did not read the store"
    );
}

#[test]
fn a_span_picked_again_in_the_same_minute_is_read_again() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, probe, _one) = launch(dir.path());
    settle_in_a_minute(&mut app, &probe);
    let minute = format::now() as u64 / 60;
    let row = "id:history-table >> text:rustc >> nth=0";
    for span in ["1 H", "8 H", "1 H", "LIVE", "1 H"] {
        app.press(&format!("text:{}", tracked(span))).unwrap();
        run_until(&mut app, span, |app| {
            app.screen().count(row).unwrap() == usize::from(span != "LIVE")
        });
        assert_eq!(format::now() as u64 / 60, minute, "{span}");
    }
}

#[test]
fn a_read_of_the_live_strip_cut_short_by_a_span_is_made_again() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, probe, _one) = launch_held(dir.path());
    let store = HELD.lock().unwrap().clone().expect("the mounted store");
    let span = |app: &mut Headless, name: &str| {
        app.press(&format!("text:{}", tracked(name))).unwrap();
        app.wait(Duration::from_millis(100)).unwrap();
    };
    run_until(&mut app, "the leaders of the hour", |app| {
        !leader_minutes(app).is_empty()
    });
    let shown = leader_minutes(&app);
    // A new minute starts under 1 H, so LIVE has not read it.
    span(&mut app, "1 H");
    settle_in_a_minute(&mut app, &probe);
    alter_store(
        dir.path(),
        "UPDATE process SET cpu_seconds = cpu_seconds * 100;",
    );
    // The store is busy: the read LIVE starts cannot land before 1 H cuts it short.
    let busy = store.lock().unwrap();
    span(&mut app, "LIVE");
    span(&mut app, "1 H");
    drop(busy);
    span(&mut app, "LIVE");
    two_samples(&mut app, &probe);
    assert_ne!(
        leader_minutes(&app),
        shown,
        "the strip waits for the next minute"
    );
}

#[test]
fn a_press_on_the_live_tape_picks_a_moment_and_full_hour_opens_the_span() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch(dir.path());
    // The tape has no moment to pick before the hour is read.
    run_until(&mut app, "the hour on the live tape", |app| {
        !leader_minutes(app).is_empty()
    });
    app.press_at("id:live-tape", at(20.0, 20.0)).unwrap();
    app.wait_for(&format!("text:{}", tracked("Full hour · 1")))
        .unwrap();
    app.press("id:moment-full-hour").unwrap();
    app.wait_for(&format!(
        "text:{}",
        tracked("CPU · LAST 1 H · ONE COLUMN PER 1 MIN")
    ))
    .unwrap();
    assert!(
        app.screen()
            .layout("id:history-tape")
            .ok()
            .flatten()
            .is_some()
    );
}

#[test]
fn a_span_heads_its_tape_with_the_recorded_minutes_and_five_times() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch(dir.path());
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    app.wait_for(&format!(
        "text:{}",
        tracked("CPU · LAST 1 H · ONE COLUMN PER 1 MIN")
    ))
    .unwrap();
    run_until(&mut app, "the RECORDED line with minutes", |app| {
        plain(app).iter().any(|shown| {
            shown.starts_with("RECORDED ")
                && !shown.starts_with("RECORDED 0 ")
                && shown.ends_with(" OF 60 MIN")
        })
    });
    let recorded = plain(&app)
        .into_iter()
        .find(|shown| shown.starts_with("RECORDED "))
        .unwrap();
    let covered: usize = recorded
        .trim_start_matches("RECORDED ")
        .split(' ')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(covered > 0, "{recorded}");
    run_until(&mut app, "the five time labels", |app| {
        plain(app).iter().filter(|shown| is_clock(shown)).count() >= 5
    });
    let clocks: Vec<String> = plain(&app)
        .into_iter()
        .filter(|shown| is_clock(shown))
        .take(5)
        .collect();
    assert!(
        clocks.windows(2).all(|pair| pair[0] <= pair[1]) && clocks[0] < clocks[4],
        "the labels run forward in time: {clocks:?}"
    );
}

fn is_clock(shown: &str) -> bool {
    shown.len() == 5
        && shown.as_bytes()[2] == b':'
        && shown.bytes().filter(|b| b.is_ascii_digit()).count() == 4
}

#[test]
fn the_search_bar_sits_in_the_nav_row_beside_the_span_tabs() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch(dir.path());
    run_until(&mut app, "the search bar", |app| {
        app.screen()
            .layout("id:search-bar")
            .ok()
            .flatten()
            .is_some()
    });
    let spans = frame(&app, "view-24h");
    let bar = frame(&app, "search-bar");
    let (top, bottom) = (spans.origin.y.0, spans.origin.y.0 + spans.size.height.0);
    assert!(
        bar.origin.y.0 < bottom && top < bar.origin.y.0 + bar.size.height.0,
        "the search bar and the 24 H tab share a row: bar {bar:?}, tab {spans:?}"
    );
    assert!(
        bar.origin.x.0 > spans.origin.x.0 + spans.size.width.0,
        "the search bar sits to the right of the tabs"
    );
}

/// The name of the history row that is selected, if one is: the rows are the
/// grid's children, or the children of one of them.
fn selected_rows(app: &Headless) -> Vec<String> {
    let grid = app
        .screen()
        .accessibility(Some("role:grid"))
        .unwrap()
        .expect("the history grid");
    grid.children
        .iter()
        .flat_map(|child| std::iter::once(child).chain(child.children.iter()))
        .filter(|node| node.selected)
        .map(|node| node.name.clone())
        .collect()
}

#[test]
fn a_third_press_on_the_sorted_column_turns_its_order_as_gpui_does() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch(dir.path());
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    app.wait_for("text:rustc").unwrap();
    let ascending = |app: &Headless| {
        let order = order_of(app, &["quiet", "cargo", "rustc"]);
        order[0] < order[1] && order[1] < order[2]
    };
    let descending = |app: &Headless| {
        let order = order_of(app, &["rustc", "cargo", "quiet"]);
        order[0] < order[1] && order[1] < order[2]
    };
    // The default is core time, largest first. Each press on the column is a
    // GPUI click: it turns the direction, and a third press turns it back.
    assert!(descending(&app), "the default order");
    // A press on a title focuses it; Enter sorts by it, as in the process table.
    for (what, done) in [
        (
            "the ascending core time order",
            ascending as fn(&Headless) -> bool,
        ),
        ("the descending core time order", descending),
        ("the third press turns the order again", ascending),
    ] {
        app.press(&format!("text:{}", tracked("CORE TIME")))
            .unwrap();
        app.press_key("enter").unwrap();
        run_until(&mut app, what, done);
    }
}

#[test]
fn the_first_row_is_selected_until_a_press_picks_another() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch(dir.path());
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    app.wait_for("text:rustc").unwrap();
    // No row is picked yet, so the first row of the order is selected, as GPUI's.
    run_until(&mut app, "the first row selected", |app| {
        selected_rows(app).len() == 1
    });
    assert!(
        selected_rows(&app)[0].starts_with("rustc"),
        "{:?}",
        selected_rows(&app)
    );
    app.press("id:history-table >> text:cargo").unwrap();
    run_until(&mut app, "the pressed row selected", |app| {
        selected_rows(app)
            .first()
            .is_some_and(|name| name.starts_with("cargo"))
    });
    assert_eq!(selected_rows(&app).len(), 1);
}

#[test]
fn a_header_sort_keeps_the_row_that_was_first_before_it_selected() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch(dir.path());
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    app.wait_for("text:rustc").unwrap();
    // No row is picked yet, so the first row of the default order, rustc, shows selected.
    run_until(&mut app, "the first row selected", |app| {
        selected_rows(app).len() == 1
    });
    assert!(selected_rows(&app)[0].starts_with("rustc"));
    // Enter sorts by core time, which turns the order to quiet, cargo, rustc. As GPUI's
    // header click, the row that was first before the sort stays selected.
    app.press(&format!("text:{}", tracked("CORE TIME")))
        .unwrap();
    app.press_key("enter").unwrap();
    run_until(&mut app, "the ascending core time order", |app| {
        let order = order_of(app, &["quiet", "cargo", "rustc"]);
        order[0] < order[1] && order[1] < order[2]
    });
    assert_eq!(selected_rows(&app).len(), 1);
    assert!(
        selected_rows(&app)[0].starts_with("rustc"),
        "{:?}",
        selected_rows(&app)
    );
}

/// The WCAG contrast ratio of two `0xRRGGBB` colors.
fn contrast(a: u32, b: u32) -> f64 {
    let luminance = |c: u32| {
        let channel = |shift: u32| {
            let v = ((c >> shift) & 0xff) as f64 / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    };
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[test]
fn history_cells_are_readable_on_the_table_ground_and_stay_on_one_line() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch(dir.path());
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    app.wait_for("text:rustc").unwrap();
    let style = app.screen().span_style("text:rustc >> nth=0").unwrap();
    let ink = style.color.0 >> 8;
    // The colour is one of the palette's own: find the palette it comes from and
    // check it against that palette's table ground, not the ground itself.
    let palette = gtop_model::palette::presets()
        .into_iter()
        .map(|p| p.base.tokens())
        .find(|t| t.base.led == ink || t.ink_row == ink)
        .expect("a palette with this cell color");
    assert_ne!(ink, palette.table, "the cell text is the ground color");
    assert!(
        contrast(ink, palette.table) >= 3.0,
        "contrast {} of {ink:06x} on {:06x}",
        contrast(ink, palette.table),
        palette.table
    );
    // One line: a long name wraps otherwise. The row is 22 points high.
    let cell = app
        .screen()
        .layout("text:rustc >> nth=0")
        .unwrap()
        .expect("the rustc cell")
        .bounds;
    assert!(
        cell.size.height.0 <= 16.0,
        "the cell is {} points high",
        cell.size.height.0
    );
}

/// What the moment panel's heading says of its step, `None` while no panel shows.
fn moment_step(app: &Headless) -> Option<String> {
    plain(app).into_iter().find_map(|shown| {
        let (_, rest) = shown.split_once(" · ")?;
        let (step, _) = rest.split_once(" MIN · ")?;
        shown.ends_with("← → STEP").then(|| step.to_owned())
    })
}

fn rows_shown(app: &Headless) -> bool {
    app.screen()
        .count("id:history-table >> text:rustc")
        .unwrap_or(0)
        > 0
}

#[test]
fn a_new_span_shows_no_rows_of_the_old_one_until_its_own_read_lands() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch_held(dir.path());
    let store = HELD.lock().unwrap().clone().expect("the mounted store");
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    run_until(&mut app, "the 1 H rows", rows_shown);
    // The store is busy: the 24 H read cannot land yet.
    let busy = store.lock().unwrap();
    app.press(&format!("text:{}", tracked("24 H"))).unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    assert!(
        !rows_shown(&app),
        "the rows of the 1 H read stay under the 24 H span"
    );
    drop(busy);
    run_until(&mut app, "the 24 H rows", rows_shown);
}

#[test]
fn a_moment_picked_on_one_step_does_not_outlive_a_span_with_another_step() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch(dir.path());
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    run_until(&mut app, "the 1 minute moment", |app| {
        moment_step(app).as_deref() == Some("1")
    });
    app.press(&format!("text:{}", tracked("8 H"))).unwrap();
    run_until(&mut app, "the 5 minute moment", |app| {
        moment_step(app).as_deref() == Some("5")
    });
}

#[test]
fn a_press_on_a_history_row_closes_the_moment_panel_and_it_stays_closed() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, probe, _one) = launch(dir.path());
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    run_until(&mut app, "the moment panel", |app| {
        app.screen().count("id:moment-panel").unwrap_or(0) == 1
    });
    let row = "id:history-table >> text:rustc >> nth=0";
    run_until(&mut app, "the history rows", |app| {
        app.screen().count(row).unwrap_or(0) == 1
    });
    app.press(row).unwrap();
    run_until(&mut app, "the details", |app| {
        app.screen().count("id:details").unwrap_or(0) == 1
    });
    assert_eq!(
        app.screen().count("id:moment-panel").unwrap(),
        0,
        "the moment panel stays beside the details"
    );
    // The next minute reads the span again: it does not bring the panel back.
    settle_in_a_minute(&mut app, &probe);
    assert_eq!(app.screen().count("id:moment-panel").unwrap(), 0);
}

/// Runs `script` on the store of `dir` from another connection (the app keeps its own).
fn alter_store(dir: &Path, script: &str) {
    let status = std::process::Command::new("sqlite3")
        .args(["-cmd", ".timeout 5000"])
        .arg(dir.join("history.sqlite"))
        .arg(script)
        .status()
        .expect("the sqlite3 tool");
    assert!(status.success(), "{script}");
}

#[test]
fn a_moment_the_user_closed_stays_closed_after_a_failed_read() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, probe, _one) = launch(dir.path());
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    run_until(&mut app, "the moment panel", |app| {
        app.screen().count("id:moment-panel").unwrap_or(0) == 1
    });
    app.press("id:close-moment").unwrap();
    run_until(&mut app, "the moment panel to close", |app| {
        app.screen().count("id:moment-panel").unwrap_or(0) == 0
    });
    let failed = |app: &Headless| {
        app.screen()
            .texts()
            .iter()
            .any(|text| text.starts_with("History could not be read"))
    };
    // A read fails, then the next one works: the span is the same, so the newest
    // moment is not picked again.
    alter_store(dir.path(), "ALTER TABLE process RENAME TO held_aside;");
    settle_in_a_minute(&mut app, &probe);
    run_until(&mut app, "the failed read", failed);
    alter_store(dir.path(), "ALTER TABLE held_aside RENAME TO process;");
    run_until(&mut app, "the read to work again", |app| !failed(app));
    app.wait(Duration::from_millis(500)).unwrap();
    assert_eq!(
        app.screen().count("id:moment-panel").unwrap(),
        0,
        "the closed moment did not come back"
    );
}

#[test]
fn the_history_titles_are_the_live_header_face() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch(dir.path());
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    app.wait_for("text:rustc").unwrap();
    for title in ["PROCESS", "CORE TIME", "PEAK CPU", "PEAK MEMORY"] {
        let style = app
            .screen()
            .span_style(&format!("text:{} >> nth=0", tracked(title)))
            .unwrap_or_else(|error| panic!("{title}: {error}"));
        assert_eq!(
            style.font_family.map(|f| f.name().to_string()).as_deref(),
            Some(ARCHIVO_LABELS),
            "{title}"
        );
        assert_eq!(style.font_size.0, 10.0, "{title}");
        assert_eq!(style.font_weight, 700, "{title}");
    }
    // The sorted column (core time, largest first) is lit; the others are dim.
    let color = |title: &str| {
        app.screen()
            .span_style(&format!("text:{} >> nth=0", tracked(title)))
            .unwrap()
            .color
    };
    assert_ne!(color("CORE TIME"), color("PROCESS"));
    assert_eq!(color("PROCESS"), color("PEAK CPU"));
}

#[test]
fn the_numbers_of_the_history_table_end_just_before_the_next_column() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch(dir.path());
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    app.wait_for("text:rustc").unwrap();
    run_until(&mut app, "the core time cells", |app| {
        app.screen()
            .layout("id:history-cell-core_time >> nth=0")
            .ok()
            .flatten()
            .is_some()
    });
    let cell = app
        .screen()
        .layout("id:history-cell-core_time >> nth=0")
        .unwrap()
        .unwrap()
        .bounds;
    let number = app
        .screen()
        .layout("id:history-cell-core_time >> text:/./ >> nth=0")
        .unwrap()
        .expect("the number in the cell")
        .bounds;
    assert!(
        number.size.width.0 < cell.size.width.0 - 20.0,
        "the number fills its cell"
    );
    let gap = (cell.origin.x.0 + cell.size.width.0) - (number.origin.x.0 + number.size.width.0);
    assert!(
        (gap - 8.0).abs() <= 1.0,
        "the number ends {gap} points from the cell's right edge"
    );
}

#[test]
fn the_moment_panel_names_its_io_readings_in_capitals_and_wraps_its_hint_at_spaces() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch(dir.path());
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    run_until(&mut app, "the SSD readings", |app| {
        has_text(app, &tracked("SSD READ")) && has_text(app, &tracked("SSD WRITE"))
    });
    assert!(!has_text(&app, &tracked("SSD read")));
    // The hint is tracked with a word joiner after each hair space, so a line
    // breaks only at its real spaces.
    let hint = gtop_nsh::vfd::unbreakable(&tracked(
        "CLICK A RUNNING PROCESS TO OPEN IT. EXITED PROCESSES KEEP ONLY THEIR HISTORY.",
    ));
    run_until(&mut app, "the hint", |app| has_text(app, &hint));
    let shown = hint.chars().collect::<Vec<_>>();
    for (at, c) in shown.iter().enumerate() {
        if *c == '\u{200a}' {
            assert_eq!(
                shown.get(at + 1),
                Some(&'\u{2060}'),
                "a break opens at {at}"
            );
        }
    }
}

#[test]
fn the_live_strip_follows_a_palette_switch() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut app, _probe, _one) = launch(dir.path());
    run_until(&mut app, "the LAST HOUR strip", |app| {
        app.screen()
            .layout("id:live-strip")
            .ok()
            .flatten()
            .is_some()
    });
    let ground = |app: &Headless| {
        app.screen()
            .view_style("id:live-strip")
            .unwrap()
            .expect("the strip")
            .background_color
    };
    let before = ground(&app);
    app.press_key("t").unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    assert_ne!(
        ground(&app),
        before,
        "the strip kept the old palette's ground"
    );
}

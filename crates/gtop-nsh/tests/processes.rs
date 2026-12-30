//! The process table run headless: 200 fixture processes, rows of two heights
//! in one list, sort by a header press, search by typing, selection, and a
//! column width changed by a drag (saved) and reset by a double press.
//!
//! What no headless run shows: how the rows look, and how AppKit scrolls them.
//! The window is the user's check.

mod common;

use gtop_model::palette::{CpuScale, MemoryMetric};
use std::{
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use gtop_core::Snapshot;
use gtop_model::{
    format::tracked,
    model::{ProcessColumn, ProcessKey, Search, bytes, process_order},
    process_rows::TOP_ROWS,
    test_data,
};
use gtop_nsh::{
    AppConfig, AppModel, Probe, Source,
    processes::{self, NO_MATCH, PRIORITY_HEIGHT, ROW_HEIGHT, SEARCH_PLACEHOLDER},
};
use nsh_core::{
    Point, Points, Size,
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_engine::EngineConfig;
use nsh_testing::{DragOptions, Headless, Screen, windowed_root};

const PROCESSES: u32 = 200;

/// The tick the fixture is on: each sample changes every CPU value, so the
/// order of the rows changes under a table that is on screen.
static TICK: AtomicU32 = AtomicU32::new(0);

fn cpu(pid: u32, tick: u32) -> f32 {
    ((pid * 37 + tick * 11) % 97) as f32 + pid as f32 / 1000.0
}

fn big_snapshot_at(tick: u32) -> Snapshot {
    let mut snapshot = test_data::snapshot();
    *Arc::make_mut(&mut snapshot.processes) = (1..=PROCESSES)
        .map(|pid| test_data::process(pid, &format!("proc{pid:03}"), cpu(pid, tick)))
        .collect();
    snapshot
}

fn blinking_snapshot() -> Snapshot {
    let mut snapshot = big_snapshot_at(0);
    Arc::make_mut(&mut snapshot.processes)[0].cpu_usage = 450.0;
    snapshot
}

fn changing_snapshot() -> Snapshot {
    big_snapshot_at(TICK.fetch_add(1, Ordering::SeqCst))
}

fn still_snapshot() -> Snapshot {
    big_snapshot_at(0)
}

/// The program name that is wider than any COMMAND cell.
const LONG_PROGRAM: &str = "a-program-with-a-name-so-long-that-no-command-column-of-the-table-can-hold-it-whole-not-even-the-widest-one";

/// proc001 runs a program with a very long name and the most CPU of all.
fn long_program_snapshot() -> Snapshot {
    let mut snapshot = big_snapshot_at(0);
    let process = &mut Arc::make_mut(&mut snapshot.processes)[0];
    process.cpu_usage = 99.5;
    process.argv = vec![format!("/usr/bin/{LONG_PROGRAM}"), "--serve".into()];
    process.command = process.argv.join(" ");
    snapshot
}

/// A folder that is wider than any COMMAND cell.
const LONG_FOLDER: &str = "a-folder-with-a-name-so-long-that-no-command-column-of-the-table-can-hold-it-whole-not-even-the-widest-one";

/// The two busiest processes have COMMAND cells that are cut: proc001 in its
/// program's name, proc002 in its folder.
fn cut_commands_snapshot() -> Snapshot {
    let mut snapshot = long_program_snapshot();
    let process = &mut Arc::make_mut(&mut snapshot.processes)[1];
    process.cpu_usage = 99.4;
    process.argv = vec![format!("/opt/{LONG_FOLDER}/tool"), "--serve".into()];
    process.command = process.argv.join(" ");
    snapshot
}

/// The physical footprint of proc007, which no other process has.
const FOOTPRINT: u64 = 123_456_789;

fn footprint_snapshot() -> Snapshot {
    let mut snapshot = big_snapshot_at(0);
    let processes = Arc::make_mut(&mut snapshot.processes);
    processes
        .iter_mut()
        .find(|process| process.pid == 7)
        .unwrap()
        .memory_footprint = Some(FOOTPRINT);
    snapshot
}

/// The config of the next mount; one test at a time owns it.
static CONFIG: Mutex<Option<AppConfig>> = Mutex::new(None);
static ONE_APP: Mutex<()> = Mutex::new(());
/// What the harness table publishes: the selection and the process widths.
static SELECTED: Mutex<Option<ProcessKey>> = Mutex::new(None);

/// The table alone, with a model of its own: a test reads the selection the
/// table publishes.
#[component]
fn Table() -> impl IntoElement {
    let config = CONFIG.lock().unwrap().clone().expect("a config to mount");
    let (model, _wake, _settings) = AppModel::new(&config);
    let Source::Fixture { snapshot } = config.source else {
        unreachable!("the table harness runs on a fixture");
    };
    model.snapshot.set(Some(Arc::new(snapshot())));
    effect(move || *SELECTED.lock().unwrap() = model.selected.get());
    view()
        .w(px(1100.0))
        .h(px(700.0))
        .flex_col()
        .child(processes::processes(&model))
}

fn config(dir: &Path, snapshot: fn() -> Snapshot, interval: Duration) -> AppConfig {
    AppConfig {
        source: Source::Fixture { snapshot },
        support_dir: dir.to_path_buf(),
        interval,
        probe: Default::default(),
    }
}

/// Starts what `engine` makes of the config, once this test owns the fixtures.
fn start(
    config: AppConfig,
    engine: impl FnOnce(AppConfig, Size<Points>) -> EngineConfig,
    viewport: Size<Points>,
) -> (Headless, Arc<Probe>, MutexGuard<'static, ()>) {
    let probe = config.probe.clone();
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    *CONFIG.lock().unwrap() = Some(config.clone());
    let engine = engine(config, viewport);
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    (app, probe, guard)
}

fn launch(
    dir: &Path,
    snapshot: fn() -> Snapshot,
    interval: Duration,
) -> (Headless, Arc<Probe>, MutexGuard<'static, ()>) {
    start(
        config(dir, snapshot, interval),
        |config, viewport| common::engine(common::app_with(config, |_| None), viewport),
        Size::new(px(1480.0), px(930.0)),
    )
}

fn launch_table(dir: &Path) -> (Headless, MutexGuard<'static, ()>) {
    launch_table_of(dir, still_snapshot)
}

fn launch_table_of(dir: &Path, snapshot: fn() -> Snapshot) -> (Headless, MutexGuard<'static, ()>) {
    let (app, _, guard) = start(
        config(dir, snapshot, Duration::from_secs(60)),
        |_, viewport| EngineConfig {
            viewport,
            ..EngineConfig::new(windowed_root::<Table>())
        },
        Size::new(px(1100.0), px(700.0)),
    );
    (app, guard)
}

fn ticks(probe: &Probe) -> u64 {
    probe.ticks.load(Ordering::Acquire)
}

/// Runs the app in real time until `done` holds.
fn run_until(app: &mut Headless, what: &str, done: impl Fn(&Headless) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done(app) {
        assert!(Instant::now() < deadline, "{what} never happened");
        app.wait(Duration::from_millis(50)).unwrap();
    }
}

/// A row on screen: its process name, top and height.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    name: String,
    y: f32,
    height: f32,
}

fn rows(screen: &Screen) -> Vec<Row> {
    // A name shows once in a row: the COMMAND cell leaves out the program that the
    // PROCESS cell shows.
    let mut names: Vec<&str> = screen
        .texts()
        .into_iter()
        .filter(|text| text.len() == 7 && text.starts_with("proc"))
        .collect();
    names.sort_unstable();
    let mut found: Vec<Row> = names
        .into_iter()
        .map(|name| {
            let row = screen
                .layout(&format!("label:/^{name} PID /"))
                .unwrap()
                .unwrap_or_else(|| panic!("no row for {name}"));
            Row {
                name: name.to_owned(),
                y: row.bounds.origin.y.0,
                height: row.bounds.size.height.0,
            }
        })
        .collect();
    found.sort_by(|a, b| a.y.total_cmp(&b.y));
    found
}

fn names(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|r| r.name.as_str()).collect()
}

/// The names of the fixture at `tick`, as the table orders them by CPU.
fn expected_names(tick: u32) -> Vec<String> {
    let snapshot = big_snapshot_at(tick);
    process_order(
        &snapshot.processes,
        &Search::default(),
        ProcessColumn::Cpu,
        true,
        MemoryMetric::Resident,
    )
    .into_iter()
    .map(|i| snapshot.processes[i].name.clone())
    .collect()
}

fn width(screen: &Screen, id: &str) -> f32 {
    screen
        .layout(&format!("id:{id}"))
        .unwrap()
        .expect(id)
        .bounds
        .size
        .width
        .0
}

#[test]
fn the_first_ten_rows_are_30_points_and_the_rest_22_also_while_the_rows_scroll() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _guard) = launch_table(&home.path().join("gtop-nsh"));
    let at_top = rows(app.screen());
    assert!(
        at_top.len() > TOP_ROWS && at_top.len() < PROCESSES as usize,
        "virtualized: {}",
        at_top.len()
    );
    let expected = expected_names(0);
    assert_eq!(
        names(&at_top)[..12],
        expected[..12],
        "the rows are in CPU order"
    );
    for (i, row) in at_top.iter().enumerate() {
        let want = if i < TOP_ROWS {
            PRIORITY_HEIGHT
        } else {
            ROW_HEIGHT
        };
        assert_eq!(row.height, want, "row {i} {row:?}");
        if i > 0 {
            // Rows follow each other with no gap, the rule line included.
            assert_eq!(row.y, at_top[i - 1].y + at_top[i - 1].height, "row {i}");
        }
    }

    // Scrolled past the first ten rows, every row on screen is a 22 point row.
    app.scroll("id:process-rows", px(900.0)).unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    let scrolled = rows(app.screen());
    let list = app
        .screen()
        .layout("id:process-rows")
        .unwrap()
        .unwrap()
        .bounds;
    let index = |row: &Row| expected.iter().position(|n| *n == row.name).unwrap();
    // The list keeps rows above and below the viewport; each has the height
    // of its own tier, and the rows in view are all below the first ten.
    for row in &scrolled {
        let want = if index(row) < TOP_ROWS {
            PRIORITY_HEIGHT
        } else {
            ROW_HEIGHT
        };
        assert_eq!(row.height, want, "{row:?} is row {}", index(row));
    }
    let in_view: Vec<_> = scrolled.iter().filter(|r| r.y >= list.origin.y.0).collect();
    assert!(!in_view.is_empty());
    assert!(
        in_view.iter().all(|r| index(r) >= TOP_ROWS),
        "rows in view: {:?}",
        in_view.iter().map(|r| (index(r), r.y)).collect::<Vec<_>>()
    );

    // Back at the top the two tiers return.
    app.scroll("id:process-rows", px(-5000.0)).unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    let back = rows(app.screen());
    assert_eq!(names(&back)[..TOP_ROWS], expected[..TOP_ROWS]);
    assert!(
        back.iter()
            .take(TOP_ROWS)
            .all(|r| r.height == PRIORITY_HEIGHT)
    );
    assert!(back.iter().skip(TOP_ROWS).all(|r| r.height == ROW_HEIGHT));
}

#[test]
fn a_cell_text_has_a_box_fixed_by_its_column_and_its_row() {
    let home = tempfile::tempdir().unwrap();
    let (app, _guard) = launch_table(&home.path().join("gtop-nsh"));
    let rows = rows(app.screen());
    let name_column = width(app.screen(), "header-name");
    // A priority row and a plain one: the text is the column less its padding
    // wide, and as high as the row's content (the row less its border).
    for (index, height) in [(0, PRIORITY_HEIGHT), (TOP_ROWS + 1, ROW_HEIGHT)] {
        let text = app
            .screen()
            .layout(&format!("text:{} >> nth=0", rows[index].name))
            .unwrap()
            .unwrap_or_else(|| panic!("the name of row {index}"));
        assert_eq!(text.bounds.size.width.0, name_column - 20.0, "row {index}");
        assert_eq!(text.bounds.size.height.0, height - 1.0, "row {index}");
    }
}

#[test]
fn a_program_name_wider_than_its_cell_is_cut_inside_the_cell() {
    let home = tempfile::tempdir().unwrap();
    let (app, _guard) = launch_table_of(&home.path().join("gtop-nsh"), long_program_snapshot);
    let cell = width(app.screen(), "header-command");
    let program = app
        .screen()
        .layout("text:/^a-program-with/")
        .unwrap()
        .unwrap_or_else(|| {
            panic!(
                "the program of the first row; on screen: {:?}",
                app.screen().texts()
            )
        });
    assert!(
        program.bounds.size.width.0 <= cell - 20.0,
        "the program is {} wide in a cell {} wide",
        program.bounds.size.width.0,
        cell - 20.0
    );
}

#[test]
fn rows_keep_their_heights_while_the_data_changes_under_them() {
    let home = tempfile::tempdir().unwrap();
    TICK.store(0, Ordering::SeqCst);
    let (mut app, probe, _guard) = launch(
        &home.path().join("gtop-nsh"),
        changing_snapshot,
        Duration::from_millis(300),
    );
    run_until(&mut app, "the first sample", |_| ticks(&probe) >= 1);
    app.wait(Duration::from_millis(100)).unwrap();
    let mut seen = Vec::new();
    for round in 0..3 {
        let before = ticks(&probe);
        run_until(&mut app, "the next sample", |_| ticks(&probe) > before);
        app.wait(Duration::from_millis(100)).unwrap();
        let rows = rows(app.screen());
        assert!(rows.len() > TOP_ROWS, "round {round}");
        for (i, row) in rows.iter().enumerate() {
            let want = if i < TOP_ROWS {
                PRIORITY_HEIGHT
            } else {
                ROW_HEIGHT
            };
            assert_eq!(row.height, want, "round {round} row {i} {row:?}");
        }
        seen.push(names(&rows)[..TOP_ROWS].join(","));
    }
    seen.dedup();
    assert!(
        seen.len() > 1,
        "the order of the rows never changed: {seen:?}"
    );
}

#[test]
fn a_press_on_the_cpu_title_sorts_and_a_press_on_the_name_title_sorts_by_name() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _guard) = launch_table(&home.path().join("gtop-nsh"));
    let expected = expected_names(0);
    assert_eq!(rows(app.screen())[0].name, expected[0]);
    // CPU is the sorted column already: the press flips the direction.
    app.press("id:header-cpu").unwrap();
    app.wait(Duration::from_millis(100)).unwrap();
    assert_eq!(rows(app.screen())[0].name, *expected.last().unwrap());
    // Name starts ascending.
    app.press("id:header-name").unwrap();
    app.wait(Duration::from_millis(100)).unwrap();
    assert_eq!(
        names(&rows(app.screen()))[..3],
        ["proc001", "proc002", "proc003"]
    );
    app.press("id:header-name").unwrap();
    app.wait(Duration::from_millis(100)).unwrap();
    assert_eq!(rows(app.screen())[0].name, "proc200");
}

#[test]
fn typing_in_the_search_filters_the_rows_and_clearing_it_brings_them_back() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _guard) = launch_table(&home.path().join("gtop-nsh"));
    assert_eq!(
        app.screen()
            .count(&format!("text:{SEARCH_PLACEHOLDER}"))
            .unwrap(),
        1,
        "the empty search shows its placeholder"
    );
    app.type_text("id:search", "proc01").unwrap();
    app.wait(Duration::from_millis(100)).unwrap();
    let mut found: Vec<String> = rows(app.screen()).into_iter().map(|r| r.name).collect();
    found.sort();
    let want: Vec<String> = (10..20).map(|n| format!("proc0{n}")).collect();
    assert_eq!(found, want);

    app.clear("id:search").unwrap();
    app.type_text("id:search", "zzz-nothing").unwrap();
    app.wait(Duration::from_millis(100)).unwrap();
    assert!(rows(app.screen()).is_empty());
    assert!(app.screen().shows(NO_MATCH));

    app.press("id:search-clear").unwrap();
    app.wait(Duration::from_millis(100)).unwrap();
    assert!(rows(app.screen()).len() > TOP_ROWS);
    assert!(!app.screen().shows(NO_MATCH));
}

/// The sample whose CPU value the row of `pid` shows, when the table shows that row.
fn sample_shown(app: &Headless, pid: u32) -> Option<u32> {
    let last = TICK.load(Ordering::SeqCst);
    (last.saturating_sub(90)..last).rev().find(|&tick| {
        let snapshot = big_snapshot_at(tick);
        let process = snapshot.processes.iter().find(|p| p.pid == pid).unwrap();
        let label = processes::RowData::new(
            0,
            process,
            snapshot.stats.cpu_usage.len(),
            CpuScale::default(),
            MemoryMetric::Resident,
            None,
        )
        .label;
        app.screen().count(&format!("label:{label}")).unwrap_or(0) == 1
    })
}

/// The row of `pid` shows a newer sample within a few samples.
fn assert_follows_the_samples(app: &mut Headless, probe: &Probe, pid: u32) {
    run_until(app, "the row", |app| sample_shown(app, pid).is_some());
    let (first, seen) = (sample_shown(app, pid).unwrap(), ticks(probe));
    run_until(app, "three samples", |_| ticks(probe) >= seen + 3);
    run_until(app, "the row at a newer sample", |app| {
        sample_shown(app, pid).is_some_and(|tick| tick >= first + 2)
    });
}

/// The rows out of view keep what they showed last. A search that leaves a few rows of
/// a list that was scrolled far down brings those rows in view: they follow the samples.
#[test]
fn the_rows_a_search_leaves_follow_the_samples_after_a_scroll() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(
        &home.path().join("gtop-nsh"),
        changing_snapshot,
        Duration::from_millis(500),
    );
    run_until(&mut app, "the first rows", |app| {
        app.screen().count("label:/^proc[0-9]+ PID /").unwrap_or(0) > TOP_ROWS
    });
    app.scroll("id:process-rows", px(2000.0)).unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    app.type_text("id:search", "proc01").unwrap();
    assert_follows_the_samples(&mut app, &probe, 15);
}

/// A history span takes the list away and LIVE makes a new one at its top: its rows
/// follow the samples wherever the old list was scrolled to.
#[test]
fn the_rows_follow_the_samples_after_a_scroll_and_a_history_span() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(
        &home.path().join("gtop-nsh"),
        changing_snapshot,
        Duration::from_millis(500),
    );
    run_until(&mut app, "the first rows", |app| {
        app.screen().count("label:/^proc[0-9]+ PID /").unwrap_or(0) > TOP_ROWS
    });
    app.scroll("id:process-rows", px(2000.0)).unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    run_until(&mut app, "the history", |app| {
        app.screen().count("id:process-rows").unwrap_or(1) == 0
    });
    app.press(&format!("text:{}", tracked("LIVE"))).unwrap();
    run_until(&mut app, "the live table", |app| {
        app.screen().count("id:process-rows").unwrap_or(0) == 1
    });
    // The rows at the top change with every sample: each is one of the newest.
    let seen = ticks(&probe);
    run_until(&mut app, "three samples", |_| ticks(&probe) >= seen + 3);
    run_until(&mut app, "the top rows at the newest sample", |app| {
        let newest = TICK.load(Ordering::SeqCst) - 1;
        expected_names(newest).iter().take(TOP_ROWS).all(|name| {
            let pid = name[4..].parse().unwrap();
            sample_shown(app, pid) == Some(newest)
        })
    });
}

#[test]
fn a_press_on_a_row_selects_its_process_and_filtering_it_away_clears_the_selection() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _guard) = launch_table(&home.path().join("gtop-nsh"));
    let name = rows(app.screen())[2].name.clone();
    let pid: u32 = name.trim_start_matches("proc").parse().unwrap();
    let row = format!("label:/^{name} PID /");
    assert_eq!(*SELECTED.lock().unwrap(), None);
    app.press(&row).unwrap();
    app.wait(Duration::from_millis(100)).unwrap();
    let key = SELECTED.lock().unwrap().expect("a selection");
    assert_eq!(key.pid, pid);
    assert!(app.screen().selected(&row).unwrap());

    // A search that still matches it keeps it; one that does not clears it.
    app.type_text("id:search", &name).unwrap();
    app.wait(Duration::from_millis(100)).unwrap();
    assert_eq!(SELECTED.lock().unwrap().map(|k| k.pid), Some(pid));
    app.clear("id:search").unwrap();
    app.type_text("id:search", "zzz-nothing").unwrap();
    app.wait(Duration::from_millis(100)).unwrap();
    assert_eq!(*SELECTED.lock().unwrap(), None);
}

/// The two renders list the same rows in the same places. The window may hold
/// one row more or less at its far end after a relayout: the counts differ by at
/// most one, and the rows both hold are the same.
fn assert_same_order(after: &[Row], before: &[Row], message: &str) {
    assert!(
        (before.len() as isize - after.len() as isize).abs() <= 1,
        "{message}: {} rows before, {} after",
        before.len(),
        after.len()
    );
    let held = after.len().min(before.len());
    assert!(
        held > TOP_ROWS,
        "{message}: {held} rows are left to compare"
    );
    assert_eq!(after[..held], before[..held], "{message}");
}

#[test]
fn a_drag_on_the_name_edge_changes_the_width_and_a_double_press_resets_it() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("gtop-nsh");
    let (mut app, _probe, _guard) = launch(&dir, still_snapshot, Duration::from_secs(60));
    app.wait(Duration::from_millis(200)).unwrap();
    let start = width(app.screen(), "header-name");
    let order = rows(app.screen());

    // The band is the view the pointer lands on: its own role names it.
    app.drag(
        "id:resize-name >> role:splitter",
        Point::new(px(-40.0), px(0.0)),
        DragOptions::default(),
    )
    .unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    assert_eq!(width(app.screen(), "header-name"), start - 40.0);
    // The drag sorted nothing and selected nothing.
    assert_same_order(&rows(app.screen()), &order, "the drag does not sort");

    // The width is in palette.json once the settings writer ran.
    let saved = dir.join("palette.json");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let text = std::fs::read_to_string(&saved).unwrap_or_default();
        if text.contains("\"name\"") {
            assert!(text.contains(&format!("{}", start - 40.0)), "{text}");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "palette.json has no width: {text}"
        );
        app.wait(Duration::from_millis(100)).unwrap();
    }

    // Two presses on the edge, with no move between: the handle takes them as
    // grabs, so the title's own press (the sort) never fires.
    let band = "id:resize-name >> role:splitter";
    let grab = |app: &mut Headless| {
        app.drag(band, Point::new(px(0.0), px(0.0)), DragOptions::default())
            .unwrap();
    };
    // On a loaded Mac two grabs can lie further apart than a double press may: then a
    // new pair is made. The first pair that is fast enough must reset the width.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let first = Instant::now();
        grab(&mut app);
        assert_eq!(
            width(app.screen(), "header-name"),
            start - 40.0,
            "one grab changes nothing"
        );
        grab(&mut app);
        let fast = first.elapsed() < Duration::from_millis(450);
        app.wait(Duration::from_millis(200)).unwrap();
        if fast || width(app.screen(), "header-name") == start {
            break;
        }
        assert!(Instant::now() < deadline, "no two grabs were fast enough");
        // The next grab is a first one again.
        app.wait(Duration::from_millis(600)).unwrap();
    }
    assert_eq!(width(app.screen(), "header-name"), start);
    assert_same_order(
        &rows(app.screen()),
        &order,
        "a press on the edge does not sort",
    );
}

#[test]
fn a_drag_stops_at_the_least_width_and_a_wide_table_scrolls_sideways() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _guard) = launch_table(&home.path().join("gtop-nsh"));
    let band = "id:resize-name >> role:splitter";
    app.drag(
        band,
        Point::new(px(-500.0), px(0.0)),
        DragOptions::default(),
    )
    .unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    assert_eq!(
        width(app.screen(), "header-name"),
        100.0,
        "the least width of the name column"
    );

    let table = width(app.screen(), "process-table");
    app.drag(band, Point::new(px(700.0), px(0.0)), DragOptions::default())
        .unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    assert_eq!(width(app.screen(), "header-name"), 800.0);
    assert!(
        width(app.screen(), "process-table") > table + 300.0,
        "the other columns shrank to their least widths first"
    );
    let screen = app.screen();
    let sideways = screen
        .layout_nodes()
        .into_iter()
        .find(|n| n.scroll.as_ref().is_some_and(|s| s.horizontal))
        .expect("a horizontal scroll view");
    let content = sideways
        .scroll
        .unwrap()
        .content_size
        .expect("a content size");
    assert!(
        content.width.0 > sideways.bounds.size.width.0,
        "{content:?} in {:?}",
        sideways.bounds
    );
    // The rows still scroll in a list of their own: it is as tall as the window left it.
    let list = screen.layout("id:process-rows").unwrap().unwrap().bounds;
    assert!(list.size.height.0 < 700.0, "{list:?}");
    assert!(rows(screen).len() < PROCESSES as usize);
}

#[test]
fn the_lamp_of_a_process_above_400_percent_blinks_once_a_second() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(
        &home.path().join("gtop-nsh"),
        blinking_snapshot,
        Duration::from_secs(60),
    );
    run_until(&mut app, "the first sample", |_| ticks(&probe) >= 1);
    let t = gtop_nsh::theme::default_base().tokens();
    let lamp = "label:/^proc001 PID / >> id:process-lamp";
    let mut colors = std::collections::BTreeSet::new();
    for _ in 0..14 {
        app.wait(Duration::from_millis(250)).unwrap();
        let style = app.screen().view_style(lamp).unwrap().expect("the lamp");
        colors.insert(style.background_color.expect("a background") >> 8);
    }
    assert_eq!(
        colors,
        [t.base.hot, t.hot_off].into_iter().collect(),
        "the lamp alternates between lit and unlit"
    );
}

#[test]
fn the_memory_column_shows_the_footprint_until_the_setting_is_rss() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _, _guard) = launch(dir.path(), footprint_snapshot, Duration::from_secs(60));
    app.type_text("id:search", "proc007").unwrap();
    let footprint = format!("text:{}", bytes(FOOTPRINT));
    let resident = format!("text:{}", bytes(7 * 1024));
    app.wait_for(&footprint).unwrap();
    assert_eq!(app.screen().count(&resident).unwrap(), 0);

    app.press("id:settings").unwrap();
    app.wait_for("id:close-settings").unwrap();
    app.press("id:memory-resident").unwrap();
    app.press("id:close-settings").unwrap();
    app.wait_for(&resident).unwrap();
    assert_eq!(app.screen().count(&footprint).unwrap(), 0);
}

/// Where the mouse goes in [`TableUnderMouse`].
static MOUSE: Mutex<Point<Points>> = Mutex::new(Point {
    x: px(0.0),
    y: px(0.0),
});

/// The table with the point `mouse` over it, which takes no pointer itself.
/// `Headless::hover` on a text reaches it even where the text takes no pointer; on
/// this point it reaches what a real mouse there does.
#[component]
fn TableUnderMouse() -> impl IntoElement {
    let at = *MOUSE.lock().unwrap();
    view().child(table()).child(
        view()
            .test_id("mouse")
            .absolute()
            .left(at.x - px(1.0))
            .top(at.y - px(1.0))
            .w(px(2.0))
            .h(px(2.0))
            .pointer_events(PointerEvents::None),
    )
}

#[test]
fn a_cut_command_shows_no_tooltip_and_still_takes_the_press() {
    let home = tempfile::tempdir().unwrap();
    for (pid, cut) in [(1, LONG_PROGRAM), (2, LONG_FOLDER)] {
        let shown = |app: &Headless| -> Vec<String> {
            let screen = app.screen();
            let texts = screen.texts().into_iter();
            texts
                .filter(|text| text.contains(cut))
                .map(str::to_owned)
                .collect()
        };
        let (app, guard) = launch_table_of(home.path(), cut_commands_snapshot);
        let before = shown(&app);
        assert_eq!(before.len(), 1, "one cell shows it: {before:?}");
        let cell = format!("text:{}", before[0]);
        let bounds = app.screen().layout(&cell).unwrap().unwrap().bounds;
        *MOUSE.lock().unwrap() = bounds.center();
        drop(app);
        drop(guard);

        let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
        *CONFIG.lock().unwrap() = Some(config(
            home.path(),
            cut_commands_snapshot,
            Duration::from_secs(60),
        ));
        let mut engine = EngineConfig {
            viewport: Size::new(px(1100.0), px(700.0)),
            ..EngineConfig::new(windowed_root::<TableUnderMouse>())
        };
        // Only a desktop shows the tooltip of a cut text.
        engine.environment.os = Os::MacOs;
        engine.environment.idiom = Idiom::Desktop;
        let mut app = Headless::start(engine).unwrap();
        app.first_render().unwrap();
        app.hover("id:mouse").unwrap();
        // NSH shows a hint after half a second.
        app.wait(Duration::from_secs(1)).unwrap();
        assert_eq!(shown(&app), before, "no tooltip repeats the text");
        let matching_layout_texts = app
            .screen()
            .layout_nodes()
            .into_iter()
            .filter(|node| {
                node.text
                    .as_ref()
                    .is_some_and(|text| text.text.text.contains(cut))
            })
            .count();
        assert_eq!(matching_layout_texts, 1, "no tooltip repeats the text");
        app.press(&cell).unwrap();
        app.wait(Duration::from_millis(50)).unwrap();
        assert_eq!(SELECTED.lock().unwrap().map(|key| key.pid), Some(pid));
        drop(app);
        drop(guard);
    }
}

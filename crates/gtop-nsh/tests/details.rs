//! The details panel run headless on the fixture source: the panel of a
//! selected row, the copy buttons, the kill confirmation, the width (drag,
//! double press, window cap), the exited marker, and one text selection across
//! the four text sections (plan E10).
//!
//! What no headless run shows: how the panel looks and how AppKit wraps a long
//! unbroken path in it (the approximate text engine wraps by character). The
//! window is the user's check.

mod common;

use std::{
    collections::VecDeque,
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use gtop_core::Snapshot;
use gtop_model::{
    details_width::{DETAIL_WIDTH_DEFAULT, DETAIL_WIDTH_MAX, DetailWidth},
    format::tracked,
    history::History,
    model::{ProcessKey, format_cpu_share},
    palette::{CpuScale, Settings, presets},
    test_data,
};
use gtop_nsh::{
    AppConfig, AppModel, Probe, Source,
    details::{
        BAR_COUNT, Column, FIXTURE_ENVIRONMENT, bar_height, columns_painter, cpu_bars_painter,
        cpu_columns, disk_columns, fixture_kills, trace_bars,
    },
};
use nsh_core::{
    MountItem, Point, Points, Size,
    canvas::{CanvasOp, PathOp},
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_engine::EngineConfig;
use nsh_testing::{DragOptions, Headless, Screen};

const WORKER: u32 = 10;
const EXECUTABLE: &str = "/opt/tools/very/long/dir/bin/worker";

fn worker() -> gtop_core::ProcessInfo {
    let name = if WORKER_RENAMED.load(Ordering::SeqCst) {
        "worker-renamed"
    } else {
        "worker"
    };
    let calm = WORKER_CALM.load(Ordering::SeqCst);
    let mut process = test_data::process(WORKER, name, if calm { 40.0 } else { 120.0 });
    process.executable = EXECUTABLE.into();
    process.argv = vec![
        EXECUTABLE.into(),
        "--jobs".into(),
        "4".into(),
        "two words".into(),
    ];
    if WORKER_LONG.load(Ordering::SeqCst) {
        process.argv.extend((0..60).map(|i| format!("--long-{i}")));
    }
    process.command = if WORKER_DUPLICATE_COMMAND.load(Ordering::SeqCst) {
        process.argv.join(" ")
    } else {
        "worker-wrapper --jobs 4 'two words' --extra".into()
    };
    process.ports = vec![8080, 9090];
    process.memory_usage = if calm { 3_000_000_000 } else { 2_000_000_000 };
    process.disk_usage = if calm {
        (2_000_000, 4_000_000)
    } else {
        (3_000_000, 6_000_000)
    };
    process.run_time = if calm { 3_701 } else { 3_700 };
    process
}

fn key() -> ProcessKey {
    ProcessKey::from(&worker())
}

/// Set to take the worker out of the next samples.
static WORKER_GONE: AtomicBool = AtomicBool::new(false);
/// Set to give the worker a new name in the next samples.
static WORKER_RENAMED: AtomicBool = AtomicBool::new(false);
/// Set to give the worker less CPU in the next samples.
static WORKER_CALM: AtomicBool = AtomicBool::new(false);
static WORKER_DUPLICATE_COMMAND: AtomicBool = AtomicBool::new(false);
/// Set for a worker with a body longer than the panel.
static WORKER_LONG: AtomicBool = AtomicBool::new(false);
/// Set for a second worker whose panel has the same body.
static WORKER_TWIN: AtomicBool = AtomicBool::new(false);
const TWIN: u32 = 11;
/// Dot meshes the engine sent to the platform.
static MESHES: AtomicU64 = AtomicU64::new(0);

fn snapshot() -> Snapshot {
    let mut snapshot = test_data::snapshot();
    let processes = Arc::make_mut(&mut snapshot.processes);
    if !WORKER_GONE.load(Ordering::SeqCst) {
        processes.push(worker());
    }
    if WORKER_TWIN.load(Ordering::SeqCst) {
        let mut twin = worker();
        twin.pid = TWIN;
        twin.name = "twin".into();
        processes.push(twin);
    }
    snapshot
}

static ONE_APP: Mutex<()> = Mutex::new(());
static SELECTION: Mutex<String> = Mutex::new(String::new());
static HELD: Mutex<Option<Arc<Mutex<History>>>> = Mutex::new(None);

/// The panel alone, with a model of its own and the worker already selected.
fn panel_setup(model: &AppModel) -> Option<View> {
    model.snapshot.set(Some(Arc::new(snapshot())));
    model.selected.set(Some(key()));
    Some(selection_probe())
}

fn selection_probe() -> View {
    view().absolute().child(dynamic(move || {
        let selection = gtop_nsh::tsx::details_state().selection;
        effect(move || *SELECTION.lock().unwrap() = selection.get());
        Vec::<View>::new()
    }))
}

fn held_setup(model: &AppModel) -> Option<View> {
    model.snapshot.set(Some(Arc::new(snapshot())));
    *HELD.lock().unwrap() = Some(model.history.clone());
    let (selected, ticks) = (model.selected, model.ticks);
    Some(
        view()
            .absolute()
            .top_0()
            .left_0()
            .z_index(1)
            .flex_row()
            .child(
                view()
                    .w(px(100.0))
                    .h(px(32.0))
                    .test_id("select-worker")
                    .child(text("Select worker"))
                    .on_press(move || selected.set(Some(key()))),
            )
            .child(
                view()
                    .w(px(100.0))
                    .h(px(32.0))
                    .test_id("publish-sample")
                    .child(text("Publish sample"))
                    .on_press(move || ticks.update(|value| *value += 1)),
            ),
    )
}

fn config(dir: &Path, interval: Duration) -> AppConfig {
    AppConfig {
        source: Source::Fixture { snapshot },
        support_dir: dir.to_path_buf(),
        interval,
        probe: Default::default(),
    }
}

fn app_root(
    setup: fn(&AppModel) -> Option<View>,
) -> impl FnOnce(AppConfig, Size<Points>) -> EngineConfig {
    move |config, viewport| common::engine(common::app_with(config, setup), viewport)
}

/// Starts what `engine` makes of the config, once this test owns the fixtures.
fn start(
    config: AppConfig,
    engine: impl FnOnce(AppConfig, Size<Points>) -> EngineConfig,
    viewport: Size<Points>,
) -> (Headless, Arc<Probe>, MutexGuard<'static, ()>) {
    let probe = config.probe.clone();
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    for flag in [&WORKER_GONE, &WORKER_LONG, &WORKER_TWIN] {
        flag.store(false, Ordering::SeqCst);
    }
    fixture_kills().lock().unwrap().clear();
    SELECTION.lock().unwrap().clear();
    let mut engine = engine(config, viewport);
    // The AppKit backend's own idiom: a mouse drag selects text.
    engine.environment.os = Os::MacOs;
    engine.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    (app, probe, guard)
}

/// The whole app, 1480 by 930, sampling every `interval`.
fn launch(dir: &Path, interval: Duration) -> (Headless, Arc<Probe>, MutexGuard<'static, ()>) {
    launch_in(dir, interval, Size::new(px(1480.0), px(930.0)))
}

fn launch_in(
    dir: &Path,
    interval: Duration,
    viewport: Size<Points>,
) -> (Headless, Arc<Probe>, MutexGuard<'static, ()>) {
    let whole_app = app_root(|_| Some(selection_probe()));
    let (mut app, probe, guard) = start(config(dir, interval), whole_app, viewport);
    run_until(&mut app, "the first sample", |_| ticks(&probe) >= 1);
    app.wait(Duration::from_millis(200)).unwrap();
    (app, probe, guard)
}

fn launch_panel(dir: &Path) -> (Headless, MutexGuard<'static, ()>) {
    let (mut app, _probe, guard) = start(
        config(dir, Duration::from_secs(60)),
        app_root(panel_setup),
        Size::new(px(1480.0), px(900.0)),
    );
    app.wait(Duration::from_millis(300)).unwrap();
    (app, guard)
}

fn ticks(probe: &Probe) -> u64 {
    probe.ticks.load(Ordering::Acquire)
}

fn run_until(app: &mut Headless, what: &str, done: impl Fn(&Headless) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done(app) {
        assert!(Instant::now() < deadline, "{what} never happened");
        app.wait(Duration::from_millis(50)).unwrap();
    }
}

fn shows(screen: &Screen, needle: &str) -> bool {
    screen.texts().iter().any(|text| text.contains(needle))
}

fn select_worker(app: &mut Headless) {
    app.press(&format!("label:/^worker PID {WORKER} /"))
        .unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
}

fn width(screen: &Screen, id: &str) -> f32 {
    screen
        .layout(&format!("id:{id}"))
        .unwrap()
        .unwrap_or_else(|| panic!("no view {id}"))
        .bounds
        .size
        .width
        .0
}

fn clipboard(app: &Headless) -> String {
    app.screen().clipboard().unwrap_or_default().to_owned()
}

#[test]
fn process_details_layout_frames() {
    let home = tempfile::tempdir().unwrap();
    let mut actual = Vec::new();
    for duplicate in [false, true] {
        let (mut app, probe, _guard) =
            launch(&home.path().join("gtop-nsh"), Duration::from_secs(1));
        WORKER_DUPLICATE_COMMAND.store(duplicate, Ordering::SeqCst);
        let seen = ticks(&probe);
        run_until(&mut app, "a sample with the command", |_| {
            ticks(&probe) > seen
        });
        select_worker(&mut app);
        for exited in [false, true] {
            if exited {
                WORKER_GONE.store(true, Ordering::SeqCst);
                run_until(&mut app, "the exit marker", |app| {
                    shows(app.screen(), "EXITED")
                });
            }
            actual.push(format!("duplicate={duplicate} exited={exited}"));
            for id in [
                "details",
                "detail-header",
                "detail-exit-marker",
                "detail-identity",
                "detail-process-title",
                "detail-body",
                "detail-cpu",
                "detail-analysis",
                "detail-readouts",
                "copy-executable",
                "executable-value",
                "copy-arguments",
                "arguments-value",
                "command-scroll",
                "command-value",
                "environment-section",
                "close-details",
                "kill",
                "details-edge",
            ] {
                let frame = app
                    .screen()
                    .layout(&format!("id:{id}"))
                    .unwrap()
                    .map(|view| {
                        let bounds = view.bounds;
                        format!(
                            "{:.2} {:.2} {:.2} {:.2}",
                            bounds.origin.x.0,
                            bounds.origin.y.0,
                            bounds.size.width.0,
                            bounds.size.height.0
                        )
                    });
                actual.push(format!("{id} {}", frame.as_deref().unwrap_or("-")));
            }
        }
        WORKER_DUPLICATE_COMMAND.store(false, Ordering::SeqCst);
    }
    let baseline = include_str!("details-layout.txt");
    println!("{}", actual.join("\n"));
    assert_eq!(actual.len(), baseline.lines().count());
    for (actual, baseline) in actual.iter().zip(baseline.lines()) {
        assert_eq!(actual, baseline);
    }
}

#[test]
fn live_readouts_and_resize_leave_the_details_accessor_unchanged() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(home.path(), Duration::from_secs(1));
    let seen = ticks(&probe);
    run_until(&mut app, "a sample while details are closed", |_| {
        ticks(&probe) > seen
    });
    assert_eq!(probe.details_projections.load(Ordering::Acquire), 0);

    select_worker(&mut app);
    let updates = probe.details_updates.load(Ordering::Acquire);
    assert_eq!(updates, 1);
    WORKER_CALM.store(true, Ordering::SeqCst);
    let seen = ticks(&probe);
    run_until(&mut app, "a calm sample", |_| ticks(&probe) > seen);
    WORKER_CALM.store(false, Ordering::SeqCst);
    assert_eq!(probe.details_updates.load(Ordering::Acquire), updates);

    let panel = app.screen().id("id:details").unwrap();
    let widths = Arc::new(Mutex::new(Vec::new()));
    let seen_widths = widths.clone();
    app.observe(move |_, batch| {
        for item in &batch.items {
            if let MountItem::Frame { id, frame } = item
                && *id == panel
            {
                seen_widths.lock().unwrap().push(frame.size.width.0);
            }
        }
    });
    for (delta, expected, moves) in [
        (-20.0, 400.0, [390.0, 400.0]),
        (-20.0, 420.0, [410.0, 420.0]),
    ] {
        widths.lock().unwrap().clear();
        app.wait(Duration::from_millis(700)).unwrap();
        app.drag_and_hold(
            "id:details-edge-grip",
            Point::new(px(delta), px(0.0)),
            DragOptions::default(),
        )
        .unwrap();
        assert_eq!(width(app.screen(), "details"), expected);
        assert_eq!(*widths.lock().unwrap(), moves, "one width for each move");
        assert_eq!(probe.details_updates.load(Ordering::Acquire), updates);
        app.drop_held().unwrap();
    }
}

#[test]
fn a_closed_panel_counts_one_change_and_then_nothing() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(home.path(), Duration::from_secs(1));
    select_worker(&mut app);
    let counts = || {
        (
            probe.details_projections.load(Ordering::Acquire),
            probe.details_updates.load(Ordering::Acquire),
        )
    };
    let (_, updates) = counts();
    app.press("id:close-details").unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    assert_eq!(app.screen().count("id:details").unwrap(), 0);
    let closed = counts();
    assert_eq!(closed.1, updates + 1, "closing is one change");
    let seen = ticks(&probe);
    run_until(&mut app, "a sample after closing", |_| ticks(&probe) > seen);
    app.wait(Duration::from_millis(200)).unwrap();
    assert_eq!(counts(), closed);
}

#[test]
fn a_selected_row_opens_the_panel_with_its_name_pid_and_readouts() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _probe, _guard) = launch(&home.path().join("gtop-nsh"), Duration::from_secs(60));
    assert!(
        !shows(app.screen(), "CLICK ANOTHER ROW TO SWITCH"),
        "no panel before a row is selected"
    );
    select_worker(&mut app);
    let screen = app.screen();
    assert!(shows(screen, "WORKER"), "the name in upper case");
    assert!(shows(screen, &format!("PID {WORKER} · test")));
    assert!(shows(screen, "CLICK ANOTHER ROW TO SWITCH"));
    for section in [
        "CPU · LAST 90 S",
        "MEMORY",
        "GPU",
        "DISK READ",
        "DISK WRITE",
    ] {
        assert!(shows(screen, &tracked(section)), "{section}");
    }
    assert!(shows(screen, &tracked("ARGUMENTS · 3")));
    assert_eq!(
        screen.count("id:command-scroll").unwrap(),
        1,
        "the command differs from the argv"
    );
    assert!(shows(screen, "8080 9090"), "ports");
    assert!(shows(screen, "1h 1m"), "run time");
    assert!(shows(screen, "--jobs"));
    assert!(shows(screen, "two words"));
    assert_eq!(width(screen, "details"), DETAIL_WIDTH_DEFAULT);

    // Another row replaces the panel; the identity changes with it.
    app.press("label:/^cargo PID 3 /").unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    let screen = app.screen();
    assert!(shows(screen, "PID 3 · test"));
    assert!(shows(screen, "CARGO"));
    assert_eq!(
        screen.count("id:command-scroll").unwrap(),
        0,
        "a command equal to the executable and argv is not shown twice"
    );
    assert!(shows(screen, &tracked("ARGUMENTS · 0")));

    // Close empties the side slot.
    app.press("id:close-details").unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    assert!(!shows(app.screen(), "CLICK ANOTHER ROW TO SWITCH"));
}

#[test]
fn the_analysis_names_the_process_and_says_when_the_history_has_none() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _probe, _guard) = launch(&home.path().join("gtop-nsh"), Duration::from_secs(60));
    select_worker(&mut app);
    run_until(&mut app, "the analysis", |app| {
        shows(app.screen(), &tracked("WHAT IT IS"))
    });
    assert!(shows(app.screen(), &tracked("HISTORY · 24 H")));
}

#[test]
fn an_analysis_cut_short_by_a_sample_is_read_again() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = start(
        config(home.path(), Duration::from_secs(60)),
        app_root(held_setup),
        Size::new(px(1480.0), px(900.0)),
    );
    // The sampler's first sample must not wait for the lock: it would come after the
    // lock opens, as a second retry.
    run_until(&mut app, "the first sample", |_| ticks(&probe) >= 1);
    app.wait(Duration::from_millis(200)).unwrap();
    gtop_model::format::skip_to_next_minute();
    let minute = gtop_model::format::now() as u64 / 60;
    let store = HELD.lock().unwrap().take().expect("the mounted store");
    let busy = store.lock().unwrap();
    app.press("id:select-worker").unwrap();
    app.wait(Duration::from_millis(250)).unwrap();

    // The real sampler needs the store lock before it can publish a tick.
    let sample = |app: &mut Headless| {
        app.press("id:publish-sample").unwrap();
        app.wait(Duration::from_millis(250)).unwrap();
    };
    sample(&mut app);
    sample(&mut app);
    assert!(!shows(app.screen(), &tracked("WHAT IT IS")));
    drop(busy);
    // One sample asks for the read again. No other sample comes, so nothing cuts it short.
    sample(&mut app);
    run_until(&mut app, "the analysis after one more sample", |app| {
        shows(app.screen(), &tracked("WHAT IT IS"))
    });
    assert_eq!(gtop_model::format::now() as u64 / 60, minute);
}

#[test]
fn each_copy_button_puts_its_section_on_the_clipboard() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _probe, _guard) = launch(&home.path().join("gtop-nsh"), Duration::from_secs(60));
    select_worker(&mut app);
    app.press("id:copy-executable").unwrap();
    assert_eq!(clipboard(&app), EXECUTABLE);
    app.press("id:copy-arguments").unwrap();
    assert_eq!(
        clipboard(&app),
        "--jobs 4 'two words'",
        "shell-safe words, no argv 0"
    );
    app.press("id:copy-command").unwrap();
    assert_eq!(clipboard(&app), worker().command);
}

fn press_edge(app: &mut Headless, selector: &str, edge: EventKind) {
    let screen = app.screen();
    let target = screen.id(selector).unwrap();
    let bounds = screen.layout(selector).unwrap().unwrap().bounds;
    let position = bounds.size.center();
    let payload = EventPayload::Press(nsh_core::PressEvent {
        position,
        page_position: bounds.origin + position,
        modifiers: Default::default(),
        clicks: 1,
    });
    app.engine().control().dispatch_event(target, edge, payload);
    app.wait(Duration::from_millis(50)).unwrap();
}

fn press_then_switch(app: &mut Headless, selector: &str) {
    press_edge(app, selector, EventKind::PressDown);
    app.press_key("down").unwrap();
    app.press_key("enter").unwrap();
    run_until(app, "a different process in details", |app| {
        app.screen().count("id:details").unwrap() == 1 && !shows(app.screen(), "PID 10 ·")
    });
    press_edge(app, selector, EventKind::Press);
}

#[test]
fn a_press_on_the_previous_process_cannot_kill_the_next_process() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _probe, _guard) = launch(home.path(), Duration::from_secs(60));
    select_worker(&mut app);
    press_then_switch(&mut app, "id:kill");
    assert_eq!(app.screen().count("id:kill-confirmation").unwrap(), 0);
}

#[test]
fn a_press_on_the_previous_process_cannot_copy_the_next_process() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _probe, _guard) = launch(home.path(), Duration::from_secs(60));
    select_worker(&mut app);
    app.press("id:copy-arguments").unwrap();
    let before = clipboard(&app);
    press_then_switch(&mut app, "id:copy-executable");
    assert_eq!(clipboard(&app), before);
}

/// The whole app with a button that takes the worker out of the model, as a sample does.
fn exit_setup(model: &AppModel) -> Option<View> {
    let published = model.snapshot;
    Some(
        view().absolute().top_0().left_0().z_index(1).child(
            view()
                .w(px(100.0))
                .h(px(32.0))
                .test_id("drop-worker")
                .on_press(move || {
                    WORKER_GONE.store(true, Ordering::SeqCst);
                    published.set(Some(Arc::new(snapshot())));
                }),
        ),
    )
}

fn dispatch_press(app: &mut Headless, selector: &str) {
    let screen = app.screen();
    let target = screen.press_target(selector).unwrap().unwrap();
    let bounds = screen.layout(selector).unwrap().unwrap().bounds;
    let position = bounds.size.center();
    let payload = EventPayload::Press(nsh_core::PressEvent {
        position,
        page_position: bounds.origin + position,
        modifiers: Default::default(),
        clicks: 1,
    });
    app.engine()
        .control()
        .dispatch_event(target, EventKind::Press, payload);
}

#[test]
fn a_held_kill_cannot_ask_after_the_process_has_exited() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = start(
        config(home.path(), Duration::from_secs(60)),
        app_root(exit_setup),
        Size::new(px(1480.0), px(930.0)),
    );
    run_until(&mut app, "the first sample", |_| ticks(&probe) >= 1);
    app.wait(Duration::from_millis(200)).unwrap();
    select_worker(&mut app);
    press_edge(&mut app, "id:kill", EventKind::PressDown);
    // One engine turn: the release reaches the button before it shows the exit.
    dispatch_press(&mut app, "id:drop-worker");
    dispatch_press(&mut app, "id:kill");
    app.wait(Duration::from_millis(300)).unwrap();
    assert!(shows(app.screen(), "EXITED"));
    assert_eq!(app.screen().count("id:kill-confirmation").unwrap(), 0);
}

#[test]
fn another_process_with_the_same_body_starts_at_the_top_with_no_selection() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(home.path(), Duration::from_secs(60));
    WORKER_LONG.store(true, Ordering::SeqCst);
    WORKER_TWIN.store(true, Ordering::SeqCst);
    let seen = ticks(&probe);
    app.press_key("r").unwrap();
    run_until(&mut app, "the long workers", |app| {
        ticks(&probe) > seen && app.screen().count("label:/^twin PID 11 /").unwrap() == 1
    });
    select_worker(&mut app);
    app.drag(
        "id:executable-value",
        Point::new(px(0.), px(20.)),
        DragOptions::default(),
    )
    .unwrap();
    app.scroll("id:detail-body", px(150.)).unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    let origin =
        |app: &Headless, id: &str| app.screen().layout(id).unwrap().unwrap().bounds.origin.y;
    let offset = |app: &Headless| origin(app, "id:detail-body") - origin(app, "id:detail-cpu");
    let scrolled = offset(&app);
    assert!(scrolled.0 > 0.0);
    assert!(!SELECTION.lock().unwrap().is_empty());

    app.press("label:/^twin PID 11 /").unwrap();
    app.wait_for("text:PID 11 · test").unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    assert_eq!(offset(&app), px(0.));
    assert!(SELECTION.lock().unwrap().is_empty());
}

#[test]
fn details_keep_scroll_and_selection_until_a_different_process_is_shown() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(home.path(), Duration::from_secs(60));
    select_worker(&mut app);
    app.press_key("e").unwrap();
    run_until(&mut app, "the environment", |app| {
        shows(app.screen(), "HOME=/Users/fixture")
    });
    app.drag(
        "id:executable-value",
        Point::new(px(0.), px(900.)),
        DragOptions::default(),
    )
    .unwrap();
    let selected = SELECTION.lock().unwrap().clone();
    assert!(!selected.is_empty());
    let screen =
        |app: &Headless, id: &str| app.screen().layout(id).unwrap().unwrap().bounds.origin.y;
    let offset = |app: &Headless| screen(app, "id:detail-body") - screen(app, "id:detail-cpu");
    let scrolled = offset(&app);
    assert!(scrolled.0 > 0.0);
    let stable = |app: &Headless| {
        assert_eq!(offset(app), scrolled);
        assert_eq!(*SELECTION.lock().unwrap(), selected);
        assert!(shows(app.screen(), "HOME=/Users/fixture"));
    };
    for (flag, title) in [
        (&WORKER_CALM, "WORKER"),
        (&WORKER_RENAMED, "WORKER-RENAMED"),
        (&WORKER_GONE, "EXITED"),
    ] {
        flag.store(true, Ordering::SeqCst);
        let seen = ticks(&probe);
        app.press_key("r").unwrap();
        run_until(&mut app, "the refreshed details", |app| {
            ticks(&probe) > seen && shows(app.screen(), title)
        });
        stable(&app);
        if !std::ptr::eq(flag, &WORKER_GONE) {
            flag.store(false, Ordering::SeqCst);
        }
    }

    app.press_key("t").unwrap();
    stable(&app);
    app.press("label:/^cargo PID 3 /").unwrap();
    app.wait_for("text:PID 3 · test").unwrap();
    assert_eq!(offset(&app), px(0.));
    assert!(SELECTION.lock().unwrap().is_empty());
    assert!(!shows(app.screen(), "HOME=/Users/fixture"));
}

#[test]
fn a_renamed_process_shows_its_new_name_in_the_title() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(&home.path().join("gtop-nsh"), Duration::from_secs(1));
    select_worker(&mut app);
    assert!(shows(app.screen(), "WORKER"));
    WORKER_RENAMED.store(true, Ordering::SeqCst);
    let seen = ticks(&probe);
    run_until(&mut app, "a sample with the new name", |_| {
        ticks(&probe) > seen
    });
    app.wait(Duration::from_millis(300)).unwrap();
    WORKER_RENAMED.store(false, Ordering::SeqCst);
    assert!(
        shows(app.screen(), "WORKER-RENAMED"),
        "the title follows the process name"
    );
}

/// A name the title of the panel has no room for.
const LONG_NAME: &str = "worker-with-a-name-so-long-that-no-details-panel-can-hold-it-whole";
/// The worker's name and the place of the mouse in [`PanelUnderMouse`].
static TITLE_AND_MOUSE: Mutex<(&str, Point<Points>)> = Mutex::new((
    "",
    Point {
        x: px(0.0),
        y: px(0.0),
    },
));

/// The panel of a worker with a given name, and the mouse over it as a view that
/// takes no pointer itself. `Headless::hover` on a text reaches it even where the
/// text takes no pointer; on this view it reaches what a real mouse there does.
fn titled_snapshot() -> Snapshot {
    let (name, _) = *TITLE_AND_MOUSE.lock().unwrap();
    let mut snapshot = snapshot();
    let processes = Arc::make_mut(&mut snapshot.processes);
    let worker = processes.iter_mut().find(|process| process.pid == WORKER);
    worker.expect("the worker").name = name.into();
    snapshot
}

fn panel_under_mouse(model: &AppModel) -> Option<View> {
    let (_, at) = *TITLE_AND_MOUSE.lock().unwrap();
    model.snapshot.set(Some(Arc::new(titled_snapshot())));
    let selected = model.selected;
    Some(
        view()
            .absolute()
            .inset_0()
            .z_index(1)
            .pointer_events(PointerEvents::BoxNone)
            .child(
                view()
                    .test_id("select-fixture-title")
                    .absolute()
                    .left_0()
                    .bottom_0()
                    .w(px(8.0))
                    .h(px(8.0))
                    .on_press(move || selected.set(Some(key()))),
            )
            .child(
                view()
                    .test_id("mouse")
                    .absolute()
                    .left(at.x - px(1.0))
                    .top(at.y - px(1.0))
                    .w(px(2.0))
                    .h(px(2.0))
                    .pointer_events(PointerEvents::None),
            ),
    )
}

#[test]
fn the_title_shows_no_tooltip_whether_it_fits_or_is_cut() {
    let home = tempfile::tempdir().unwrap();
    for name in ["worker", LONG_NAME] {
        let mount = |mouse: Point<Points>| {
            *TITLE_AND_MOUSE.lock().unwrap() = (name, mouse);
            let mut config = config(home.path(), Duration::from_secs(60));
            config.source = Source::Fixture {
                snapshot: titled_snapshot,
            };
            let (mut app, _probe, guard) = start(
                config,
                app_root(panel_under_mouse),
                Size::new(px(1480.0), px(900.0)),
            );
            app.type_text("id:search", "cargo").unwrap();
            app.press("id:select-fixture-title").unwrap();
            app.wait(Duration::from_millis(300)).unwrap();
            (app, guard)
        };
        let shown = |app: &Headless| {
            let screen = app.screen();
            let texts = screen.texts().into_iter();
            texts.filter(|text| text.to_lowercase() == name).count()
        };
        let (app, guard) = mount(Point::new(px(0.0), px(0.0)));
        let title = app.screen().layout("id:detail-process-title");
        let bounds = title.unwrap().expect("the title").bounds;
        drop(app);
        drop(guard);

        let (mut app, _guard) = mount(bounds.center());
        assert_eq!(shown(&app), 1, "the title shows {name}");
        app.hover("id:mouse").unwrap();
        // NSH shows a hint after half a second.
        app.wait(Duration::from_secs(1)).unwrap();
        assert_eq!(shown(&app), 1, "no tooltip repeats {name}");
    }
}

/// The wells of an open panel are made once: a sample changes the values in them, not
/// the wells with their dot meshes (four of them were drawn again on every sample).
#[test]
fn a_sample_changes_the_values_of_the_panel_and_keeps_its_wells() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(&home.path().join("gtop-nsh"), Duration::from_secs(1));
    WORKER_CALM.store(false, Ordering::SeqCst);
    app.observe(|_, batch| {
        for item in &batch.items {
            if let MountItem::Canvas { .. } = item
                && format!("{item:?}").contains("Dash")
            {
                MESHES.fetch_add(1, Ordering::SeqCst);
            }
        }
    });
    select_worker(&mut app);
    run_until(&mut app, "the analysis", |app| {
        shows(app.screen(), &tracked("WHAT IT IS"))
    });
    app.wait(Duration::from_millis(300)).unwrap();
    let cores = snapshot().stats.cpu_usage.len();
    let share = |cpu| format_cpu_share(cpu, cores, CpuScale::default());
    assert!(shows(app.screen(), &share(120.0)));
    let drawn = MESHES.load(Ordering::SeqCst);
    assert!(drawn > 0, "the panel has dot meshes");

    WORKER_CALM.store(true, Ordering::SeqCst);
    let seen = ticks(&probe);
    run_until(&mut app, "six samples", |_| ticks(&probe) >= seen + 6);
    app.wait(Duration::from_millis(300)).unwrap();
    WORKER_CALM.store(false, Ordering::SeqCst);
    let screen = app.screen();
    let shown = screen.count("id:detail-cpu").unwrap();
    assert_eq!(shown, 1);
    assert!(shows(screen, &share(40.0)), "the new CPU share");
    let again = MESHES.load(Ordering::SeqCst) - drawn;
    // A new minute reads the analysis again, which makes its two wells again.
    assert!(again <= 4, "{again} dot meshes drawn again in six samples");
}

#[test]
fn the_two_analysis_wells_stand_on_each_other() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _probe, _guard) = launch(&home.path().join("gtop-nsh"), Duration::from_secs(60));
    select_worker(&mut app);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !shows(app.screen(), &tracked("HISTORY · 24 H")) {
        assert!(Instant::now() < deadline, "the analysis never showed");
        app.wait(Duration::from_millis(100)).unwrap();
    }
    let screen = app.screen();
    let bounds = |id: &str| {
        screen
            .layout(id)
            .unwrap()
            .unwrap_or_else(|| panic!("no view {id}"))
            .bounds
    };
    let (identity, history) = (
        bounds("id:analysis-identity"),
        bounds("id:analysis-history"),
    );
    let gap = history.origin.y.0 - (identity.origin.y.0 + identity.size.height.0);
    assert!(gap.abs() < 0.5, "no gap between the wells, got {gap}");
}

#[test]
fn a_process_that_leaves_the_list_stays_with_an_exited_marker_and_disabled_buttons() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(&home.path().join("gtop-nsh"), Duration::from_secs(1));
    select_worker(&mut app);
    assert!(!shows(app.screen(), "EXITED"));
    WORKER_GONE.store(true, Ordering::SeqCst);
    let seen = ticks(&probe);
    run_until(&mut app, "a sample without the worker", |_| {
        ticks(&probe) > seen
    });
    app.wait(Duration::from_millis(300)).unwrap();
    let screen = app.screen();
    assert!(shows(screen, "EXITED · last seen"), "{:?}", screen.texts());
    assert!(shows(screen, "WORKER"), "the panel keeps the last row");
    assert!(
        !screen.enabled("id:kill").unwrap(),
        "no kill for a gone process"
    );
    assert!(!screen.enabled("id:toggle-environment").unwrap());
    assert!(
        app.press("id:kill").is_err(),
        "a disabled button takes no press"
    );
    assert_eq!(
        app.screen().count("id:kill-confirmation").unwrap(),
        0,
        "a disabled kill asks nothing"
    );
}

#[test]
fn kill_asks_first_and_only_confirm_sends_one_recorded_kill() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _probe, _guard) = launch(&home.path().join("gtop-nsh"), Duration::from_secs(60));
    // A native alert would wait here for this test's answer: none must come.
    app.answer_dialogs_myself();
    select_worker(&mut app);

    assert_eq!(app.screen().count("id:keys").unwrap(), 1, "the key hints");
    assert_eq!(app.screen().count("id:kill-confirmation").unwrap(), 0);
    app.press("id:kill").unwrap();
    app.wait(Duration::from_millis(100)).unwrap();
    assert!(app.pending_dialog().is_none(), "no native alert");
    assert_eq!(
        app.screen().count("id:kill-confirmation").unwrap(),
        1,
        "the strip asks"
    );
    assert_eq!(
        app.screen().count("id:keys").unwrap(),
        0,
        "the strip takes the place of the key hints"
    );
    let asked = app.screen().texts();
    assert!(
        asked
            .iter()
            .any(|text| text.starts_with("Kill worker · PID 10 · started ") && text.ends_with('?')),
        "{asked:?}"
    );
    app.press("id:cancel-kill").unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    assert!(
        fixture_kills().lock().unwrap().is_empty(),
        "Keep kills nothing"
    );
    assert_eq!(app.screen().count("id:kill-confirmation").unwrap(), 0);
    assert_eq!(
        app.screen().count("id:keys").unwrap(),
        1,
        "the hints return"
    );

    // The button asks again after Keep.
    app.press("id:kill").unwrap();
    app.wait(Duration::from_millis(100)).unwrap();
    assert_eq!(app.screen().count("id:kill-confirmation").unwrap(), 1);
    app.press("id:confirm-kill").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while fixture_kills().lock().unwrap().is_empty() {
        assert!(
            Instant::now() < deadline,
            "no kill recorded: {:?}",
            app.screen().texts()
        );
        app.wait(Duration::from_millis(50)).unwrap();
    }
    app.wait(Duration::from_millis(200)).unwrap();
    assert_eq!(
        *fixture_kills().lock().unwrap(),
        vec![key()],
        "one kill, of the worker"
    );
    assert!(
        shows(
            app.screen(),
            "Kill signal sent to PID 10. Waiting for refresh."
        ),
        "{:?}",
        app.screen().texts()
    );
    assert_eq!(app.screen().count("id:kill-confirmation").unwrap(), 0);
}

#[test]
fn the_environment_loads_on_request_and_hides_again() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _guard) = launch_panel(&home.path().join("gtop-nsh"));
    assert!(
        !shows(app.screen(), FIXTURE_ENVIRONMENT[0]),
        "not loaded by itself"
    );
    app.press("id:toggle-environment").unwrap();
    run_until(&mut app, "the environment", |app| {
        shows(app.screen(), "HOME=/Users/fixture")
    });
    app.press("id:toggle-environment").unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    assert!(shows(app.screen(), "Environment hidden"));
    assert!(!shows(app.screen(), "HOME=/Users/fixture"));
}

#[test]
fn one_selection_runs_across_the_four_text_sections_and_leaves_the_labels_out() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _guard) = launch_panel(&home.path().join("gtop-nsh"));
    app.press("id:toggle-environment").unwrap();
    run_until(&mut app, "the environment", |app| {
        shows(app.screen(), "HOME=/Users/fixture")
    });

    // From the middle of the executable, down past the environment.
    app.drag(
        "id:executable-value",
        Point::new(px(0.0), px(900.0)),
        DragOptions::default(),
    )
    .unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    let copied = SELECTION.lock().unwrap().clone();
    assert!(!copied.is_empty(), "the drag selected nothing");
    app.press_key("mod+c").unwrap();
    assert_eq!(clipboard(&app), copied);
    let first = copied.lines().next().unwrap();
    assert!(
        !first.is_empty() && EXECUTABLE.ends_with(first),
        "the selection starts inside the executable: {first:?}"
    );
    for part in [
        "--jobs",
        "two words",
        "worker-wrapper --jobs 4 'two words' --extra",
        "PATH=/usr/bin:/bin",
        "TERM=xterm",
    ] {
        assert!(copied.contains(part), "{part:?} missing from {copied:?}");
    }
    assert!(
        copied.find("--jobs").unwrap() < copied.find("worker-wrapper").unwrap()
            && copied.find("worker-wrapper").unwrap() < copied.find("PATH=").unwrap(),
        "document order: {copied:?}"
    );
    for label in ["COPY", "ARGUMENTS", "ENVIRONMENT", "MEMORY", "PID"] {
        assert!(
            !copied.to_uppercase().contains(label),
            "{label} is a label, not a value: {copied:?}"
        );
    }
}

#[test]
fn the_edge_drag_changes_the_width_a_double_press_resets_it_and_the_width_is_saved() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("gtop-nsh");
    let (mut app, _probe, _guard) = launch(&dir, Duration::from_secs(60));
    select_worker(&mut app);
    assert_eq!(width(app.screen(), "details"), 380.0);

    // The grip is the panel's own hit area: a press on it is the one the
    // system counts, so two grabs of it are a double press.
    let band = "id:details-edge-grip";
    assert_eq!(
        app.screen()
            .layout(band)
            .unwrap()
            .expect("the grip is on screen")
            .bounds
            .size
            .width
            .0,
        7.0,
        "the GPUI app's 7 point grip"
    );
    // Dragging left widens the panel.
    app.drag(band, Point::new(px(-40.0), px(0.0)), DragOptions::default())
        .unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    assert_eq!(width(app.screen(), "details"), 420.0);

    let saved = dir.join("palette.json");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let text = std::fs::read_to_string(&saved).unwrap_or_default();
        if text.contains("\"detail_width\":420") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "palette.json has no width: {text}"
        );
        app.wait(Duration::from_millis(100)).unwrap();
    }

    // The least and the most (a second grab within half a second is a double press).
    app.wait(Duration::from_millis(700)).unwrap();
    app.drag(band, Point::new(px(500.0), px(0.0)), DragOptions::default())
        .unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    assert_eq!(width(app.screen(), "details"), 280.0, "the least width");
    app.drag(
        band,
        Point::new(px(-900.0), px(0.0)),
        DragOptions::default(),
    )
    .unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    assert_eq!(width(app.screen(), "details"), DETAIL_WIDTH_MAX);

    // Two grabs of the edge with no move between: the default width again.
    app.wait(Duration::from_millis(700)).unwrap();
    app.drag(band, Point::new(px(0.0), px(0.0)), DragOptions::default())
        .unwrap();
    assert_eq!(
        width(app.screen(), "details"),
        DETAIL_WIDTH_MAX,
        "one grab changes nothing"
    );
    app.drag(band, Point::new(px(0.0), px(0.0)), DragOptions::default())
        .unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    assert_eq!(width(app.screen(), "details"), DETAIL_WIDTH_DEFAULT);
}

#[test]
fn a_small_window_caps_the_width_at_its_width_minus_820() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("gtop-nsh");
    std::fs::create_dir_all(&dir).unwrap();
    let settings = Settings {
        detail_width: DetailWidth::new(560.0),
        ..Settings::default()
    };
    settings.save_to(&dir.join("palette.json")).unwrap();
    let (mut app, _probe, _guard) = launch_in(
        &dir,
        Duration::from_secs(60),
        Size::new(px(1200.0), px(800.0)),
    );
    select_worker(&mut app);
    assert_eq!(
        width(app.screen(), "details"),
        380.0,
        "560 saved, 1200 - 820 allowed"
    );
}

// --- The drawings --------------------------------------------------------------

fn ops(painter: Painter) -> Vec<CanvasOp> {
    painter.finish().ops
}

fn fills(ops: &[CanvasOp]) -> usize {
    ops.iter()
        .filter(|op| matches!(op, CanvasOp::Fill(..)))
        .count()
}

fn rects(ops: &[CanvasOp]) -> usize {
    ops.iter()
        .filter(|op| matches!(op, CanvasOp::Path(PathOp::Rect(_))))
        .count()
}

fn shadow_blurs(ops: &[CanvasOp]) -> Vec<f32> {
    ops.iter()
        .filter_map(|op| match op {
            CanvasOp::ShadowBlur(blur) => Some(blur.0),
            _ => None,
        })
        .collect()
}

#[test]
fn the_trace_becomes_sixty_bars_of_one_and_a_half_seconds() {
    let trace: std::collections::VecDeque<(f64, f32)> = (0..60)
        .map(|i| (1000.0 - 90.0 + i as f64 * 1.5 + 0.5, i as f32))
        .collect();
    let bars = trace_bars(Some(&trace), 1000.0);
    assert_eq!(bars.len(), BAR_COUNT);
    assert_eq!(bars[0], Some(0.0));
    assert_eq!(bars[59], Some(59.0));
    assert!(trace_bars(None, 1000.0).iter().all(Option::is_none));
    let old: std::collections::VecDeque<(f64, f32)> = [(100.0, 5.0)].into();
    assert!(
        trace_bars(Some(&old), 1000.0).iter().all(Option::is_none),
        "too old"
    );
}

#[test]
fn a_bar_is_its_share_of_the_scale_between_one_point_and_the_full_height() {
    assert_eq!(bar_height(None, 200.0, 64.0), 1.0);
    assert_eq!(bar_height(Some(0.0), 200.0, 64.0), 1.0);
    assert_eq!(bar_height(Some(100.0), 200.0, 64.0), 32.0);
    assert_eq!(bar_height(Some(900.0), 200.0, 64.0), 64.0);
}

#[test]
fn the_cpu_bars_are_one_fill_per_color_with_the_led_glow_only_in_the_dark() {
    let dark = presets()[0].base.tokens();
    let light = presets()
        .into_iter()
        .find(|p| p.base.tokens().light)
        .unwrap()
        .base
        .tokens();
    let values: Vec<Option<f32>> = vec![None, Some(50.0), Some(450.0), Some(80.0)];
    let drawn = ops(cpu_bars_painter(&values, 200.0, 63.0, 64.0, &dark));
    assert_eq!(rects(&drawn), 4, "a rect per bar");
    assert_eq!(fills(&drawn), 3, "off, led and hot, one fill each");
    let blurs = shadow_blurs(&drawn);
    assert!(blurs.contains(&3.0), "{blurs:?}");
    let plain = ops(cpu_bars_painter(&values, 200.0, 63.0, 64.0, &light));
    assert_eq!(fills(&plain), 3);
    assert!(
        shadow_blurs(&plain).iter().all(|b| *b == 0.0),
        "no glow in a light palette"
    );
    assert!(ops(cpu_bars_painter(&[], 200.0, 63.0, 64.0, &dark)).is_empty());
}

#[test]
fn the_analysis_charts_scale_their_columns_and_hatch_the_minutes_without_data() {
    let dark = presets()[0].base.tokens();
    let columns = cpu_columns(&[None, Some(10.0), Some(500.0)], 4, 40.0);
    assert_eq!(columns[0], None);
    assert_eq!(
        columns[1],
        Some(Column {
            height: 2.0,
            hot: false
        }),
        "never under 2 points"
    );
    assert_eq!(
        columns[2],
        Some(Column {
            height: 40.0,
            hot: true
        })
    );
    let disk = disk_columns(&[Some(50.0), Some(100.0), None], 24.0);
    assert_eq!(
        disk[0],
        Some(Column {
            height: 12.0,
            hot: false
        })
    );
    assert_eq!(
        disk[1],
        Some(Column {
            height: 24.0,
            hot: false
        })
    );

    let drawn = ops(columns_painter(&columns, 30.0, 40.0, true, &dark));
    assert_eq!(rects(&drawn), 2);
    let strokes = drawn
        .iter()
        .filter(|op| matches!(op, CanvasOp::Stroke(_)))
        .count();
    assert_eq!(strokes, 1, "one stroke for the hatch of every empty minute");
}

/// The bars of a steady process read at `times`, each row covering the time since the
/// read before it. A read that `broken` names follows a pause or a sleep.
fn bars_of_reads(times: &[f64], broken: &[f64]) -> Vec<bool> {
    let mut trace = VecDeque::new();
    let mut last = times[0];
    for &now in times {
        let mut row = worker();
        row.cpu_usage = 50.0;
        row.cpu_sample_seconds = Some(now - last);
        let since = (!broken.contains(&now)).then_some(now - last);
        gtop_nsh::refresh::push_trace_point(&mut trace, now, &row, since);
        last = now;
    }
    let bars = trace_bars(Some(&trace), times[times.len() - 1]);
    bars.iter().map(Option::is_some).collect()
}

#[test]
fn a_steady_process_has_no_holes_at_any_read_interval() {
    let every = |step: usize| {
        (0..=120)
            .step_by(step)
            .map(|t| t as f64)
            .collect::<Vec<_>>()
    };
    let mut mixed = every(3)[..10].to_vec();
    mixed.extend([42.0, 57.0, 72.0, 75.0, 78.0, 93.0, 108.0, 120.0]);
    for times in [every(3), every(15), mixed] {
        let bars = bars_of_reads(&times, &[]);
        assert!(bars.iter().all(|&lit| lit), "{times:?} {bars:?}");
    }
}

#[test]
fn a_gap_in_the_reads_stays_empty_in_the_trace() {
    // Paused or asleep from 30 to 90: the row covers it, the trace does not.
    let times = [0.0, 15.0, 30.0, 90.0, 105.0, 120.0];
    let bars = bars_of_reads(&times, &[90.0]);
    let empty = bars.iter().filter(|&&lit| !lit).count();
    assert!(empty >= 35, "{empty} {bars:?}");
}

#[test]
fn the_first_read_of_a_process_adds_one_point_only() {
    let mut row = worker();
    row.cpu_sample_seconds = Some(14.0);
    let mut trace = VecDeque::new();
    gtop_nsh::refresh::push_trace_point(&mut trace, 100.0, &row, Some(15.0));
    assert_eq!(trace.len(), 1);
}

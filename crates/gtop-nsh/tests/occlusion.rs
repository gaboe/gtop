//! The app while it is in the background (its window hidden, or the screen
//! locked): the samples are taken, but no view updates. The newest sample shows
//! once when the app is in front again.

mod common;

use std::{
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use gtop_core::Snapshot;
use gtop_model::perf::WindowState;
use gtop_nsh::{AppConfig, Probe, Source};
use nsh_core::{Size, platform::Lifecycle, prelude::*, time::Clock};
use nsh_testing::Headless;

/// Short, so a test sees several samples in a few seconds.
const INTERVAL: Duration = Duration::from_secs(1);

/// One test at a time owns the config of the app, through the guard `launch`
/// hands back.
static ONE_APP: Mutex<()> = Mutex::new(());

fn launch(support_dir: &Path) -> (Headless, Arc<Probe>, MutexGuard<'static, ()>) {
    launch_on(
        support_dir,
        gtop_model::test_data::snapshot,
        Clock::default(),
    )
}

/// A clock that moves only when a test waits.
fn manual_clock() -> Clock {
    Clock::manual(SystemTime::UNIX_EPOCH)
}

fn launch_on(
    support_dir: &Path,
    snapshot: fn() -> Snapshot,
    clock: Clock,
) -> (Headless, Arc<Probe>, MutexGuard<'static, ()>) {
    launch_every(INTERVAL, support_dir, snapshot, clock)
}

fn launch_every(
    interval: Duration,
    support_dir: &Path,
    snapshot: fn() -> Snapshot,
    clock: Clock,
) -> (Headless, Arc<Probe>, MutexGuard<'static, ()>) {
    let config = AppConfig {
        source: Source::Fixture { snapshot },
        support_dir: support_dir.to_path_buf(),
        interval,
        probe: Default::default(),
    };
    let probe = config.probe.clone();
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    let app = common::app_with(config, |_| None);
    let mut engine = common::engine(app, Size::new(px(1480.0), px(930.0)));
    engine.clock = clock;
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    (app, probe, guard)
}

/// An app whose next interval sample is far off, on a manual clock.
fn launch_slow(support_dir: &Path) -> (Headless, Arc<Probe>, MutexGuard<'static, ()>) {
    launch_every(
        Duration::from_secs(30),
        support_dir,
        gtop_model::test_data::snapshot,
        manual_clock(),
    )
}

/// Lets the last sample grow old enough for the sample of a return.
fn age_last_sample(app: &mut Headless) {
    app.wait(Duration::from_secs(1)).unwrap();
}

fn ticks(probe: &Probe) -> u64 {
    probe.ticks.load(Ordering::Acquire)
}

fn set_lifecycle(app: &mut Headless, state: Lifecycle) {
    app.set_environment(&format!("setLifecycle({state:?})"), |environment| {
        environment.lifecycle = state
    })
    .unwrap();
}

/// Lets the app run in real time for `time`.
fn run_for(app: &mut Headless, time: Duration) {
    let end = Instant::now() + time;
    while Instant::now() < end {
        app.wait(Duration::from_millis(50)).unwrap();
    }
}

/// Lets the app run in real time until `done` holds.
fn run_until(app: &mut Headless, what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "{what} never happened");
        app.wait(Duration::from_millis(50)).unwrap();
    }
}

#[test]
fn a_hidden_app_takes_samples_but_shows_none() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(home.path());
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    set_lifecycle(&mut app, Lifecycle::Background);
    let hidden_from = ticks(&probe);
    run_for(&mut app, Duration::from_millis(3500));
    assert_eq!(ticks(&probe), hidden_from, "no sample reaches the views");
}

/// [`QUIET_MIB`] of 777 as the table row and the details write it.
const GROWN: &str = "814.7 MB";

/// The memory of the fixture's fourth process in [`growing_snapshot`], in MiB.
static QUIET_MIB: AtomicU64 = AtomicU64::new(100);

fn growing_snapshot() -> Snapshot {
    let mut snapshot = gtop_model::test_data::snapshot();
    let quiet = Arc::make_mut(&mut snapshot.processes)
        .iter_mut()
        .find(|process| process.pid == 4)
        .expect("PID 4");
    quiet.memory_usage = QUIET_MIB.load(Ordering::Acquire) * 1024 * 1024;
    quiet.memory_footprint = Some(quiet.memory_usage);
    snapshot
}

fn texts_with(app: &Headless, needle: &str) -> usize {
    let screen = app.screen();
    let texts = screen.texts().into_iter();
    texts.filter(|text| text.contains(needle)).count()
}

#[test]
fn the_newest_hidden_sample_shows_once_when_the_app_returns() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch_every(
        Duration::from_secs(30),
        home.path(),
        growing_snapshot,
        manual_clock(),
    );
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    app.press("label:/^quiet PID 4 /").unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    assert_eq!(texts_with(&app, GROWN), 0, "{:?}", app.screen().texts());
    set_lifecycle(&mut app, Lifecycle::Background);
    let hidden_from = ticks(&probe);
    QUIET_MIB.store(777, Ordering::Release);
    hidden_samples(&mut app, &probe, 2);
    assert_eq!(ticks(&probe), hidden_from, "no sample reaches the views");
    assert_eq!(texts_with(&app, GROWN), 0);
    age_last_sample(&mut app);
    app.pause_clock().unwrap();
    set_lifecycle(&mut app, Lifecycle::Active);
    // The first frame of the window: no turn of the app ran since. The table row
    // and the details show the held sample.
    assert_eq!(texts_with(&app, GROWN), 2, "{:?}", app.screen().texts());
    // The held sample, and the one the return asks for.
    run_until(&mut app, "the sample of the return", || {
        ticks(&probe) >= hidden_from + 2
    });
    run_for(&mut app, Duration::from_millis(500));
    assert_eq!(ticks(&probe), hidden_from + 2, "the held sample shows once");
}

#[test]
fn the_time_before_and_after_a_hide_counts_under_its_own_state() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(home.path());
    set_lifecycle(&mut app, Lifecycle::Background);
    run_for(&mut app, Duration::from_millis(200));
    set_lifecycle(&mut app, Lifecycle::Active);
    let row = probe.counters.take(0);
    assert!(row.state_seconds[WindowState::Visible as usize] > 0.0);
    assert!(row.state_seconds[WindowState::Hidden as usize] >= 0.2);
    assert!(row.process_cpu_seconds > 0.0);
}

fn port_reads(probe: &Probe) -> u64 {
    probe.port_reads.load(Ordering::Acquire)
}

fn held(probe: &Probe) -> u64 {
    probe.held.load(Ordering::Acquire)
}

/// Moves a manual clock until the hidden app has held back `samples` more.
fn hidden_samples(app: &mut Headless, probe: &Probe, samples: u64) {
    let target = held(probe) + samples;
    run_until(app, "a hidden sample", || held(probe) >= target);
}

/// The fixture's fourth process, listing port 4321.
const ROW_WITH_PORT: &str = "label:/^quiet PID 4 .* ports 4321$/";

fn open_port(probe: &Probe) {
    probe.fixture_ports.lock().unwrap().insert(4, vec![4321]);
}

/// Waits until `selector` is on screen. With the clock paused no interval passes.
fn until_shown(app: &mut Headless, selector: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while app.screen().count(selector).unwrap() == 0 {
        assert!(Instant::now() < deadline, "{selector} never showed");
        app.wait(Duration::from_millis(50)).unwrap();
    }
}

#[test]
fn a_hidden_app_reads_no_ports_also_with_a_port_search() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) =
        launch_on(home.path(), gtop_model::test_data::snapshot, manual_clock());
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    app.type_text("id:search", ":9999").unwrap();
    run_until(&mut app, "the port reads of the search", || {
        port_reads(&probe) >= 3
    });
    set_lifecycle(&mut app, Lifecycle::Background);
    hidden_samples(&mut app, &probe, 1);
    let hidden_from = port_reads(&probe);
    hidden_samples(&mut app, &probe, 25);
    assert_eq!(port_reads(&probe), hidden_from, "no read while hidden");
}

#[test]
fn a_forced_sample_of_a_hidden_app_reads_no_ports() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) =
        launch_on(home.path(), gtop_model::test_data::snapshot, manual_clock());
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    set_lifecycle(&mut app, Lifecycle::Background);
    hidden_samples(&mut app, &probe, 1);
    app.pause_clock().unwrap();
    let hidden_from = port_reads(&probe);
    // The press may already take the sample, so count from before it.
    let target = held(&probe) + 1;
    app.press_key("r").unwrap();
    run_until(&mut app, "the forced sample", || held(&probe) >= target);
    assert_eq!(port_reads(&probe), hidden_from, "no read while hidden");
}

#[test]
fn a_return_before_any_hidden_sample_reads_the_ports_at_once() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch_slow(home.path());
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    age_last_sample(&mut app);
    app.pause_clock().unwrap();
    set_lifecycle(&mut app, Lifecycle::Background);
    open_port(&probe);
    assert_eq!(held(&probe), 0);
    set_lifecycle(&mut app, Lifecycle::Active);
    until_shown(&mut app, ROW_WITH_PORT);
}

#[test]
fn the_sample_after_the_held_one_has_the_ports_of_the_return() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch_slow(home.path());
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    set_lifecycle(&mut app, Lifecycle::Background);
    hidden_samples(&mut app, &probe, 1);
    age_last_sample(&mut app);
    app.pause_clock().unwrap();
    open_port(&probe);
    set_lifecycle(&mut app, Lifecycle::Active);
    until_shown(&mut app, ROW_WITH_PORT);
}

#[test]
fn a_return_while_the_first_sample_waits_for_the_history_reads_the_ports() {
    let home = tempfile::tempdir().unwrap();
    // The app waits for this lock before it can open the history.
    let lock = rusqlite::Connection::open(home.path().join("history.sqlite")).unwrap();
    lock.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let (mut app, probe, _guard) = launch_slow(home.path());
    until_shown(&mut app, "label:/^quiet PID 4 /");
    app.pause_clock().unwrap();
    set_lifecycle(&mut app, Lifecycle::Background);
    open_port(&probe);
    set_lifecycle(&mut app, Lifecycle::Active);
    assert_eq!(ticks(&probe), 0, "the history is still closed");
    lock.execute_batch("COMMIT").unwrap();
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    app.resume_clock().unwrap();
    age_last_sample(&mut app);
    until_shown(&mut app, ROW_WITH_PORT);
}

/// While set, [`slow_snapshot`] does not return.
static HOLD_SAMPLE: AtomicBool = AtomicBool::new(false);
/// How many samples have waited in [`slow_snapshot`].
static HELD_READS: AtomicU64 = AtomicU64::new(0);

fn slow_snapshot() -> Snapshot {
    if HOLD_SAMPLE.load(Ordering::Acquire) {
        HELD_READS.fetch_add(1, Ordering::Release);
        let deadline = Instant::now() + Duration::from_secs(30);
        while HOLD_SAMPLE.load(Ordering::Acquire) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    gtop_model::test_data::snapshot()
}

#[test]
fn a_return_while_a_sample_is_read_reads_the_ports_after_it() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch_every(
        Duration::from_secs(30),
        home.path(),
        slow_snapshot,
        manual_clock(),
    );
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    set_lifecycle(&mut app, Lifecycle::Background);
    HOLD_SAMPLE.store(true, Ordering::Release);
    run_until(&mut app, "a sample being read", || {
        HELD_READS.load(Ordering::Acquire) >= 1
    });
    app.pause_clock().unwrap();
    open_port(&probe);
    set_lifecycle(&mut app, Lifecycle::Active);
    HOLD_SAMPLE.store(false, Ordering::Release);
    app.resume_clock().unwrap();
    age_last_sample(&mut app);
    until_shown(&mut app, ROW_WITH_PORT);
}

#[test]
fn a_return_while_paused_takes_no_sample_and_reads_no_ports() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) =
        launch_on(home.path(), gtop_model::test_data::snapshot, manual_clock());
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    app.press_key("space").unwrap();
    // Long enough for the loop and the port timer to see the pause.
    app.wait(Duration::from_secs(11)).unwrap();
    app.pause_clock().unwrap();
    set_lifecycle(&mut app, Lifecycle::Background);
    let before = (ticks(&probe), held(&probe), port_reads(&probe));
    set_lifecycle(&mut app, Lifecycle::Active);
    run_for(&mut app, Duration::from_millis(500));
    assert_eq!((ticks(&probe), held(&probe), port_reads(&probe)), before);
}

/// The fixture with one process hot enough to blink its lamp.
fn hot_snapshot() -> Snapshot {
    let mut snapshot = gtop_model::test_data::snapshot();
    Arc::make_mut(&mut snapshot.processes)[0].cpu_usage = 450.0;
    snapshot
}

/// The colors the lamp of the hot process takes within four seconds.
fn lamp_colors(app: &mut Headless) -> usize {
    let lamp = "label:/^rustc PID 1 / >> id:process-lamp";
    let mut colors = std::collections::BTreeSet::new();
    for _ in 0..16 {
        app.wait(Duration::from_millis(250)).unwrap();
        let style = app.screen().view_style(lamp).unwrap().expect("the lamp");
        colors.insert(style.background_color.expect("a background"));
    }
    colors.len()
}

#[test]
fn the_lamp_rests_while_the_app_is_hidden() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch_on(home.path(), hot_snapshot, manual_clock());
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    assert_eq!(lamp_colors(&mut app), 2, "it blinks on screen");
    set_lifecycle(&mut app, Lifecycle::Background);
    assert_eq!(lamp_colors(&mut app), 1, "no timer while hidden");
    set_lifecycle(&mut app, Lifecycle::Active);
    assert_eq!(lamp_colors(&mut app), 2, "it blinks again");
}

fn process_reads(probe: &Probe) -> u64 {
    probe.process_reads.load(Ordering::Acquire)
}

#[test]
fn a_hidden_app_reads_the_processes_every_fifteen_seconds() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch_every(
        Duration::from_secs(3),
        home.path(),
        gtop_model::test_data::snapshot,
        manual_clock(),
    );
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    set_lifecycle(&mut app, Lifecycle::Background);
    hidden_samples(&mut app, &probe, 1);
    let from = process_reads(&probe);
    // A minute of the app's time at its 3 s interval.
    hidden_samples(&mut app, &probe, 20);
    let reads = process_reads(&probe) - from;
    assert!((4..=5).contains(&reads), "{reads} reads for 20 samples");
}

#[test]
fn a_visible_app_reads_the_processes_with_every_sample() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) =
        launch_on(home.path(), gtop_model::test_data::snapshot, manual_clock());
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    run_until(&mut app, "seven samples", || ticks(&probe) >= 7);
    app.pause_clock().unwrap();
    run_for(&mut app, Duration::from_millis(300));
    assert_eq!(process_reads(&probe), ticks(&probe));
}

#[test]
fn a_return_reads_the_processes_at_once() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch_slow(home.path());
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    set_lifecycle(&mut app, Lifecycle::Background);
    hidden_samples(&mut app, &probe, 1);
    age_last_sample(&mut app);
    app.pause_clock().unwrap();
    let (from, shown) = (process_reads(&probe), ticks(&probe));
    set_lifecycle(&mut app, Lifecycle::Active);
    run_until(&mut app, "the sample of the return", || {
        ticks(&probe) >= shown + 2
    });
    assert_eq!(process_reads(&probe), from + 1);
}

#[test]
fn a_forced_sample_of_a_hidden_app_reads_the_processes() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) =
        launch_on(home.path(), gtop_model::test_data::snapshot, manual_clock());
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    set_lifecycle(&mut app, Lifecycle::Background);
    hidden_samples(&mut app, &probe, 1);
    app.pause_clock().unwrap();
    let from = process_reads(&probe);
    let target = held(&probe) + 1;
    app.press_key("r").unwrap();
    run_until(&mut app, "the forced sample", || held(&probe) >= target);
    assert_eq!(process_reads(&probe), from + 1);
}

#[test]
fn a_hidden_app_on_a_long_interval_reads_the_processes_with_every_sample() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch_every(
        Duration::from_secs(30),
        home.path(),
        gtop_model::test_data::snapshot,
        manual_clock(),
    );
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    set_lifecycle(&mut app, Lifecycle::Background);
    let from = (held(&probe), process_reads(&probe));
    hidden_samples(&mut app, &probe, 3);
    app.pause_clock().unwrap();
    run_for(&mut app, Duration::from_millis(300));
    assert_eq!(held(&probe) - from.0, process_reads(&probe) - from.1);
}

#[test]
fn the_first_sample_after_a_pause_reads_the_processes() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) =
        launch_on(home.path(), gtop_model::test_data::snapshot, manual_clock());
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    set_lifecycle(&mut app, Lifecycle::Background);
    hidden_samples(&mut app, &probe, 1);
    app.press_key("space").unwrap();
    app.wait(Duration::from_secs(4)).unwrap();
    app.pause_clock().unwrap();
    let from = process_reads(&probe);
    let target = held(&probe) + 1;
    app.press_key("space").unwrap();
    run_until(&mut app, "the sample after the pause", || {
        held(&probe) >= target
    });
    assert_eq!(process_reads(&probe), from + 1);
}

#[test]
fn a_return_right_after_a_sample_waits_until_it_is_a_second_old() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch_slow(home.path());
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    set_lifecycle(&mut app, Lifecycle::Background);
    hidden_samples(&mut app, &probe, 1);
    app.pause_clock().unwrap();
    let shown = ticks(&probe);
    set_lifecycle(&mut app, Lifecycle::Active);
    run_for(&mut app, Duration::from_millis(500));
    assert_eq!(ticks(&probe), shown + 1, "only the held sample");
    app.resume_clock().unwrap();
    age_last_sample(&mut app);
    run_until(&mut app, "the sample of the return", || {
        ticks(&probe) >= shown + 2
    });
}

#[test]
fn a_pause_reads_the_processes_of_the_samples_before_it() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) =
        launch_on(home.path(), gtop_model::test_data::snapshot, manual_clock());
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    set_lifecycle(&mut app, Lifecycle::Background);
    hidden_samples(&mut app, &probe, 3);
    let from = process_reads(&probe);
    app.press_key("space").unwrap();
    run_until(&mut app, "the read before the pause", || {
        process_reads(&probe) > from
    });
    run_for(&mut app, Duration::from_millis(300));
    assert_eq!(process_reads(&probe), from + 1);
}

/// The runs and sent values of the TSX projections that read what a sample changes.
fn screen_work(probe: &Probe) -> Vec<u64> {
    [
        &probe.frame_projections,
        &probe.palette_projections,
        &probe.details_projections,
        &probe.details_updates,
    ]
    .into_iter()
    .chain(&probe.history_projections)
    .chain(&probe.history_updates)
    .map(|counter| counter.load(Ordering::Acquire))
    .collect()
}

#[test]
fn a_hidden_app_runs_no_projection_of_a_screen() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) =
        launch_on(home.path(), gtop_model::test_data::snapshot, manual_clock());
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    app.press("label:/^quiet PID 4 /").unwrap();
    for (key, screen) in [(None, "LIVE with details"), (Some("1"), "a history span")] {
        if let Some(key) = key {
            app.press_key(key).unwrap();
        }
        let shown = ticks(&probe);
        run_until(&mut app, screen, || ticks(&probe) >= shown + 2);
        set_lifecycle(&mut app, Lifecycle::Background);
        hidden_samples(&mut app, &probe, 2);
        let from = screen_work(&probe);
        // Past a full read of the process table.
        hidden_samples(&mut app, &probe, 20);
        assert_eq!(screen_work(&probe), from, "{screen}");
        set_lifecycle(&mut app, Lifecycle::Active);
    }
    // The counters see the screens that show.
    assert!(screen_work(&probe).iter().filter(|&&runs| runs > 0).count() >= 5);
}

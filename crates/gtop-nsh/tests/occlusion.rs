//! The app while it is in the background (its window hidden, or the screen
//! locked): the samples are taken, but no view updates. The newest sample shows
//! once when the app is in front again.

use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard, atomic::Ordering},
    time::{Duration, Instant, SystemTime},
};

use gtop_core::Snapshot;
use gtop_model::perf::WindowState;
use gtop_nsh::{AppConfig, Probe, Source};
use nsh_core::{Size, platform::Lifecycle, prelude::*, time::Clock};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

/// Short, so a test sees several samples in a few seconds.
const INTERVAL: Duration = Duration::from_secs(1);

/// The config the next `Shell` mounts. One test at a time owns it, through the
/// guard `launch` hands back.
static CONFIG: Mutex<Option<AppConfig>> = Mutex::new(None);
static ONE_APP: Mutex<()> = Mutex::new(());

#[component]
fn Shell() -> impl IntoElement {
    let config = CONFIG.lock().unwrap().clone().expect("a config to mount");
    gtop_nsh::screen(config)
}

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
    let config = AppConfig {
        source: Source::Fixture { snapshot },
        support_dir: support_dir.to_path_buf(),
        interval: INTERVAL,
        probe: Default::default(),
    };
    let probe = config.probe.clone();
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    *CONFIG.lock().unwrap() = Some(config);
    let engine = EngineConfig {
        viewport: Size::new(px(1480.0), px(930.0)),
        clock,
        ..EngineConfig::new(windowed_root::<Shell>())
    };
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    (app, probe, guard)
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

#[test]
fn the_newest_hidden_sample_shows_once_when_the_app_returns() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(home.path());
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    set_lifecycle(&mut app, Lifecycle::Background);
    let hidden_from = ticks(&probe);
    run_for(&mut app, Duration::from_millis(2500));
    assert_eq!(ticks(&probe), hidden_from, "no sample reaches the views");
    set_lifecycle(&mut app, Lifecycle::Active);
    assert_eq!(ticks(&probe), hidden_from + 1, "the held sample shows once");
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

/// Moves a manual clock by `seconds`, one second at a time, so that each timer
/// that comes due runs, and the work it starts has real time to end.
fn pass(app: &mut Headless, seconds: u32) {
    for _ in 0..seconds {
        app.wait(Duration::from_secs(1)).unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn port_reads(probe: &Probe) -> u64 {
    probe.port_reads.load(Ordering::Acquire)
}

#[test]
fn a_hidden_app_reads_no_ports_and_reads_them_at_once_on_return() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) =
        launch_on(home.path(), gtop_model::test_data::snapshot, manual_clock());
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    run_until(&mut app, "a second port read", || port_reads(&probe) >= 2);
    set_lifecycle(&mut app, Lifecycle::Background);
    pass(&mut app, 2);
    let hidden_from = port_reads(&probe);
    pass(&mut app, 35);
    assert_eq!(port_reads(&probe), hidden_from, "no read while hidden");
    set_lifecycle(&mut app, Lifecycle::Active);
    assert_eq!(port_reads(&probe), hidden_from + 1, "read at the return");
}

#[test]
fn the_sample_held_while_hidden_shows_the_ports_of_the_return() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) =
        launch_on(home.path(), gtop_model::test_data::snapshot, manual_clock());
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    set_lifecycle(&mut app, Lifecycle::Background);
    pass(&mut app, 3);
    probe.fixture_ports.lock().unwrap().insert(4, vec![4321]);
    set_lifecycle(&mut app, Lifecycle::Active);
    let row = "label:/^quiet PID 4 .* ports 4321$/";
    assert_eq!(app.screen().count(row).unwrap(), 1);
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

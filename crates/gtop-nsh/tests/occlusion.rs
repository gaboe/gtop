//! The app while it is in the background (its window hidden, or the screen
//! locked): the samples are taken, but no view updates. The newest sample shows
//! once when the app is in front again.

use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard, atomic::Ordering},
    time::{Duration, Instant},
};

use gtop_model::perf::WindowState;
use gtop_nsh::{AppConfig, Probe, Source};
use nsh_core::{Size, platform::Lifecycle, prelude::*};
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
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: gtop_model::test_data::snapshot,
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

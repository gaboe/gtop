//! What the app saves when it quits: the settings still queued and the history
//! the last minute holds, both while the app still runs its quit listeners.
//!
//! The test shell starts the model itself to keep a handle on it: a hidden
//! button edits a setting, and the history store is shared with the test.
//!
//! Every test starts at the first second of a minute, so that all its samples fall in
//! one minute: the only save before the quit is the one of the first sample,
//! and any later sample on disk was saved by the quit.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use gtop_model::{
    format,
    history::History,
    palette::{CpuScale, Settings},
};
use gtop_nsh::{
    AppConfig, AppModel, Source,
    refresh::{self, DEFAULT_INTERVAL},
    screen_with,
};
use nsh_core::{Size, platform::Lifecycle, prelude::*};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

/// The config the next `Shell` mounts, and the history store it hands back.
static CONFIG: Mutex<Option<AppConfig>> = Mutex::new(None);
static HISTORY: Mutex<Option<Arc<Mutex<History>>>> = Mutex::new(None);
static ONE_APP: Mutex<()> = Mutex::new(());
/// While set, the fixture takes a long time to collect its snapshot, as a slow
/// disk or port scan does, before the sample reaches the history.
static SLOW_COLLECTION: AtomicBool = AtomicBool::new(false);
/// Set when a sample is waiting in the slow collection.
static COLLECTING: AtomicBool = AtomicBool::new(false);

fn fixture_snapshot() -> gtop_core::Snapshot {
    if SLOW_COLLECTION.load(Ordering::Acquire) {
        COLLECTING.store(true, Ordering::Release);
        std::thread::sleep(Duration::from_millis(1500));
    }
    gtop_model::test_data::snapshot()
}

#[component]
fn Shell() -> impl IntoElement {
    let config = CONFIG.lock().unwrap().clone().expect("a config to mount");
    let (model, events, settings_events) = AppModel::new(&config);
    refresh::start(&config, &model, events);
    refresh::start_settings_writer(config.support_dir.clone(), settings_events, &model);
    *HISTORY.lock().unwrap() = Some(model.history.clone());
    let edit = model.clone();
    view()
        .flex_1()
        .flex_col()
        .child(
            view()
                .test_id("core-scale")
                .h(px(20.0))
                .on_press(move || edit.edit_settings(|s| s.cpu_scale = CpuScale::Core))
                .child(text("core scale")),
        )
        .child(screen_with(&model, config))
}

struct Run {
    app: Headless,
    support: PathBuf,
    history: Arc<Mutex<History>>,
    probe: Arc<refresh::Probe>,
    _guard: MutexGuard<'static, ()>,
}

fn launch(support: &Path, interval: Duration) -> Run {
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    format::skip_to_next_minute();
    SLOW_COLLECTION.store(false, Ordering::Release);
    COLLECTING.store(false, Ordering::Release);
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: fixture_snapshot,
        },
        support_dir: support.to_path_buf(),
        interval,
        probe: Default::default(),
    };
    let probe = config.probe.clone();
    *CONFIG.lock().unwrap() = Some(config);
    let engine = EngineConfig {
        viewport: Size::new(px(1480.0), px(930.0)),
        ..EngineConfig::new(windowed_root::<Shell>())
    };
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    let history = HISTORY
        .lock()
        .unwrap()
        .take()
        .expect("the shell shares its history");
    Run {
        app,
        support: support.to_path_buf(),
        history,
        probe,
        _guard: guard,
    }
}

impl Run {
    /// Lets the app run in real time until it has taken `ticks` samples.
    fn run_until_ticks(&mut self, ticks: u64) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.probe.ticks.load(std::sync::atomic::Ordering::Acquire) < ticks {
            assert!(Instant::now() < deadline, "{ticks} samples never came");
            self.app.wait(Duration::from_millis(20)).unwrap();
        }
    }
}

/// Waits until nothing but the test holds the history: the engine has dropped
/// the model and no sample is running. The store is then closed.
fn wait_until_closed(history: Arc<Mutex<History>>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Arc::strong_count(&history) > 1 {
        assert!(Instant::now() < deadline, "the history was never released");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The samples the first minute save did not hold are on disk: the first sample
/// has no time behind it, so only a later one adds CPU time.
fn assert_later_samples_saved(support: &Path) {
    let now = format::now() as u64;
    let history = History::open(
        &support.join("history.sqlite"),
        &support.join("history.json"),
        now,
    )
    .expect("the history is closed after the quit");
    let view = history.view(1, now).unwrap();
    assert!(
        view.total_cpu > 0.0,
        "the samples after the first minute save were lost: {:?}",
        view.rows
    );
}

#[test]
fn a_setting_changed_just_before_quit_is_saved_at_quit() {
    let home = tempfile::tempdir().unwrap();
    let mut run = launch(&home.path().join("gtop-nsh"), DEFAULT_INTERVAL);
    run.app.press("id:core-scale").unwrap();
    let palette = run.support.join("palette.json");
    // The app quits with no time given to the writer.
    drop(run.app);
    assert_eq!(Settings::load_from(&palette).cpu_scale, CpuScale::Core);
}

#[test]
fn a_quit_without_an_edit_leaves_an_unreadable_settings_file_alone() {
    let home = tempfile::tempdir().unwrap();
    let support = home.path().join("gtop-nsh");
    std::fs::create_dir_all(&support).unwrap();
    let palette = support.join("palette.json");
    std::fs::write(&palette, "{ not settings").unwrap();
    let mut run = launch(&support, DEFAULT_INTERVAL);
    run.run_until_ticks(1);
    drop(run.app);
    assert_eq!(std::fs::read_to_string(&palette).unwrap(), "{ not settings");
}

#[test]
fn the_history_is_saved_at_quit_while_a_reader_holds_it() {
    let home = tempfile::tempdir().unwrap();
    let mut run = launch(&home.path().join("gtop-nsh"), Duration::from_millis(200));
    // The first sample saves its minute; the ones after it only record.
    run.run_until_ticks(4);
    let reader = run.history.clone();
    let (holding, held_signal) = mpsc::channel();
    let held = std::thread::spawn(move || {
        let _held = reader.lock().unwrap();
        holding.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(60));
    });
    held_signal.recv().unwrap();
    drop(run.app);
    held.join().unwrap();
    wait_until_closed(run.history);
    assert_later_samples_saved(&run.support);
}

#[test]
fn the_history_is_saved_at_quit_while_a_sample_is_still_being_collected() {
    let home = tempfile::tempdir().unwrap();
    let mut run = launch(&home.path().join("gtop-nsh"), Duration::from_millis(200));
    run.run_until_ticks(4);
    SLOW_COLLECTION.store(true, Ordering::Release);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !COLLECTING.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "no sample was collecting");
        run.app.wait(Duration::from_millis(20)).unwrap();
    }
    // The collection runs far longer than the quit waits for it.
    drop(run.app);
    wait_until_closed(run.history);
    assert_later_samples_saved(&run.support);
}

/// A hidden app with three samples since its last read of the processes.
fn hidden_run(support: &Path) -> Run {
    let mut run = launch(support, Duration::from_millis(200));
    run.run_until_ticks(2);
    run.app
        .set_environment("hide", |environment| {
            environment.lifecycle = Lifecycle::Background
        })
        .unwrap();
    let held = run.probe.held.load(Ordering::Acquire);
    let deadline = Instant::now() + Duration::from_secs(30);
    while run.probe.held.load(Ordering::Acquire) < held + 5 {
        assert!(Instant::now() < deadline, "no hidden sample");
        run.app.wait(Duration::from_millis(20)).unwrap();
    }
    run
}

/// The CPU seconds of the processes in the history, saved or not.
fn process_seconds(history: &History) -> f64 {
    let view = history.view(1, format::now() as u64).unwrap();
    view.rows.iter().map(|(_, total)| total.cpu_seconds).sum()
}

#[test]
fn the_last_read_of_the_processes_reaches_the_history_at_quit() {
    let home = tempfile::tempdir().unwrap();
    let run = hidden_run(&home.path().join("gtop-nsh"));
    let before = process_seconds(&run.history.lock().unwrap());
    let reads = run.probe.process_reads.load(Ordering::Acquire);
    drop(run.app);
    wait_until_closed(run.history);
    assert_eq!(run.probe.process_reads.load(Ordering::Acquire), reads + 1);
    let now = format::now() as u64;
    let history = History::open(
        &run.support.join("history.sqlite"),
        &run.support.join("history.json"),
        now,
    )
    .unwrap();
    // The fixture's rows use 5.1 cores, and the hidden samples cover a second.
    let after = process_seconds(&history);
    assert!(after > before + 2.0, "{before} {after}");
}

#[test]
fn a_read_that_blocks_at_quit_loses_nothing_of_the_unsaved_minute() {
    let home = tempfile::tempdir().unwrap();
    let run = hidden_run(&home.path().join("gtop-nsh"));
    SLOW_COLLECTION.store(true, Ordering::Release);
    drop(run.app);
    // Read while the last read still blocks, as after the process has ended. The
    // store is still open, so the file is read as SQLite.
    let saved: f64 = rusqlite::Connection::open(run.support.join("history.sqlite"))
        .unwrap()
        .query_row("SELECT TOTAL(cpu_seconds) FROM process", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert!(saved > 0.0, "the unsaved minute was lost");
    wait_until_closed(run.history);
}

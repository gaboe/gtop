//! A change a meter or bar shows draws it; a sample that changes only what none
//! can show draws none again.
//! Each test counts the drawings of the whole process, so they take turns.
//! The full app needs the bundle: `(cd crates/gtop-nsh && nsh build)`.

mod common;

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use gtop_core::Snapshot;
use gtop_model::test_data;
use gtop_nsh::{AppConfig, AppModel, Source, processes, tsx::HistoryPart, vfd};
use nsh_core::{Size, prelude::*, time::Clock};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

/// The samples after a change, which draw nothing.
const QUIET: u64 = 4;
/// The samples of the table test: the first change and then the quiet ones.
const SAMPLES: u32 = 1 + QUIET as u32;

static GIVEN: AtomicU32 = AtomicU32::new(0);
static ONE_APP: Mutex<()> = Mutex::new(());
static SUPPORT: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);

/// From the first tick every process uses 20 percent more, and a little more at
/// each one after, too little for its bar or its text to show.
fn snapshot_at(tick: u32) -> Snapshot {
    let mut snapshot = test_data::snapshot();
    *Arc::make_mut(&mut snapshot.processes) = (1..=20)
        .map(|pid| {
            let more = if tick > 0 { 20. } else { 0. };
            let cpu = pid as f32 * 4. + 0.3 + more + tick as f32 / 1000.;
            test_data::process(pid, &format!("proc{pid:02}"), cpu)
        })
        .collect();
    snapshot
}

#[component]
fn Table() -> impl IntoElement {
    let support = SUPPORT.lock().unwrap().clone().expect("a support folder");
    let (model, _wake, _settings) = AppModel::new(&AppConfig {
        source: Source::Fixture {
            snapshot: || snapshot_at(0),
        },
        support_dir: support,
        interval: Duration::from_secs(60),
        probe: Default::default(),
    });
    model.snapshot.set(Some(Arc::new(snapshot_at(0))));
    spawn(async move {
        for tick in 1..=SAMPLES {
            timer(Duration::from_millis(300)).await;
            model.snapshot.set(Some(Arc::new(snapshot_at(tick))));
            GIVEN.store(tick, Ordering::SeqCst);
        }
    });
    view()
        .w(px(1100.0))
        .h(px(700.0))
        .flex_col()
        .child(processes::processes(&model))
}

/// The samples the full app read.
static READS: AtomicU32 = AtomicU32::new(0);

/// How far the full app's machine has changed: 1 moves its cores, 2 also doubles
/// its memory.
static CHANGE: AtomicU32 = AtomicU32::new(0);

/// A sample whose bytes move by too little for a bar to show, over a machine
/// changed as [`CHANGE`] says. Both changes keep every total and share, so that the
/// first draws the core bars alone and the second the history tape alone.
fn full_sample() -> Snapshot {
    let tick = u64::from(READS.fetch_add(1, Ordering::SeqCst));
    let change = CHANGE.load(Ordering::SeqCst);
    let mut snapshot = snapshot_at(0);
    let stats = &mut snapshot.stats;
    stats.cpu_usage = vec![42.; 8];
    if change >= 1 {
        stats.cpu_usage = [[20.; 4], [64.; 4]].concat();
    }
    if change >= 2 {
        stats.memory_total *= 2;
        stats.memory_used *= 2;
    }
    stats.memory_used += tick * 4096;
    stats.disk_used_bytes += tick * 4096;
    snapshot
}

#[test]
fn the_tower_and_the_history_strip_draw_for_a_change_and_not_for_an_equal_sample() {
    let _one = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    // The history strip reads the store once a minute: none passes here.
    gtop_model::format::stop_clock(1_800_000_000);
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: full_sample,
        },
        support_dir: home.path().to_path_buf(),
        interval: Duration::from_secs(1),
        probe: Default::default(),
    };
    let probe = config.probe.clone();
    let app = common::app_with(config, |_| None);
    let mut engine = common::engine(app, Size::new(px(1480.0), px(930.0)));
    engine.clock = Clock::manual(SystemTime::UNIX_EPOCH);
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    // The drawings made while the app takes `samples` more of them.
    let mut drawings = |samples: u64| {
        let before = vfd::DRAWINGS.load(Ordering::Relaxed);
        let end = probe.ticks.load(Ordering::Acquire) + samples;
        let deadline = Instant::now() + Duration::from_secs(30);
        while probe.ticks.load(Ordering::Acquire) < end {
            assert!(Instant::now() < deadline, "sample {end} never came");
            app.wait(Duration::from_millis(100)).unwrap();
        }
        app.wait(Duration::from_millis(100)).unwrap();
        vfd::DRAWINGS.load(Ordering::Relaxed) - before
    };
    // The strip's first value is empty, its second holds the history read, which
    // lands at its own pace.
    let read = &probe.history_updates[HistoryPart::Live as usize];
    let deadline = Instant::now() + Duration::from_secs(30);
    while read.load(Ordering::Acquire) < 2 {
        assert!(Instant::now() < deadline, "the history was never read");
        drawings(1);
    }
    drawings(2);
    for (change, drawn) in [(1, "the core bars"), (2, "the history tape")] {
        CHANGE.store(change, Ordering::SeqCst);
        assert!(drawings(2) > 0, "{drawn} did not draw");
        assert_eq!(drawings(QUIET), 0, "after {drawn}");
    }
}

#[test]
fn a_cpu_change_within_a_segment_draws_no_meter() {
    let _one = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    *SUPPORT.lock().unwrap() = Some(home.path().join("gtop-nsh"));
    let mut engine = EngineConfig {
        viewport: Size::new(px(1100.0), px(700.0)),
        ..EngineConfig::new(windowed_root::<Table>())
    };
    // The samples come only as the test waits, however slow the machine is.
    engine.clock = Clock::manual(SystemTime::UNIX_EPOCH);
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    app.wait(Duration::from_millis(100)).unwrap();
    assert_eq!(GIVEN.load(Ordering::SeqCst), 0, "the first sample only");
    let first = vfd::DRAWINGS.load(Ordering::Relaxed);
    assert!(first >= 20, "{first} meters drawn for 20 rows");
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut until = |tick: u32| {
        while GIVEN.load(Ordering::SeqCst) < tick {
            assert!(Instant::now() < deadline, "sample {tick} never came");
            app.wait(Duration::from_millis(50)).unwrap();
        }
        app.wait(Duration::from_millis(100)).unwrap();
        vfd::DRAWINGS.load(Ordering::Relaxed)
    };
    let changed = until(1);
    assert!(changed > first, "the changed rows did not draw");
    assert_eq!(until(SAMPLES) - changed, 0, "the samples after the change");
}

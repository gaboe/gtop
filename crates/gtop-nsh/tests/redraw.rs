//! A sample that changes only what no meter or bar can show draws none again.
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
use gtop_nsh::{AppConfig, AppModel, Source, processes, vfd};
use nsh_core::{Size, prelude::*, time::Clock};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

const SAMPLES: u32 = 4;

static GIVEN: AtomicU32 = AtomicU32::new(0);
static ONE_APP: Mutex<()> = Mutex::new(());
static SUPPORT: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);

/// Every process uses a little more at each sample, too little for its bar or its
/// text to show.
fn snapshot_at(tick: u32) -> Snapshot {
    let mut snapshot = test_data::snapshot();
    *Arc::make_mut(&mut snapshot.processes) = (1..=20)
        .map(|pid| {
            let cpu = pid as f32 * 4. + 0.3 + tick as f32 / 1000.;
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

/// A sample whose numbers all move by too little for a bar to show.
fn barely_moved() -> Snapshot {
    let tick = u64::from(READS.fetch_add(1, Ordering::SeqCst));
    let mut snapshot = snapshot_at(0);
    let stats = &mut snapshot.stats;
    stats.cpu_usage = vec![42. + tick as f32 / 1000.; 8];
    stats.memory_used += tick * 4096;
    stats.disk_used_bytes += tick * 4096;
    snapshot
}

#[test]
fn a_sample_that_moves_no_bar_draws_nothing_in_the_tower_and_the_history_strip() {
    let _one = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    // The history strip reads the store once a minute: none passes here.
    gtop_model::format::stop_clock(1_800_000_000);
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: barely_moved,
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
    let mut until = |ticks: u64| {
        let deadline = Instant::now() + Duration::from_secs(30);
        while probe.ticks.load(Ordering::Acquire) < ticks {
            assert!(Instant::now() < deadline, "sample {ticks} never came");
            app.wait(Duration::from_millis(100)).unwrap();
        }
        app.wait(Duration::from_millis(100)).unwrap();
    };
    // The first reads, such as that of the history, land at their own pace: the
    // run of quiet samples starts when they are in.
    let (mut quiet, mut drawn) = (0, 0);
    for tick in 1..=40 {
        until(tick);
        let now = vfd::DRAWINGS.load(Ordering::Relaxed);
        quiet = if now == drawn { quiet + 1 } else { 0 };
        drawn = now;
        if quiet == SAMPLES {
            return;
        }
    }
    panic!("no {SAMPLES} samples in a row drew nothing: {drawn} drawings in 40");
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
    let drawn = vfd::DRAWINGS.load(Ordering::Relaxed);
    assert!(drawn >= 20, "{drawn} meters drawn for 20 rows");
    let deadline = Instant::now() + Duration::from_secs(30);
    while GIVEN.load(Ordering::SeqCst) < SAMPLES {
        assert!(Instant::now() < deadline, "the last sample never came");
        app.wait(Duration::from_millis(50)).unwrap();
    }
    app.wait(Duration::from_millis(100)).unwrap();
    assert_eq!(vfd::DRAWINGS.load(Ordering::Relaxed) - drawn, 0);
}

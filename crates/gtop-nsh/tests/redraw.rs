//! A sample that changes only what no meter or bar can show draws none again.
//! Each test counts the drawings of the whole process, so they take turns.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use gtop_core::Snapshot;
use gtop_model::test_data;
use gtop_nsh::{AppConfig, AppModel, Source, processes, vfd};
use nsh_core::{Size, prelude::*};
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

#[test]
fn a_cpu_change_within_a_segment_draws_no_meter() {
    let _one = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    *SUPPORT.lock().unwrap() = Some(home.path().join("gtop-nsh"));
    let engine = EngineConfig {
        viewport: Size::new(px(1100.0), px(700.0)),
        ..EngineConfig::new(windowed_root::<Table>())
    };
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

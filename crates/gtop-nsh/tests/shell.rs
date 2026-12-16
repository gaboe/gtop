//! The app shell run headless on the fixture source: the refresh loop ticks
//! with the interval, the files land in the support folder only, the root has
//! its three slots, and the five fonts answer.

use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard, atomic::Ordering},
    time::{Duration, Instant},
};

use gtop_nsh::{AppConfig, Probe, Source, refresh::DEFAULT_INTERVAL};
use nsh_core::{Size, prelude::*};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

/// The config the next `Shell` mounts. A `Shell` may mount after `launch` returns,
/// so one test at a time owns it, through the guard `launch` hands back.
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
        interval: DEFAULT_INTERVAL,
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

/// Lets the app run in real time until `done` holds. `Headless::wait_until` only
/// looks again when the app renders, and nothing renders while the shell has no
/// view that reads the probe.
fn run_until(app: &mut Headless, what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "{what} never happened");
        app.wait(Duration::from_millis(50)).unwrap();
    }
}

fn wait_for_file(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !path.exists() {
        assert!(Instant::now() < deadline, "{path:?} never appeared");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn eleven_seconds_give_three_more_ticks_and_the_files_stay_in_the_support_folder() {
    let home = tempfile::tempdir().unwrap();
    let support = home.path().join("gtop-nsh");
    let (mut app, probe, _guard) = launch(&support);
    run_until(&mut app, "the first sample", || ticks(&probe) >= 1);
    let first = ticks(&probe);
    // Not nine seconds: each tick lands a few ms of app time late, so the third
    // lands just after 9 s, and a fourth cannot come before 12 s.
    app.wait(Duration::from_secs(11)).unwrap();
    assert_eq!(
        ticks(&probe) - first,
        3,
        "ticks after the first: {first} then {}",
        ticks(&probe)
    );

    wait_for_file(&support.join("history.sqlite"));
    wait_for_file(&support.join("now.json"));
    wait_for_file(&support.join("perf.sqlite"));
    let top: Vec<_> = std::fs::read_dir(home.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(top, ["gtop-nsh"], "files outside the support folder");
}

#[test]
fn the_root_has_the_tower_main_and_side_slots_in_the_layout_of_the_plan() {
    let home = tempfile::tempdir().unwrap();
    let (app, probe, _guard) = launch(&home.path().join("gtop-nsh"));
    let screen = app.screen();
    for id in ["root", "tower", "main"] {
        assert_eq!(screen.count(&format!("id:{id}")).unwrap(), 1, "{id}");
    }
    // NSH gap: the headless screen leaves out a view with no area, and the side
    // slot has none until a panel fills it. Its place shows in the layout.
    assert_eq!(screen.count("id:side").unwrap(), 0);
    let bounds = |id: &str| screen.layout(&format!("id:{id}")).unwrap().unwrap().bounds;
    let (tower, main) = (bounds("tower"), bounds("main"));
    assert_eq!((tower.origin.x.0, tower.size.width.0), (10.0, 300.0));
    assert_eq!(main.origin.x.0, 10.0 + 300.0 + 8.0);
    // The empty side slot still takes its gap: window - padding - tower - two gaps.
    assert_eq!(main.size.width.0, 1480.0 - 2.0 * 10.0 - 300.0 - 2.0 * 8.0);
    assert_eq!(tower.origin.y.0, 10.0);

    let (_, content) = probe.first_layout.lock().unwrap().expect("a first layout");
    assert_eq!(content, (1480.0, 930.0));
}

#[test]
fn the_five_bundled_fonts_answer_and_the_probe_records_when() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(&home.path().join("gtop-nsh"));
    run_until(&mut app, "the fonts' answers", || {
        probe.fonts.lock().unwrap().is_some()
    });
    let (answered_at, families) = probe.fonts.lock().unwrap().clone().unwrap();
    let families = families.unwrap();
    assert_eq!(families.len(), 5, "{families:?}");
    let (laid_out_at, _) = probe.first_layout.lock().unwrap().unwrap();
    println!(
        "E8: register_font answered {} the first layout ({families:?})",
        if answered_at <= laid_out_at {
            "before"
        } else {
            "after"
        }
    );
}

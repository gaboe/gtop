//! A kill confirmed while the sampler is paused follows the process
//! out: the one sample comes when the process
//! is gone, however long that takes. Each kill follows only its own process.

use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard, atomic::Ordering},
    time::{Duration, Instant},
};

use gtop_core::Snapshot;
use gtop_model::{model::ProcessKey, test_data};
use gtop_nsh::{
    AppConfig, AppModel, Source,
    details::{
        fixture_exit_delay, fixture_exited, fixture_kills, fixture_reset, fixture_stop_polls,
    },
    refresh::{self, DEFAULT_INTERVAL},
    screen_with,
};
use nsh_core::{
    Size,
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

static CONFIG: Mutex<Option<AppConfig>> = Mutex::new(None);
static ONE_APP: Mutex<()> = Mutex::new(());

/// The test snapshot without the processes a kill took out.
fn snapshot() -> Snapshot {
    let mut snapshot = test_data::snapshot();
    Arc::make_mut(&mut snapshot.processes)
        .retain(|process| !fixture_exited(ProcessKey::from(process)));
    snapshot
}

#[component]
fn Shell() -> impl IntoElement {
    let config = CONFIG.lock().unwrap().clone().expect("a config to mount");
    let (model, events, settings_events) = AppModel::new(&config);
    refresh::start(&config, &model, events);
    refresh::start_settings_writer(config.support_dir.clone(), settings_events, &model);
    let ticks = model.ticks;
    view()
        .flex_1()
        .flex_col()
        .child(text(move || format!("ticks={}", ticks.get())))
        .child(screen_with(&model, config))
}

fn launch(support: &Path) -> (Headless, MutexGuard<'static, ()>) {
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    *CONFIG.lock().unwrap() = Some(AppConfig {
        source: Source::Fixture { snapshot },
        support_dir: support.to_path_buf(),
        interval: DEFAULT_INTERVAL,
        probe: Default::default(),
    });
    let mut engine = EngineConfig {
        viewport: Size::new(px(1480.0), px(930.0)),
        ..EngineConfig::new(windowed_root::<Shell>())
    };
    engine.environment.os = Os::MacOs;
    engine.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    app.answer_dialogs_myself();
    (app, guard)
}

fn ticks(app: &Headless) -> u64 {
    app.screen()
        .texts()
        .iter()
        .find_map(|text| text.strip_prefix("ticks=")?.parse().ok())
        .expect("the ticks probe")
}

/// Puts the fixture back as it was when the test ends.
struct Fixture;

impl Drop for Fixture {
    fn drop(&mut self) {
        fixture_reset();
    }
}

#[test]
fn a_paused_kill_waits_for_a_slow_exit_and_then_takes_one_sample() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _guard) = launch(&home.path().join("gtop-nsh"));
    let _fixture = Fixture;
    fixture_reset();
    app.wait_for("label:/^cargo PID /").unwrap();
    // The process stays 3 seconds: twice the 30 checks of 50 ms the wait made before.
    *fixture_exit_delay().lock().unwrap() = Duration::from_secs(3);
    app.press_key("space").unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    let before = ticks(&app);
    app.press_key("x").unwrap();
    app.press_key("y").unwrap();
    app.wait(Duration::from_millis(2300)).unwrap();
    assert!(
        !fixture_kills().lock().unwrap().is_empty(),
        "the kill went out"
    );
    assert_eq!(
        ticks(&app),
        before,
        "no sample while the process is still there"
    );
    // The wait now checks once a second, later on a busy machine.
    let deadline = Instant::now() + Duration::from_secs(30);
    while ticks(&app) == before {
        assert!(Instant::now() < deadline, "no sample after the exit");
        app.wait(Duration::from_millis(50)).unwrap();
    }
    assert_eq!(ticks(&app), before + 1, "one sample once it is gone");
    app.wait(Duration::from_millis(500)).unwrap();
    assert_eq!(ticks(&app), before + 1, "and no more");
}

fn shown(app: &Headless, pid: u32) -> bool {
    app.screen()
        .count(&format!("label:/^rustc PID {pid} /"))
        .unwrap()
        > 0
}

#[test]
fn a_second_kill_does_not_stop_the_follow_of_the_first() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _guard) = launch(&home.path().join("gtop-nsh"));
    let _fixture = Fixture;
    fixture_reset();
    app.wait_for("label:/^cargo PID /").unwrap();
    app.press_key("space").unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    let before = ticks(&app);
    // A (the first row, PID 1) leaves slowly; B (the next one, PID 2) at once.
    *fixture_exit_delay().lock().unwrap() = Duration::from_millis(1500);
    for key in ["x", "y"] {
        app.press_key(key).unwrap();
        app.wait(Duration::from_millis(100)).unwrap();
    }
    *fixture_exit_delay().lock().unwrap() = Duration::ZERO;
    for key in ["j", "x", "y"] {
        app.press_key(key).unwrap();
        app.wait(Duration::from_millis(100)).unwrap();
    }
    let pids: Vec<u32> = fixture_kills()
        .lock()
        .unwrap()
        .iter()
        .map(|k| k.pid)
        .collect();
    assert_eq!(pids, [1, 2], "both kills went out");
    app.wait(Duration::from_millis(300)).unwrap();
    assert!(shown(&app, 1), "A is still there");
    assert!(!shown(&app, 2), "B left and its sample came");
    app.wait(Duration::from_millis(2500)).unwrap();
    assert!(!shown(&app, 1), "A left and its sample came");
    assert!(!shown(&app, 2));
    assert!(ticks(&app) - before <= 2, "one sample for each exit");
}

#[test]
fn a_paused_kill_polls_every_50_ms_at_first_and_once_a_second_after_that() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _guard) = launch(&home.path().join("gtop-nsh"));
    let _fixture = Fixture;
    fixture_reset();
    app.wait_for("label:/^cargo PID /").unwrap();
    app.press_key("space").unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    *fixture_exit_delay().lock().unwrap() = Duration::from_secs(5);
    app.press_key("x").unwrap();
    app.press_key("y").unwrap();
    app.wait(Duration::from_millis(4000)).unwrap();
    let polls = fixture_stop_polls().load(Ordering::SeqCst);
    // 30 polls in the first 1.5 s, then about one a second: the 50 ms poll would be 80.
    assert!((30..=40).contains(&polls), "{polls} polls in 4 s");
}

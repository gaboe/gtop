//! The hidden app on the machine itself: how often it really reads the process table.

use std::{
    sync::{Arc, Mutex, OnceLock, atomic::Ordering},
    time::{Duration, Instant, SystemTime},
};

use gtop_core::AppState;
use gtop_nsh::{AppConfig, AppModel, Source, refresh, screen_with};
use nsh_core::{Size, platform::Lifecycle, prelude::*, time::Clock};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

static CONFIG: Mutex<Option<AppConfig>> = Mutex::new(None);
static CORE: Mutex<Option<Arc<OnceLock<AppState>>>> = Mutex::new(None);

#[component]
fn Shell() -> impl IntoElement {
    let config = CONFIG.lock().unwrap().clone().expect("a config to mount");
    let (model, events, _settings_events) = AppModel::new(&config);
    refresh::start(&config, &model, events);
    *CORE.lock().unwrap() = Some(model.core.clone());
    screen_with(&model, config)
}

#[test]
fn a_hidden_app_reads_the_table_of_the_machine_less_often_than_it_samples() {
    let home = tempfile::tempdir().unwrap();
    let config = AppConfig {
        source: Source::System,
        support_dir: home.path().join("gtop-nsh"),
        interval: Duration::from_secs(1),
        probe: Default::default(),
    };
    let probe = config.probe.clone();
    *CONFIG.lock().unwrap() = Some(config);
    let engine = EngineConfig {
        viewport: Size::new(px(1480.0), px(930.0)),
        clock: Clock::manual(SystemTime::UNIX_EPOCH),
        ..EngineConfig::new(windowed_root::<Shell>())
    };
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    let core = CORE
        .lock()
        .unwrap()
        .take()
        .expect("the shell shares its core");
    let run_until = |app: &mut Headless, done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !done() {
            assert!(Instant::now() < deadline, "no sample");
            app.wait(Duration::from_millis(50)).unwrap();
        }
    };
    run_until(&mut app, &|| probe.ticks.load(Ordering::Acquire) >= 1);
    app.set_environment("hide", |environment| {
        environment.lifecycle = Lifecycle::Background
    })
    .unwrap();
    let held = || probe.held.load(Ordering::Acquire);
    run_until(&mut app, &|| held() >= 1);
    let reads = || core.get().expect("the machine's state").table_reads();
    let (from, before) = (held(), reads());
    run_until(&mut app, &|| held() >= from + 10);
    let read = reads() - before;
    assert!(read <= 1, "{read} reads of the table for 10 samples");
}

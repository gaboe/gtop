//! The hidden app on the machine itself: how often it really reads the process table.

mod common;

use std::{
    sync::{Arc, Mutex, OnceLock, atomic::Ordering},
    time::{Duration, Instant, SystemTime},
};

use gtop_core::AppState;
use gtop_model::refresh::HIDDEN_PROCESS_INTERVAL;
use gtop_nsh::{AppConfig, Source};
use nsh_core::{Size, platform::Lifecycle, prelude::*, time::Clock};
use nsh_testing::Headless;

static CORE: Mutex<Option<Arc<OnceLock<AppState>>>> = Mutex::new(None);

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
    let app = common::app_with(config, |model| {
        *CORE.lock().unwrap() = Some(model.core.clone());
        None
    });
    let mut engine = common::engine(app, Size::new(px(1480.0), px(930.0)));
    let clock = Clock::manual(SystemTime::UNIX_EPOCH);
    engine.clock = clock.clone();
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    let core = CORE
        .lock()
        .unwrap()
        .take()
        .expect("the setup shares the core");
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
    let (from, before, started) = (held(), reads(), clock.now());
    run_until(&mut app, &|| held() >= from + 10);
    let (read, samples) = (reads() - before, held() - from);
    // The app's clock runs on while a sample is read, so ten samples can take
    // longer than one interval of the table.
    let passed = clock.now().duration_since(started);
    let due = 1 + passed.as_secs() / HIDDEN_PROCESS_INTERVAL.as_secs();
    assert!(
        read <= due && read < samples,
        "{read} reads of the table for {samples} samples in {passed:?}"
    );
}

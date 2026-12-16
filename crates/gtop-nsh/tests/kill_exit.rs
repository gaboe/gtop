//! A kill confirmed while the sampler is paused follows the process out, as the
//! GPUI app does (`crates/gtop/src/main.rs`): the one sample comes when the process
//! is gone, however long that takes.

use std::{
    path::Path,
    sync::{Mutex, MutexGuard},
    time::Duration,
};

use gtop_model::test_data;
use gtop_nsh::{
    AppConfig, AppModel, Source,
    details::{fixture_exit_delay, fixture_kills},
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
        source: Source::Fixture {
            snapshot: test_data::snapshot,
        },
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

/// Puts the fixture's exit delay back when the test ends.
struct ExitDelay;

impl Drop for ExitDelay {
    fn drop(&mut self) {
        *fixture_exit_delay().lock().unwrap() = Duration::ZERO;
    }
}

#[test]
fn a_paused_kill_waits_for_a_slow_exit_and_then_takes_one_sample() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _guard) = launch(&home.path().join("gtop-nsh"));
    let _delay = ExitDelay;
    app.wait_for("label:/^cargo PID /").unwrap();
    fixture_kills().lock().unwrap().clear();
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
    app.wait(Duration::from_millis(1500)).unwrap();
    assert_eq!(ticks(&app), before + 1, "one sample once it is gone");
    app.wait(Duration::from_millis(500)).unwrap();
    assert_eq!(ticks(&app), before + 1, "and no more");
}

//! The COMMAND displays follow the list: a process that leaves it takes its display
//! (and its trace) with it, at the sample that no longer lists it.

use std::{
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gtop_core::Snapshot;
use gtop_model::test_data;
use gtop_nsh::{
    AppConfig, AppModel, Source,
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
/// Whether the fixture lists only its first process.
static ONLY_FIRST: AtomicBool = AtomicBool::new(false);

fn snapshot() -> Snapshot {
    let mut snapshot = test_data::snapshot();
    if ONLY_FIRST.load(Ordering::SeqCst) {
        Arc::make_mut(&mut snapshot.processes).truncate(1);
    }
    snapshot
}

#[component]
fn Shell() -> impl IntoElement {
    let config = CONFIG.lock().unwrap().clone().expect("a config to mount");
    let (model, events, settings_events) = AppModel::new(&config);
    refresh::start(&config, &model, events);
    refresh::start_settings_writer(config.support_dir.clone(), settings_events, &model);
    let (ticks, commands) = (model.ticks, model.commands.clone());
    view()
        .flex_1()
        .flex_col()
        .child(text(move || {
            let _ = ticks.get();
            format!("displays={}", commands.borrow().len())
        }))
        .child(screen_with(&model, config))
}

fn launch(support: &Path) -> (Headless, MutexGuard<'static, ()>) {
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    ONLY_FIRST.store(false, Ordering::SeqCst);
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
    (app, guard)
}

fn displays(app: &Headless) -> usize {
    app.screen()
        .texts()
        .iter()
        .find_map(|text| text.strip_prefix("displays=")?.parse().ok())
        .expect("the displays probe")
}

#[test]
fn a_process_that_left_the_list_takes_its_display_with_it() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _guard) = launch(&home.path().join("gtop-nsh"));
    app.wait_for("label:/^cargo PID /").unwrap();
    settle(&mut app, 4, "a display for each row in view");
    ONLY_FIRST.store(true, Ordering::SeqCst);
    settle(&mut app, 1, "only the display of the process still listed");
}

/// Takes samples (the R key) until the probe shows `count` displays: the probe
/// reads the number when a sample lands.
fn settle(app: &mut Headless, count: usize, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while displays(app) != count {
        assert!(
            Instant::now() < deadline,
            "{what}: {} displays stored",
            displays(app)
        );
        app.press_key("r").unwrap();
        app.wait(Duration::from_millis(300)).unwrap();
    }
}

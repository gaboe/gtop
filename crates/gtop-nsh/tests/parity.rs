//! The GPUI app's two gui_check scripts (crates/gtop/tests/gui_check/main-screen.json
//! and scroll-table.json), step by step in the NSH app, headless on the fixture
//! source. Each step names the GPUI selector and the NSH one it maps to.
//!
//! | GPUI step | NSH step |
//! | --- | --- |
//! | wait_for id:process-rows | wait_for id:process-rows |
//! | press id:view-1h, wait_for id:history-table | same ids |
//! | press id:view-live | same id |
//! | press id:row-1000 | press label:/^proc1000 PID 1000 / (a list row has no id per pid) |
//! | wait_for id:kill | wait_for id:kill |
//! | tree details / settings / history | the texts and ids of the same regions |
//! | png | not possible headless: Painter::render answers ERR_FEATURE_UNAVAILABLE |
//! | press id:close-details, id:settings, id:close-settings | same ids |
//! | scroll id:process-rows 0 100 and 0 -100 | scroll id:process-rows 100 and -100 |

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use gtop_core::Snapshot;
use gtop_model::test_data;
use gtop_nsh::{AppConfig, Source, refresh::DEFAULT_INTERVAL, screen};
use nsh_core::{
    Points, Size,
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

static CONFIG: Mutex<Option<AppConfig>> = Mutex::new(None);
static ONE_APP: Mutex<()> = Mutex::new(());

/// The first process of the script's fixture is pid 1000, as in the GPUI check.
fn snapshot() -> Snapshot {
    let mut snapshot = test_data::snapshot();
    snapshot.processes = Arc::new(
        (0..80)
            .map(|i| test_data::process(1000 + i, &format!("proc{}", 1000 + i), 90.0 - i as f32))
            .collect(),
    );
    snapshot
}

#[component]
fn Shell() -> impl IntoElement {
    let config = CONFIG.lock().unwrap().clone().expect("a config to mount");
    screen(config)
}

fn launch(dir: &std::path::Path) -> (Headless, std::sync::MutexGuard<'static, ()>) {
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    *CONFIG.lock().unwrap() = Some(AppConfig {
        source: Source::Fixture { snapshot },
        support_dir: dir.to_path_buf(),
        interval: DEFAULT_INTERVAL,
        probe: Default::default(),
    });
    // The GPUI script runs 1480 by 950.
    let mut engine = EngineConfig {
        viewport: Size::new(px(1480.0), px(950.0)),
        ..EngineConfig::new(windowed_root::<Shell>())
    };
    engine.environment.os = Os::MacOs;
    engine.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    (app, guard)
}

fn count(app: &Headless, selector: &str) -> usize {
    app.screen().count(selector).unwrap()
}

fn shows(app: &Headless, text: &str) -> bool {
    // Tracked labels have a hair space between letters.
    app.screen()
        .texts()
        .iter()
        .any(|shown| shown.replace('\u{200a}', "").contains(text))
}

#[test]
fn the_main_screen_script_runs_in_the_nsh_app() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _guard) = launch(&home.path().join("gtop-nsh"));
    let within = Duration::from_secs(30);

    app.wait_for("id:process-rows").unwrap();
    app.press("id:view-1h").unwrap();
    app.wait_for("id:history-table").unwrap();
    // tree "history": the grid and the metric tabs.
    assert_eq!(count(&app, "role:grid"), 1);
    assert_eq!(count(&app, "id:process-rows"), 0);
    app.press("id:view-live").unwrap();
    app.wait_for("id:process-rows").unwrap();

    app.press("label:/^proc1000 PID 1000 /").unwrap();
    app.wait_for("id:kill").unwrap();
    // tree "details": the panel of the process.
    assert_eq!(count(&app, "id:details"), 1);
    app.wait(Duration::from_millis(300)).unwrap();
    assert!(
        shows(&app, "PID 1000"),
        "{:?}",
        app.screen()
            .texts()
            .iter()
            .filter(|text| text.contains("PID") || text.contains("1000"))
            .take(12)
            .collect::<Vec<_>>()
    );
    app.press("id:close-details").unwrap();
    app.wait_for_gone("id:details", within).unwrap();

    app.press("id:settings").unwrap();
    app.wait_for("id:close-settings").unwrap();
    // tree "settings": the panel with its six roles.
    assert_eq!(count(&app, "id:palette-panel"), 1);
    for role in gtop_nsh::palette_panel::ROLE_IDS {
        assert_eq!(count(&app, &format!("id:hex-{role}")), 1, "{role}");
    }
    app.press("id:close-settings").unwrap();
    app.wait_for_gone("id:palette-panel", within).unwrap();
}

#[test]
fn the_scroll_table_script_runs_in_the_nsh_app() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _guard) = launch(&home.path().join("gtop-nsh"));
    app.wait_for("id:process-rows").unwrap();
    app.wait(Duration::from_millis(300)).unwrap();

    let row = "label:/^proc1015 PID 1015 /";
    let top = |app: &Headless| {
        app.screen()
            .layout(row)
            .unwrap()
            .expect("the row")
            .bounds
            .origin
            .y
            .0
    };
    let before = top(&app);
    app.scroll("id:process-rows", Points(100.0)).unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    let down = top(&app);
    assert!(
        before - down > 50.0,
        "the rows scrolled up: {before} then {down}"
    );
    app.scroll("id:process-rows", Points(-100.0)).unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    assert!((top(&app) - before).abs() < 1.0, "back where it started");
}

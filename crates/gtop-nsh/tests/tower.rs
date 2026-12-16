//! The tower run headless on the fixture source: the core banks, the disk and
//! the footer read the newest sample, and the memory breakdown opens and closes
//! by a press on the memory window and by the action the S11 key will call. A
//! palette change repaints its labels, and its footer shows the TICK of the
//! sample.

use std::{
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use gtop_model::{
    format::tracked,
    model::{bytes, duration},
};
use gtop_nsh::{
    AppConfig, AppModel, Probe, Source,
    refresh::{self, DEFAULT_INTERVAL},
    tower,
};
use nsh_core::{MountItem, Size, prelude::*};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

/// The config the next `Shell` mounts; one test at a time owns it.
static CONFIG: Mutex<Option<AppConfig>> = Mutex::new(None);
static ONE_APP: Mutex<()> = Mutex::new(());

/// The tower over a model of its own that samples the fixture, and two hidden
/// buttons that run on the engine thread: the memory action and a change of the
/// active palette.
#[component]
fn Shell() -> impl IntoElement {
    let config = CONFIG.lock().unwrap().clone().expect("a config to mount");
    let (model, events, _settings) = AppModel::new(&config);
    refresh::start(&config, &model, events);
    let (memory, palette) = (model.clone(), model.clone());
    view()
        .flex_1()
        .child(tower::tower(&model))
        .child(
            view()
                .test_id("toggle-memory")
                .absolute()
                .w(px(1.0))
                .h(px(1.0))
                .on_press(move || memory.toggle_memory_breakdown()),
        )
        .child(
            view()
                .test_id("next-palette")
                .absolute()
                .left(px(10.0))
                .w(px(1.0))
                .h(px(1.0))
                .on_press(move || palette.edit_settings(|settings| settings.active = 1)),
        )
}

fn launch(support_dir: &Path) -> (Headless, std::sync::Arc<Probe>, MutexGuard<'static, ()>) {
    launch_with(support_dir, gtop_model::test_data::snapshot)
}

/// Set while the first sample of `held_snapshot` must wait.
static HOLD_FIRST: AtomicBool = AtomicBool::new(false);

/// The fixture snapshot, held back while `HOLD_FIRST` is set (at most ten seconds).
fn held_snapshot() -> gtop_core::Snapshot {
    let until = Instant::now() + Duration::from_secs(10);
    while HOLD_FIRST.load(Ordering::Acquire) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    gtop_model::test_data::snapshot()
}

/// A fixture snapshot that takes 30 ms to read, as the TICK readout shows.
fn slow_snapshot() -> gtop_core::Snapshot {
    std::thread::sleep(Duration::from_millis(30));
    gtop_model::test_data::snapshot()
}

fn launch_with(
    support_dir: &Path,
    snapshot: fn() -> gtop_core::Snapshot,
) -> (Headless, std::sync::Arc<Probe>, MutexGuard<'static, ()>) {
    launch_every(support_dir, snapshot, DEFAULT_INTERVAL)
}

fn launch_every(
    support_dir: &Path,
    snapshot: fn() -> gtop_core::Snapshot,
    interval: Duration,
) -> (Headless, std::sync::Arc<Probe>, MutexGuard<'static, ()>) {
    let config = AppConfig {
        source: Source::Fixture { snapshot },
        support_dir: support_dir.to_path_buf(),
        interval,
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

fn texts(app: &Headless) -> Vec<String> {
    app.screen().texts().into_iter().map(String::from).collect()
}

/// Lets the app run in real time until the screen shows `wanted`.
fn wait_for_text(app: &mut Headless, wanted: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !texts(app).iter().any(|text| text == wanted) {
        assert!(Instant::now() < deadline, "{wanted:?} never showed");
        app.wait(Duration::from_millis(50)).unwrap();
    }
}

/// Lets the app run in real time until the screen stops showing `unwanted`.
fn wait_until_gone(app: &mut Headless, unwanted: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while texts(app).iter().any(|text| text == unwanted) {
        assert!(Instant::now() < deadline, "{unwanted:?} never went");
        app.wait(Duration::from_millis(50)).unwrap();
    }
}

fn wait_for_first_sample(app: &mut Headless, probe: &Probe) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while probe.ticks.load(Ordering::Acquire) == 0 {
        assert!(Instant::now() < deadline, "the first sample never came");
        app.wait(Duration::from_millis(50)).unwrap();
    }
}

#[test]
fn the_tower_shows_the_core_banks_the_gauges_and_the_footer_of_the_sample() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(&home.path().join("gtop-nsh"));
    wait_for_first_sample(&mut app, &probe);
    wait_for_text(&mut app, &tracked("MEM GB"));

    let shown = texts(&app);
    // The fixture has four logical cores of one bank, labelled 1 to 4.
    assert!(shown.contains(&tracked("CORES")), "{shown:?}");
    for number in ["1", "2", "3", "4"] {
        assert!(
            shown.iter().any(|text| text == number),
            "core {number}: {shown:?}"
        );
    }
    for name in ["SSD GB", "TEMPERATURE °C", "BATTERY", "● GTOP SELF"] {
        assert!(shown.contains(&tracked(name)), "{name}: {shown:?}");
    }
    assert!(
        shown.contains(&tracked(format!("UP {}", duration(0)))),
        "{shown:?}"
    );
    let net = format!("NET ↓ {}/s ↑ {}/s", bytes(0), bytes(0));
    assert!(shown.contains(&tracked(net)), "{shown:?}");
    assert_eq!(app.screen().count("id:memory-window").unwrap(), 1);
    assert_eq!(app.screen().count("id:disk-open").unwrap(), 1);
    assert_eq!(app.screen().count("id:tower-screws").unwrap(), 1);
}

#[test]
fn the_memory_breakdown_opens_by_a_press_and_by_the_action_and_closes_again() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(&home.path().join("gtop-nsh"));
    wait_for_first_sample(&mut app, &probe);
    wait_for_text(&mut app, &tracked("MEM GB"));
    let items = [
        "Wired",
        "Active",
        "Compressed",
        "Inactive",
        "Speculative",
        "Free",
        "Other",
    ];
    assert!(!texts(&app).contains(&tracked("PHYSICAL PAGES")));

    app.press("id:memory-window").unwrap();
    wait_for_text(&mut app, &tracked("PHYSICAL PAGES"));
    let shown = texts(&app);
    for item in items {
        assert!(shown.contains(&tracked(item)), "{item}: {shown:?}");
    }
    assert!(shown.contains(&tracked("of which Purgeable")), "{shown:?}");

    app.press("id:toggle-memory").unwrap();
    wait_until_gone(&mut app, &tracked("PHYSICAL PAGES"));
    app.press("id:toggle-memory").unwrap();
    wait_for_text(&mut app, &tracked("PHYSICAL PAGES"));
}

#[test]
fn a_palette_change_repaints_the_labels_of_the_tower() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(&home.path().join("gtop-nsh"));
    wait_for_first_sample(&mut app, &probe);
    wait_for_text(&mut app, &tracked("SSD GB"));
    let presets = gtop_model::palette::presets();
    let (before, after) = (presets[0].base.tokens(), presets[1].base.tokens());
    assert_ne!(
        before.silk_dim, after.silk_dim,
        "the two presets must differ"
    );
    let label = format!("text:{}", tracked("SSD GB"));
    let color = |app: &Headless| app.screen().span_style(&label).unwrap().color.0 >> 8;
    assert_eq!(color(&app), before.silk_dim);

    app.press("id:next-palette").unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    assert_eq!(color(&app), after.silk_dim);
}

/// A sample that has not changed leaves the tower alone: no view is made or
/// deleted and no canvas (the dot meshes, the meters, the core bars) is drawn
/// again. Only the TICK readout, which times each sample, changes.
#[test]
fn a_sample_that_changed_nothing_redraws_nothing_in_the_tower() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch_every(
        &home.path().join("gtop-nsh"),
        gtop_model::test_data::snapshot,
        Duration::from_millis(150),
    );
    wait_for_first_sample(&mut app, &probe);
    wait_for_text(&mut app, &tracked("MEM GB"));
    app.wait(Duration::from_millis(500)).unwrap();

    let (creates, deletes, canvases) = (
        Arc::new(AtomicU64::new(0)),
        Arc::new(AtomicU64::new(0)),
        Arc::new(AtomicU64::new(0)),
    );
    let (c, d, v) = (creates.clone(), deletes.clone(), canvases.clone());
    app.observe(move |_, batch| {
        for item in &batch.items {
            match item {
                MountItem::Create { .. } => c.fetch_add(1, Ordering::Relaxed),
                MountItem::Delete { .. } => d.fetch_add(1, Ordering::Relaxed),
                MountItem::Canvas { .. } => v.fetch_add(1, Ordering::Relaxed),
                _ => 0,
            };
        }
    });
    let before = probe.ticks.load(Ordering::Acquire);
    let deadline = Instant::now() + Duration::from_secs(30);
    while probe.ticks.load(Ordering::Acquire) < before + 4 {
        assert!(Instant::now() < deadline, "four more samples never came");
        app.wait(Duration::from_millis(50)).unwrap();
    }
    app.wait(Duration::from_millis(100)).unwrap();
    let count = |n: &AtomicU64| n.load(Ordering::Relaxed);
    assert_eq!(
        (count(&creates), count(&deletes), count(&canvases)),
        (0, 0, 0),
        "views made, views deleted, canvases drawn over four unchanged samples"
    );
}

#[test]
fn the_footer_shows_how_long_the_last_snapshot_took() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch_with(&home.path().join("gtop-nsh"), slow_snapshot);
    wait_for_first_sample(&mut app, &probe);
    wait_for_text(&mut app, &tracked("TICK"));
    let shown = texts(&app);
    assert!(shown.contains(&tracked("MS")), "{shown:?}");
    // The value is the text after the TICK label.
    let at = shown
        .iter()
        .position(|text| *text == tracked("TICK"))
        .unwrap();
    let value: f64 = shown[at + 1]
        .parse()
        .unwrap_or_else(|_| panic!("{:?} after TICK in {shown:?}", shown[at + 1]));
    assert!((30.0..5000.0).contains(&value), "{value}");
}

/// Before the first sample the tower shows its title and the reading line only,
/// as the GPUI tower does: no GTOP SELF block and no TICK.
#[test]
fn the_gtop_self_footer_waits_for_the_first_sample() {
    HOLD_FIRST.store(true, Ordering::Release);
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch_with(&home.path().join("gtop-nsh"), held_snapshot);
    wait_for_text(&mut app, "Reading system information");
    let before = texts(&app);
    assert!(!before.contains(&tracked("● GTOP SELF")), "{before:?}");
    assert!(!before.contains(&tracked("TICK")), "{before:?}");

    HOLD_FIRST.store(false, Ordering::Release);
    wait_for_first_sample(&mut app, &probe);
    wait_for_text(&mut app, &tracked("● GTOP SELF"));
    assert!(!texts(&app).contains(&"Reading system information".to_owned()));
}

/// The breakdown hint names the B key, and says collapse while the breakdown is open.
#[test]
fn the_memory_breakdown_hint_names_the_b_key() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, probe, _guard) = launch(&home.path().join("gtop-nsh"));
    wait_for_first_sample(&mut app, &probe);
    wait_for_text(&mut app, &tracked("MEM GB"));
    wait_for_text(&mut app, &tracked("CLICK OR PRESS B FOR BREAKDOWN"));

    app.press("id:memory-window").unwrap();
    wait_for_text(&mut app, &tracked("CLICK OR PRESS B TO COLLAPSE"));
}

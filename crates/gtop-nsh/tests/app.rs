//! I1: the views wired into one app with shared state, proved headless on the
//! fixture source. The process table is one handle across the LIVE switches, the
//! selected process opens the details panel and makes the table compact, the
//! palette panel hides the details panel and closes the disk explorer, a press on
//! the tower's disk window opens the explorer and clears the other panels, and a
//! press on a history row selects the process that runs under its name.
//!
//! The test shell starts the model itself to keep handles on it: probes print its
//! signals as texts, and two hidden buttons set the palette and the moment.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use gtop_model::{
    format::{self, tracked},
    history::{History, MomentSelection},
    test_data,
};
use gtop_nsh::{
    AppConfig, AppModel, Source,
    disk::{Explorer, install},
    refresh::{self, DEFAULT_INTERVAL},
    screen_with,
};
use nsh_core::{Size, prelude::*};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

struct Setup {
    config: AppConfig,
    /// The folder the explorer scans.
    scan_root: PathBuf,
    /// Whether the history is busy from the start, until the test clears [`HISTORY_BUSY`].
    history_busy: bool,
}

static SETUP: Mutex<Option<Setup>> = Mutex::new(None);
static ONE_APP: Mutex<()> = Mutex::new(());
/// Set by a test to open the palette while the explorer covers the window's buttons.
static OPEN_PALETTE: AtomicBool = AtomicBool::new(false);

/// While it is set, the history of an app started with `history_busy` is locked.
static HISTORY_BUSY: AtomicBool = AtomicBool::new(false);

/// Holds the history of `model` on a thread until a test clears [`HISTORY_BUSY`].
fn keep_history_busy(model: &AppModel) {
    HISTORY_BUSY.store(true, Ordering::SeqCst);
    let history = model.history.clone();
    let (held, holds) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _history = history.lock().unwrap();
        held.send(()).unwrap();
        while HISTORY_BUSY.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    holds.recv().unwrap();
}

#[component]
fn Shell() -> impl IntoElement {
    let (config, scan_root, history_busy) = {
        let setup = SETUP.lock().unwrap();
        let setup = setup.as_ref().expect("a setup to mount");
        (
            setup.config.clone(),
            setup.scan_root.clone(),
            setup.history_busy,
        )
    };
    let (model, events, settings_events) = AppModel::new(&config);
    if history_busy {
        keep_history_busy(&model);
    }
    refresh::start(&config, &model, events);
    refresh::start_settings_writer(config.support_dir.clone(), settings_events, &model);
    install(Owner::detached().run(|| Explorer::new(scan_root, Arc::default())));
    let (selected, palette_open, moment) = (model.selected, model.palette_open, model.moment);
    let (toggle, set_moment, later) = (model.clone(), model.clone(), model.clone());
    spawn(async move {
        loop {
            timer(Duration::from_millis(20)).await;
            if OPEN_PALETTE.swap(false, Ordering::SeqCst) {
                later.palette_open.set(true);
            }
        }
    });
    view()
        .flex_1()
        .flex_col()
        .child(
            view()
                .flex_row()
                .flex_none()
                .h(px(20.0))
                .gap(px(10.0))
                .child(text(move || {
                    format!("selected={}", selected.get().map_or(0, |key| key.pid))
                }))
                .child(text(move || format!("palette={}", palette_open.get())))
                .child(text(move || format!("moment={}", moment.get().is_some())))
                .child(
                    view()
                        .test_id("toggle-palette")
                        .on_press(move || toggle.palette_open.update(|open| *open = !*open))
                        .child(text("toggle palette")),
                )
                .child(
                    view()
                        .test_id("set-moment")
                        .on_press(move || {
                            set_moment.moment.set(Some(MomentSelection {
                                start_minute: 1,
                                step: 1,
                            }));
                        })
                        .child(text("set moment")),
                ),
        )
        .child(screen_with(&model, config))
}

struct Run {
    app: Headless,
    _guard: MutexGuard<'static, ()>,
}

fn launch(support: &Path, scan_root: &Path) -> Run {
    launch_with(
        AppConfig {
            source: Source::Fixture {
                snapshot: test_data::snapshot,
            },
            support_dir: support.to_path_buf(),
            interval: DEFAULT_INTERVAL,
            probe: Default::default(),
        },
        scan_root,
    )
}

fn launch_with(config: AppConfig, scan_root: &Path) -> Run {
    launch_setup(Setup {
        config,
        scan_root: scan_root.to_path_buf(),
        history_busy: false,
    })
}

fn launch_setup(setup: Setup) -> Run {
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    *SETUP.lock().unwrap() = Some(setup);
    let engine = EngineConfig {
        viewport: Size::new(px(1480.0), px(930.0)),
        ..EngineConfig::new(windowed_root::<Shell>())
    };
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    Run { app, _guard: guard }
}

impl Run {
    fn shows(&self, text: &str) -> bool {
        self.app.screen().texts().contains(&text)
    }

    fn count(&self, selector: &str) -> usize {
        self.app.screen().count(selector).unwrap()
    }

    /// Lets the app run in real time until `done` holds or 30 seconds pass.
    fn until(&mut self, what: &str, done: impl Fn(&Run) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done(self) {
            assert!(
                Instant::now() < deadline,
                "{what} never happened; on screen: {:?}",
                self.app.screen().texts()
            );
            self.app.wait(Duration::from_millis(50)).unwrap();
        }
    }

    fn until_row(&mut self, name: &str) {
        let row = format!("label:/^{name} PID /");
        self.until(&format!("the {name} row"), |run| run.count(&row) >= 1);
    }

    fn press_row(&mut self, name: &str) {
        self.until_row(name);
        self.app.press(&format!("label:/^{name} PID /")).unwrap();
    }
}

/// Writes ten minutes of test snapshots into the history store of `dir`.
fn seed(dir: &Path) {
    let now = format::now() as u64;
    let snapshot = test_data::snapshot();
    let mut history =
        History::open(&dir.join("history.sqlite"), &dir.join("history.json"), now).unwrap();
    let start = now as f64 - 600.0;
    for sample in 0..200 {
        history
            .record(&snapshot, start + sample as f64 * 3.0, 3.0)
            .unwrap();
    }
    history.persist(now).unwrap();
}

/// The samples taken by `second_sample_panics`.
static SAMPLES: AtomicU32 = AtomicU32::new(0);

fn second_sample_panics() -> gtop_core::Snapshot {
    assert_ne!(SAMPLES.fetch_add(1, Ordering::SeqCst), 1, "a test panic");
    test_data::snapshot()
}

/// A panic in one sample does not end the samples: the table would show old numbers
/// for good.
#[test]
fn the_samples_go_on_after_one_that_panicked() {
    let home = tempfile::tempdir().unwrap();
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: second_sample_panics,
        },
        support_dir: home.path().join("gtop-nsh"),
        interval: Duration::from_millis(100),
        probe: Default::default(),
    };
    let probe = config.probe.clone();
    let mut run = launch_with(config, home.path());
    run.until("three samples on screen", |_| {
        probe.ticks.load(Ordering::Acquire) >= 3
    });
    assert!(SAMPLES.load(Ordering::SeqCst) >= 4);
}

/// The first process list does not wait for the history, and it counts as a sample once
/// the history holds it.
#[test]
fn the_first_processes_show_before_the_history_opens() {
    let home = tempfile::tempdir().unwrap();
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: test_data::snapshot,
        },
        support_dir: home.path().join("gtop-nsh"),
        interval: Duration::from_secs(60),
        probe: Default::default(),
    };
    std::fs::create_dir_all(&config.support_dir).unwrap();
    seed(&config.support_dir);
    let probe = config.probe.clone();
    let mut run = launch_setup(Setup {
        config,
        scan_root: home.path().to_path_buf(),
        history_busy: true,
    });
    let shown = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run.press_row("cargo");
        run.app.wait(Duration::from_millis(100)).unwrap();
        probe.ticks.load(Ordering::Acquire)
    }));
    HISTORY_BUSY.store(false, Ordering::SeqCst);
    assert_eq!(shown.expect("the rows"), 0, "the history is still busy");
    run.until("the first tick", |_| {
        probe.ticks.load(Ordering::Acquire) == 1
    });
    // No other sample comes: the process picked early has its history from this one.
    let history = tracked("ALL cargo PROCESSES");
    run.until("the history of the process", |run| run.shows(&history));
}

#[test]
fn the_process_table_is_one_handle_across_the_live_switches() {
    let home = tempfile::tempdir().unwrap();
    let mut run = launch(&home.path().join("gtop-nsh"), home.path());
    run.until_row("rustc");
    run.app.type_text("id:search", "cargo").unwrap();
    run.until("the filter", |run| run.count("label:/^rustc PID /") == 0);
    run.until_row("cargo");

    run.app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    run.until("the span", |run| run.count("label:/^cargo PID /") == 0);
    run.app.press(&format!("text:{}", tracked("LIVE"))).unwrap();
    run.until_row("cargo");
    run.app.wait(Duration::from_millis(200)).unwrap();
    assert_eq!(
        run.count("label:/^rustc PID /"),
        0,
        "the search survives the switch"
    );
}

#[test]
fn a_selected_process_opens_the_details_and_makes_the_table_compact_until_the_palette_hides_them() {
    let home = tempfile::tempdir().unwrap();
    let mut run = launch(&home.path().join("gtop-nsh"), home.path());
    run.until_row("cargo");
    assert_eq!(run.count("id:header-user"), 1, "the table starts wide");
    assert_eq!(run.count("id:details"), 0);

    run.press_row("cargo");
    run.until("the details", |run| run.count("id:details") == 1);
    assert!(run.shows("selected=3"));
    run.until("the compact table", |run| run.count("id:header-user") == 0);

    // The palette panel replaces the details: still compact, the selection kept.
    run.app.press("id:toggle-palette").unwrap();
    run.until("the palette", |run| run.count("id:palette-panel") == 1);
    assert_eq!(run.count("id:details"), 0);
    assert_eq!(run.count("id:header-user"), 0);
    assert!(run.shows("selected=3"));

    run.app.press("id:toggle-palette").unwrap();
    run.until("the details again", |run| run.count("id:details") == 1);
    assert_eq!(run.count("id:palette-panel"), 0);

    run.app.press("label:Close · Esc").unwrap();
    run.until("the table wide again", |run| {
        run.count("id:details") == 0 && run.count("id:header-user") == 1
    });
    assert!(run.shows("selected=0"));
}

#[test]
fn the_settings_button_opens_the_palette_panel() {
    let home = tempfile::tempdir().unwrap();
    let mut run = launch(&home.path().join("gtop-nsh"), home.path());
    run.until_row("cargo");
    assert_eq!(run.count("id:palette-panel"), 0);
    run.app.press("id:settings").unwrap();
    run.until("the palette panel", |run| {
        run.count("id:palette-panel") == 1
    });
    assert!(run.shows("palette=true"));
    run.app.press("id:close-settings").unwrap();
    run.until("the panel closes", |run| run.count("id:palette-panel") == 0);
    assert!(run.shows("palette=false"));
}

#[test]
fn a_press_on_the_disk_window_opens_the_explorer_and_clears_the_other_panels() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("notes.txt"), vec![0u8; 4096]).unwrap();
    let mut run = launch(&home.path().join("gtop-nsh"), home.path());
    run.press_row("cargo");
    run.until("the details", |run| run.count("id:details") == 1);
    run.app.press("id:set-moment").unwrap();
    run.app.press("id:toggle-palette").unwrap();
    run.until("the palette and the moment", |run| {
        run.shows("palette=true") && run.shows("moment=true")
    });
    assert_eq!(run.count("id:disk"), 0);

    run.app.press("id:disk-open").unwrap();
    run.until("the explorer", |run| run.count("id:disk") == 1);
    run.until("the panels cleared", |run| {
        run.shows("selected=0") && run.shows("moment=false") && run.shows("palette=false")
    });
}

#[test]
fn opening_the_palette_closes_the_explorer() {
    let home = tempfile::tempdir().unwrap();
    let mut run = launch(&home.path().join("gtop-nsh"), home.path());
    run.until_row("cargo");
    run.app.press("id:disk-open").unwrap();
    run.until("the explorer", |run| run.count("id:disk") == 1);

    OPEN_PALETTE.store(true, Ordering::SeqCst);
    run.until("the explorer closes", |run| run.count("id:disk") == 0);
    run.until("the palette panel", |run| {
        run.count("id:palette-panel") == 1
    });
}

#[test]
fn a_press_on_a_history_row_selects_the_process_that_runs_under_its_name() {
    let home = tempfile::tempdir().unwrap();
    let support = home.path().join("gtop-nsh");
    seed(&support);
    let mut run = launch(&support, home.path());
    run.until_row("cargo");
    run.app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    run.until("the history row", |run| run.shows("cargo"));
    assert!(run.shows("selected=0"));
    // The moment panel ranks cargo too: press the table's row.
    run.app.press("role:grid >> text:cargo").unwrap();
    run.until("the selection", |run| run.shows("selected=3"));
    run.until("the details", |run| run.count("id:details") == 1);
}

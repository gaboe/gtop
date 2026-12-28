//! The key map run headless (S11): one key press per binding of the GPUI handler
//! `rack.rs` `key()`, each asserting its visible effect on the fixture source.
//!
//! The test shell starts the model itself to keep handles on it: a row of probe texts
//! prints the signals the keys change. The environment is a Mac with a keyboard
//! (the default one is a phone, which fires no app shortcut).

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use gtop_model::{format, history::History, test_data};
use gtop_nsh::{
    AppConfig, AppModel, Source,
    disk::{Explorer, install},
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

struct Setup {
    config: AppConfig,
    scan_root: PathBuf,
}

static SETUP: Mutex<Option<Setup>> = Mutex::new(None);
static ONE_APP: Mutex<()> = Mutex::new(());

#[component]
fn Shell() -> impl IntoElement {
    let (config, scan_root) = {
        let setup = SETUP.lock().unwrap();
        let setup = setup.as_ref().expect("a setup to mount");
        (setup.config.clone(), setup.scan_root.clone())
    };
    let (model, events, settings_events) = AppModel::new(&config);
    refresh::start(&config, &model, events);
    refresh::start_settings_writer(config.support_dir.clone(), settings_events, &model);
    install(Owner::detached().run(|| Explorer::new(scan_root, Arc::default())));
    let probe = model.clone();
    view()
        .flex_1()
        .flex_col()
        .child(
            view()
                .flex_row()
                .flex_none()
                .h(px(20.0))
                .gap(px(10.0))
                .child(text({
                    let m = probe.clone();
                    move || format!("selected={}", m.selected.get().map_or(0, |key| key.pid))
                }))
                .child(text({
                    let m = probe.clone();
                    move || format!("palette={}", m.palette_open.get())
                }))
                .child(text({
                    let m = probe.clone();
                    move || {
                        format!(
                            "moment={}",
                            m.moment.get().map_or(0, |moment| moment.start_minute)
                        )
                    }
                }))
                .child(text({
                    let m = probe.clone();
                    move || format!("paused={}", m.paused.get())
                }))
                .child(text({
                    let m = probe.clone();
                    move || format!("memory={}", m.memory_open.get())
                }))
                .child(text({
                    let m = probe.clone();
                    move || format!("ticks={}", m.ticks.get())
                }))
                .child(text({
                    let m = probe.clone();
                    move || format!("active={}", m.settings.get().active)
                })),
        )
        .child(screen_with(&model, config))
}

struct Run {
    app: Headless,
    _guard: MutexGuard<'static, ()>,
}

fn launch(support: &Path, scan_root: &Path) -> Run {
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: test_data::snapshot,
        },
        support_dir: support.to_path_buf(),
        interval: DEFAULT_INTERVAL,
        probe: Default::default(),
    };
    *SETUP.lock().unwrap() = Some(Setup {
        config,
        scan_root: scan_root.to_path_buf(),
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
    Run { app, _guard: guard }
}

/// A launch with ten minutes of history in the store and a folder to scan.
fn launch_with_history() -> (Run, tempfile::TempDir) {
    let home = tempfile::tempdir().unwrap();
    let support = home.path().join("gtop-nsh");
    // The minute must not turn during a test: a new one adds a moment.
    format::skip_to_next_minute();
    seed(&support);
    (launch(&support, home.path()), home)
}

impl Run {
    fn texts(&self) -> Vec<String> {
        self.app
            .screen()
            .texts()
            .into_iter()
            // Tracked labels have a hair space between letters.
            .map(|text| text.replace('\u{200a}', ""))
            .collect()
    }

    fn shows(&self, text: &str) -> bool {
        self.texts().iter().any(|shown| shown == text)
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
                self.texts()
            );
            self.app.wait(Duration::from_millis(50)).unwrap();
        }
    }

    /// What the kill confirmation strip asks, `None` while it is not on screen.
    fn kill_question(&self) -> Option<String> {
        (self.count("id:kill-confirmation") == 1).then(|| {
            self.texts()
                .into_iter()
                .find(|text| text.starts_with("Kill ") && text.ends_with('?'))
                .unwrap_or_default()
        })
    }

    fn until_row(&mut self, name: &str) {
        let row = format!("label:/^{name} PID /");
        self.until(&format!("the {name} row"), |run| run.count(&row) >= 1);
    }

    /// Presses `key` and lets the app settle.
    fn key(&mut self, key: &str) {
        self.app.press_key(key).unwrap();
        self.app.wait(Duration::from_millis(150)).unwrap();
    }

    /// The heading of the history view: the metric, the span and the step.
    fn heading(&self) -> Option<String> {
        self.texts()
            .into_iter()
            .find(|text| text.contains("ONE COLUMN PER"))
    }

    fn moment(&self) -> u64 {
        self.probe("moment=").parse().unwrap()
    }

    fn probe(&self, name: &str) -> String {
        self.texts()
            .iter()
            .find_map(|text| text.strip_prefix(name).map(str::to_owned))
            .unwrap_or_else(|| panic!("no probe {name}"))
    }

    fn selected(&self) -> u32 {
        self.probe("selected=").parse().unwrap()
    }
}

/// The pids of the kills the fixture source recorded.
fn kills() -> Vec<u32> {
    gtop_nsh::details::fixture_kills()
        .lock()
        .unwrap()
        .iter()
        .map(|key| key.pid)
        .collect()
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

fn plain() -> (Run, tempfile::TempDir) {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("notes.txt"), vec![0u8; 4096]).unwrap();
    (launch(&home.path().join("gtop-nsh"), home.path()), home)
}

#[test]
fn d_opens_the_explorer_and_the_explorer_takes_its_keys() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    run.key("d");
    run.until("the explorer", |run| run.count("id:disk") == 1);
    // The explorer closes on d.
    run.key("d");
    run.until("the explorer closes", |run| run.count("id:disk") == 0);
    // Tab goes to the explorer, not to the span switch.
    run.key("d");
    run.until("the explorer", |run| run.count("id:disk") == 1);
    run.key("tab");
    assert_eq!(run.count("id:disk"), 1);
    assert!(run.heading().is_none(), "the span stayed LIVE");
    // Escape leaves the explorer's controls, then the explorer.
    for _ in 0..4 {
        if run.count("id:disk") == 0 {
            break;
        }
        run.key("escape");
    }
    run.until("the explorer closes", |run| run.count("id:disk") == 0);
    assert_eq!(run.count("id:process-rows"), 1);
}

#[test]
fn enter_opens_the_first_row_and_escape_closes_the_details() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    assert_eq!(run.selected(), 0);
    run.key("enter");
    run.until("the details", |run| run.count("id:details") == 1);
    assert_eq!(
        run.selected(),
        1,
        "the first row of the CPU order is rustc 1"
    );
    run.key("escape");
    run.until("the details close", |run| run.count("id:details") == 0);
    assert_eq!(run.selected(), 0);
}

#[test]
fn j_and_k_move_the_row_and_open_details_follow_it() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    // With no panel the cursor moves and nothing opens.
    run.key("j");
    assert_eq!(run.count("id:details"), 0);
    assert_eq!(run.selected(), 0);
    let second = "label:/^rustc PID 2 /";
    assert!(run.app.screen().selected(second).unwrap());
    run.key("down");
    assert!(run.app.screen().selected("label:/^cargo PID 3 /").unwrap());
    run.key("up");
    assert!(run.app.screen().selected(second).unwrap());
    run.key("k");
    assert!(run.app.screen().selected("label:/^rustc PID 1 /").unwrap());
    // Enter opens the cursor's row; with the panel open the keys carry it along.
    run.key("j");
    run.key("j");
    run.key("enter");
    run.until("the details", |run| run.selected() == 3);
    run.key("j");
    assert_eq!(run.selected(), 4);
    run.key("k");
    run.key("k");
    assert_eq!(run.selected(), 2);
}

#[test]
fn e_loads_the_environment_and_x_asks_before_it_kills() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    run.app.press("label:/^cargo PID /").unwrap();
    run.until("the details", |run| run.count("id:details") == 1);
    run.key("e");
    run.until("the environment", |run| {
        run.texts()
            .iter()
            .any(|text| text.contains(gtop_nsh::details::FIXTURE_ENVIRONMENT[0]))
    });
    run.key("e");
    run.until("the environment hides", |run| {
        !run.texts()
            .iter()
            .any(|text| text.contains(gtop_nsh::details::FIXTURE_ENVIRONMENT[0]))
    });

    gtop_nsh::details::fixture_kills().lock().unwrap().clear();
    run.key("x");
    let question = run.kill_question().expect("the confirmation strip");
    assert!(
        question.starts_with("Kill cargo · PID 3 · started "),
        "{question}"
    );
    assert!(run.app.pending_dialog().is_none(), "no native alert");
    assert_eq!(run.count("id:keys"), 0, "the strip replaces the key hints");
    // No other key acts while it waits.
    run.key("d");
    assert_eq!(run.count("id:disk"), 0);
    assert!(run.kill_question().is_some());

    run.key("n");
    assert!(run.kill_question().is_none(), "N keeps");
    assert_eq!(run.count("id:keys"), 1, "the hints return");
    assert!(kills().is_empty());

    run.key("x");
    assert!(run.kill_question().is_some());
    run.key("escape");
    assert!(run.kill_question().is_none(), "Escape keeps");
    assert_eq!(
        run.count("id:details"),
        1,
        "Escape only kept: the panel stays"
    );
    run.app.wait(Duration::from_millis(200)).unwrap();
    assert!(kills().is_empty());

    run.key("x");
    run.key("y");
    run.until("the kill", |_| kills() == [3]);
    assert!(run.kill_question().is_none());
}

#[test]
fn x_without_a_panel_asks_about_the_first_row_and_enter_kills_it() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    gtop_nsh::details::fixture_kills().lock().unwrap().clear();
    run.key("x");
    run.until("the confirmation", |run| run.kill_question().is_some());
    let question = run.kill_question().unwrap();
    assert!(
        question.starts_with("Kill rustc · PID 1 · started "),
        "{question}"
    );
    assert!(run.app.pending_dialog().is_none(), "no native alert");
    run.key("n");
    assert!(run.kill_question().is_none());
    assert!(kills().is_empty());
    assert_eq!(run.selected(), 1);

    run.key("x");
    assert!(run.kill_question().is_some());
    run.key("enter");
    run.until("the kill", |_| kills() == [1]);
    assert!(run.kill_question().is_none());
}

#[test]
fn slash_gives_the_keyboard_to_the_search_and_no_key_acts_while_it_types() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    run.key("/");
    // The key types into the search: d opens nothing and filters every row out.
    run.key("d");
    assert_eq!(run.count("id:disk"), 0, "d typed into the search");
    run.until("the filter", |run| run.shows(gtop_nsh::processes::NO_MATCH));
    // Escape clears the search and hands the keys back.
    run.key("escape");
    run.until("the rows return", |run| {
        run.count("label:/^quiet PID /") == 1
    });
    run.key("d");
    run.until("the explorer", |run| run.count("id:disk") == 1);
}

#[test]
fn space_pauses_and_r_takes_a_sample() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    assert_eq!(run.probe("paused="), "false");
    run.key("space");
    assert_eq!(run.probe("paused="), "true");
    run.key("space");
    assert_eq!(run.probe("paused="), "false");

    let before: u64 = run.probe("ticks=").parse().unwrap();
    run.key("r");
    run.until("the sample", |run| {
        run.probe("ticks=").parse::<u64>().unwrap() > before
    });
}

#[test]
fn s_opens_the_settings_t_cycles_the_palette_r_mixes_and_escape_closes() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    run.key("s");
    run.until("the panel", |run| run.count("id:palette-panel") == 1);
    assert_eq!(run.probe("palette="), "true");

    assert_eq!(run.probe("active="), "0");
    run.key("t");
    assert_eq!(run.probe("active="), "1");
    run.key("t");
    assert_eq!(run.probe("active="), "2");

    // R mixes a random draft while the panel shows, and takes no sample.
    assert!(!run.shows("UNSAVED MIX, ALREADY LIVE"));
    run.key("r");
    run.until("the draft", |run| run.shows("UNSAVED MIX, ALREADY LIVE"));

    run.key("escape");
    run.until("the panel closes", |run| run.count("id:palette-panel") == 0);
    assert_eq!(run.probe("palette="), "false");
    run.key("s");
    run.until("the panel", |run| run.count("id:palette-panel") == 1);
    run.key("s");
    run.until("the panel closes", |run| run.count("id:palette-panel") == 0);
}

#[test]
fn an_open_color_picker_and_a_focused_hex_input_keep_the_keys() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    run.key("s");
    run.until("the panel", |run| run.count("id:palette-panel") == 1);

    // Tab with the panel open goes to the first role's hex input: d types there.
    run.key("tab");
    run.key("d");
    assert_eq!(run.count("id:disk"), 0);
    assert_eq!(run.probe("palette="), "true");
    run.key("escape");

    // A picker owns the keyboard: d does nothing while it is open.
    run.app.press("id:picker-led").unwrap();
    run.app.wait_for("id:picker-led-popup").unwrap();
    run.key("d");
    assert_eq!(run.count("id:disk"), 0);
    assert_eq!(run.probe("palette="), "true");
}

#[test]
fn b_opens_the_memory_breakdown() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    assert!(!run.shows("PHYSICAL PAGES"));
    run.key("b");
    run.until("the breakdown", |run| run.shows("PHYSICAL PAGES"));
    assert_eq!(run.probe("memory="), "true");
    run.key("b");
    run.until("the breakdown closes", |run| !run.shows("PHYSICAL PAGES"));
}

#[test]
fn c_m_g_and_p_sort_the_table() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    let sorted_by = |run: &Run| {
        run.texts()
            .into_iter()
            .find(|text| text.ends_with('\u{25bc}') || text.ends_with('\u{25b2}'))
    };
    assert_eq!(sorted_by(&run).as_deref(), Some("CPU % \u{25bc}"));
    run.key("m");
    assert_eq!(sorted_by(&run).as_deref(), Some("MEMORY \u{25bc}"));
    run.key("p");
    assert_eq!(sorted_by(&run).as_deref(), Some("PID \u{25b2}"));
    run.key("g");
    assert_eq!(sorted_by(&run).as_deref(), Some("GPU % \u{25bc}"));
    run.key("c");
    assert_eq!(sorted_by(&run).as_deref(), Some("CPU % \u{25bc}"));
}

#[test]
fn tab_1_8_and_2_choose_the_span() {
    let (mut run, _home) = launch_with_history();
    run.until_row("cargo");
    assert!(run.heading().is_none(), "LIVE has no heading");
    run.key("tab");
    run.until("the 1 H span", |run| run.heading().is_some());
    let hour = run.heading().unwrap();
    run.key("tab");
    run.until("LIVE", |run| run.heading().is_none());
    run.key("shift+tab");
    run.until("the span", |run| run.heading().as_deref() == Some(&hour));

    run.key("8");
    run.until("the 8 H span", |run| {
        run.heading().is_some_and(|h| h != hour)
    });
    let eight = run.heading().unwrap();
    run.key("2");
    run.until("the 24 H span", |run| {
        run.heading().is_some_and(|h| h != hour && h != eight)
    });
    run.key("1");
    run.until("the 1 H span", |run| {
        run.heading().as_deref() == Some(&hour)
    });
}

#[test]
fn v_walks_the_metrics() {
    let (mut run, _home) = plain_history();
    let marked = |run: &Run| {
        run.texts()
            .into_iter()
            .find(|text| text.starts_with('\u{25a0}'))
    };
    assert_eq!(marked(&run).as_deref(), Some("\u{25a0} CPU"));
    run.key("v");
    assert_eq!(marked(&run).as_deref(), Some("\u{25a0} MEMORY"));
    run.key("v");
    assert_eq!(marked(&run).as_deref(), Some("\u{25a0} GPU"));
}

fn plain_history() -> (Run, tempfile::TempDir) {
    let (mut run, home) = launch_with_history();
    run.until("the first sample", |run| run.probe("ticks=") != "0");
    run.key("1");
    run.until("the span", |run| run.heading().is_some());
    (run, home)
}

#[test]
fn arrows_pick_a_moment_h_and_l_step_it_and_escape_drops_it() {
    let (mut run, _home) = plain_history();
    run.until("the newest moment", |run| run.moment() != 0);
    run.key("escape");
    assert_eq!(run.moment(), 0);
    assert_eq!(run.count("id:close-moment"), 0);

    run.key("left");
    run.until("the moment", |run| run.moment() != 0);
    let newest = run.moment();
    run.until("the panel", |run| run.count("id:close-moment") == 1);
    run.key("h");
    assert!(run.moment() < newest);
    run.key("right");
    assert_eq!(run.moment(), newest);
    run.key("l");
    assert_eq!(run.moment(), newest, "the end of the span holds");
    run.key("left");
    assert!(run.moment() < newest);

    // The Close button and Escape both drop it.
    run.key("escape");
    assert_eq!(run.moment(), 0);
    assert_eq!(run.count("id:close-moment"), 0);
}

#[test]
fn j_k_and_enter_walk_the_ranking_of_a_moment() {
    let (mut run, _home) = plain_history();
    run.until("the ranking", |run| run.count("id:moment-process") >= 2);
    // One minute back: the newest minute may hold no sample yet, and a ranking of
    // zeros falls back to the name order.
    run.key("h");
    assert_ne!(run.moment(), 0);
    run.until("the ranking", |run| {
        run.texts()
            .iter()
            .any(|text| text.ends_with(" min") && text != "0.0 min")
    });
    run.key("enter");
    assert_eq!(run.selected(), 1, "the top of the ranking is rustc, pid 1");
    run.key("j");
    run.key("enter");
    assert_eq!(run.selected(), 3, "the next is cargo");
    run.key("down");
    run.key("up");
    run.key("k");
    run.key("enter");
    assert_eq!(run.selected(), 1);
}

#[test]
fn j_k_and_enter_walk_the_history_table_once_the_moment_is_dropped() {
    let (mut run, _home) = plain_history();
    run.until("the moment", |run| run.moment() != 0);
    run.key("escape");
    run.until("the table", |run| run.count("role:grid") == 1);
    run.key("enter");
    assert_eq!(run.selected(), 1, "the first row is rustc");
    run.key("j");
    run.key("enter");
    assert_eq!(run.selected(), 3, "the second is cargo");
    run.key("j");
    run.key("k");
    run.key("up");
    run.key("enter");
    assert_eq!(run.selected(), 1);
}

#[test]
fn opening_the_settings_drops_the_moment_and_closes_the_explorer() {
    let (mut run, _home) = plain_history();
    run.until("the moment", |run| run.moment() != 0);
    run.key("s");
    run.until("the panel", |run| run.count("id:palette-panel") == 1);
    assert_eq!(run.moment(), 0, "the key dropped the moment");
    run.key("s");

    run.key("left");
    run.until("the moment", |run| run.moment() != 0);
    run.app.press("id:settings").unwrap();
    run.until("the panel", |run| run.count("id:palette-panel") == 1);
    assert_eq!(run.moment(), 0, "the button dropped it as well");
}

#[test]
fn quit_is_in_the_application_menu() {
    let items = gtop_nsh::menu::items();
    assert_eq!(items.len(), 1);
    let (mut app, _guard) = launch_app();
    let before = QUIT_REQUESTS.load(Ordering::SeqCst);
    app.press_key("mod+q").unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    assert_eq!(
        QUIT_REQUESTS.load(Ordering::SeqCst),
        before + 1,
        "the Quit item of the menu asks the app to quit"
    );
}

#[test]
fn closing_the_window_quits_the_app() {
    let (mut app, _guard) = launch_app();
    assert!(!app.quit());
    app.press_window_close("main").unwrap();
    assert!(app.quit(), "the close button quits");
    assert_eq!(
        app.window_ids().unwrap(),
        ["main"],
        "the content is still there to save the settings and the history"
    );
}

static QUIT_REQUESTS: AtomicUsize = AtomicUsize::new(0);

#[component]
fn FixtureApp() -> impl IntoElement {
    // The headless platform only reports the request; it never quits the test.
    gtop_nsh_listen();
    let config = SETUP.lock().unwrap().as_ref().unwrap().config.clone();
    gtop_nsh::app_with(config)
}

fn launch_app() -> (Headless, MutexGuard<'static, ()>) {
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: test_data::snapshot,
        },
        support_dir: home.path().join("gtop-nsh"),
        interval: DEFAULT_INTERVAL,
        probe: Default::default(),
    };
    *SETUP.lock().unwrap() = Some(Setup {
        config,
        scan_root: home.path().to_path_buf(),
    });
    let mut engine = EngineConfig {
        viewport: Size::new(px(1480.0), px(930.0)),
        ..EngineConfig::new(nsh_core::element::Root::of::<FixtureApp>())
    };
    engine.environment.os = Os::MacOs;
    engine.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    std::mem::forget(home);
    (app, guard)
}

fn gtop_nsh_listen() {
    nsh_core::element::desktop::on_quit_request(|| {
        QUIT_REQUESTS.fetch_add(1, Ordering::SeqCst);
    });
}

#[test]
fn the_hint_strip_follows_the_state_and_the_pause_button_flips_the_pause() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    assert_eq!(run.count("id:keys"), 1);
    for hint in [
        "find", "move", "memory", "pause", "kill", "treemap", "history", "palette", "refresh",
    ] {
        assert!(run.shows(hint), "{hint}");
    }
    // Beside a panel only the short list stays.
    run.key("enter");
    run.until("the compact strip", |run| !run.shows("history"));
    assert!(run.shows("refresh") && run.shows("kill"));
    // The settings hide R, which mixes a color there.
    run.key("s");
    run.until("the settings", |run| !run.shows("refresh"));
    run.key("s");

    // The pause button and the space bar flip the same pause.
    assert!(run.shows("RUNNING"));
    run.app.press("id:pause").unwrap();
    run.until("the pause", |run| run.shows("PAUSED"));
    assert_eq!(run.probe("paused="), "true");
    run.key("space");
    run.until("running again", |run| run.shows("RUNNING"));
    assert_eq!(run.probe("paused="), "false");
}

#[test]
fn an_operation_status_replaces_the_hints() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    gtop_nsh::details::fixture_kills().lock().unwrap().clear();
    run.key("x");
    run.until("the confirmation", |run| run.kill_question().is_some());
    run.app.press("id:confirm-kill").unwrap();
    run.until("the status", |run| run.count("id:operation-status") == 1);
    assert!(run.shows("Kill signal sent to PID 1. Waiting for refresh."));
    assert!(!run.shows("refresh"), "no hint beside a status");
}

#[test]
fn the_explorer_keys_of_the_help_panel_are_bound() {
    for binding in [
        ("shift+=", "+"),
        ("=", "="),
        ("-", "-"),
        ("0", "0"),
        ("[", "["),
        ("]", "]"),
        ("f", "f"),
        ("w", "w"),
        ("backspace", "backspace"),
        ("pageup", "pageup"),
        ("pagedown", "pagedown"),
    ] {
        assert!(
            gtop_nsh::keys::BINDINGS.contains(&binding),
            "{binding:?} is not bound"
        );
    }
}

#[test]
fn enter_answers_a_kill_confirmation_while_another_button_has_the_focus() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    gtop_nsh::details::fixture_kills().lock().unwrap().clear();
    // Type in the search, then Tab to its clear button: the keyboard focus is on a
    // button, which takes Return from the key map.
    run.key("/");
    run.app.press_key("r").unwrap();
    run.app.wait(Duration::from_millis(150)).unwrap();
    run.until("the clear button", |run| run.count("id:search-clear") == 1);
    run.key("tab");
    run.key("x");
    assert!(run.kill_question().is_some(), "x asks");
    run.key("enter");
    run.until("the kill", |_| !kills().is_empty());
    assert_eq!(
        run.count("id:search-clear"),
        1,
        "Return answered the question and did not press the clear button"
    );
}

#[test]
fn the_disk_filter_is_a_text_field_that_owns_its_text() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    run.key("d");
    run.until("the explorer", |run| run.count("id:disk") == 1);
    run.key("/");
    let value = |run: &Run| {
        run.app
            .screen()
            .input_text("id:map-filter-input")
            .unwrap()
            .map(str::to_owned)
    };
    run.app
        .type_text("id:map-filter-input", "cache.v2")
        .unwrap();
    run.app.wait(Duration::from_millis(150)).unwrap();
    assert_eq!(value(&run).as_deref(), Some("cache.v2"));
    // Backspace edits the text of the field: it does not leave the folder, and the
    // key map does not repeat it.
    run.app.press_key("backspace").unwrap();
    run.app.wait(Duration::from_millis(150)).unwrap();
    assert_eq!(value(&run).as_deref(), Some("cache.v"));
    assert!(!gtop_nsh::keys::repeats("backspace"));
    assert_eq!(run.count("id:disk"), 1);
}

#[test]
fn a_letter_typed_in_the_search_is_not_a_key_of_the_map() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    run.key("/");
    run.app.type_text("id:search", "dc").unwrap();
    run.app.wait(Duration::from_millis(150)).unwrap();
    assert_eq!(run.count("id:disk"), 0, "d typed into the search");
    assert_eq!(
        run.app.screen().input_text("id:search"),
        Ok(Some("dc")),
        "the search took both letters"
    );
}

#[test]
fn a_kill_confirmed_while_paused_takes_one_sample() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    gtop_nsh::details::fixture_kills().lock().unwrap().clear();
    run.key("space");
    run.until("the pause", |run| run.probe("paused=") == "true");
    let before: u64 = run.probe("ticks=").parse().unwrap();
    run.key("x");
    run.key("y");
    run.until("the kill", |_| !kills().is_empty());
    run.until("the sample after the kill", |run| {
        run.probe("ticks=").parse::<u64>().unwrap() > before
    });
}

#[test]
fn the_kill_answer_is_filled_with_the_danger_color() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    run.key("x");
    assert!(run.kill_question().is_some());
    let style = run.app.screen().view_style("id:confirm-kill").unwrap();
    let ground = style.expect("the Kill button").background_color;
    let palette = gtop_model::palette::presets()
        .into_iter()
        .map(|p| p.base.tokens())
        .find(|t| ground == Some((t.base.hot << 8) | 0xff))
        .expect("the fill is the danger color of a palette");
    let label = run
        .app
        .screen()
        .span_style("text:Kill · Y >> nth=0")
        .unwrap();
    assert_eq!(
        label.color.0 >> 8,
        palette.on_led,
        "the label is on the fill"
    );
    let keep = run.app.screen().view_style("id:cancel-kill").unwrap();
    assert_eq!(
        keep.expect("Keep").background_color,
        None,
        "Keep is not filled"
    );
}

#[test]
fn enter_answers_a_kill_question_while_a_moment_is_open() {
    let (mut run, _home) = plain_history();
    run.until("the ranking", |run| run.count("id:moment-process") >= 2);
    // One minute back, as in the ranking test: a newest minute of zeros falls back to
    // the name order.
    run.key("h");
    run.until("the ranking", |run| {
        run.texts()
            .iter()
            .any(|text| text.ends_with(" min") && text != "0.0 min")
    });
    gtop_nsh::details::fixture_kills().lock().unwrap().clear();
    // The ranking's cursor stands on the second row, the pointer picks the first.
    run.key("j");
    run.app.press("id:moment-process >> nth=0").unwrap();
    run.until("the details", |run| run.count("id:details") == 1);
    assert_eq!(run.selected(), 1, "the top of the ranking is rustc, pid 1");
    run.app.press("id:kill").unwrap();
    run.until("the question", |run| run.kill_question().is_some());
    // Enter answers the question: it does not open the cursor's row (cargo, pid 3).
    run.key("enter");
    run.until("the kill", |_| kills() == [1]);
    assert_eq!(run.selected(), 1, "no other detail opened");
}

#[test]
fn a_kill_question_opened_by_the_button_takes_the_keyboard_from_the_search() {
    let (mut run, _home) = plain();
    run.until_row("cargo");
    gtop_nsh::details::fixture_kills().lock().unwrap().clear();
    // The search holds the keyboard and the pointer opens the question.
    run.key("/");
    run.app.type_text("id:search", "c").unwrap();
    run.app.press("label:/^cargo PID /").unwrap();
    run.until("the details", |run| run.count("id:details") == 1);
    run.app.press("id:kill").unwrap();
    run.until("the question", |run| run.kill_question().is_some());
    run.key("y");
    run.until("the kill", |_| kills() == [3]);
    assert_eq!(
        run.app.screen().input_text("id:search"),
        Ok(Some("c")),
        "the answer was not typed into the search"
    );
}

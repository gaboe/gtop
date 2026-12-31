//! What `History.tsx` shows and asks for: the values that cross to TSX, the held
//! buttons of the moment panel, and what a change of the view keeps.

mod common;

use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard, atomic::Ordering},
    time::{Duration, Instant},
};

use gtop_core::Snapshot;
use gtop_model::{format, history::History, test_data};
use gtop_nsh::{AppConfig, Probe, Source, tsx::HistoryPart};
use nsh_core::{Point, Size, prelude::*};
use nsh_testing::Headless;

/// Time between two samples.
const SAMPLE: Duration = Duration::from_millis(200);

static ONE_APP: Mutex<()> = Mutex::new(());
static HELD: Mutex<Option<Arc<Mutex<History>>>> = Mutex::new(None);

/// The test snapshot with enough processes to scroll the history table.
fn many() -> Snapshot {
    let mut snapshot = test_data::snapshot();
    let processes = Arc::make_mut(&mut snapshot.processes);
    let one = processes[0].clone();
    for number in 0..60u32 {
        let mut process = one.clone();
        process.pid = 1000 + number;
        process.name = format!("proc-{number:02}");
        process.cpu_usage = 60.0 - number as f32 / 2.0;
        processes.push(process);
    }
    snapshot
}

fn seed(dir: &Path, snapshot: &Snapshot) {
    let now = format::now() as u64;
    let mut history =
        History::open(&dir.join("history.sqlite"), &dir.join("history.json"), now).unwrap();
    let start = now as f64 - 600.0;
    for sample in 0..200 {
        history
            .record(snapshot, start + sample as f64 * 3.0, 3.0)
            .unwrap();
    }
    history.persist(now).unwrap();
}

struct Run {
    app: Headless,
    probe: Arc<Probe>,
    _home: tempfile::TempDir,
    _guard: MutexGuard<'static, ()>,
}

fn launch_with(snapshot: fn() -> Snapshot, interval: Duration) -> Run {
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    seed(home.path(), &snapshot());
    let config = AppConfig {
        source: Source::Fixture { snapshot },
        support_dir: home.path().to_path_buf(),
        interval,
        probe: Default::default(),
    };
    let probe = config.probe.clone();
    let app = common::app_with(config, |model| {
        *HELD.lock().unwrap() = Some(model.history.clone());
        None
    });
    let engine = common::engine(app, Size::new(px(1480.0), px(930.0)));
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    Run {
        app,
        probe,
        _home: home,
        _guard: guard,
    }
}

fn launch() -> Run {
    launch_with(test_data::snapshot, SAMPLE)
}

/// The texts on screen with the tracking spaces removed.
fn plain(app: &Headless) -> Vec<String> {
    app.screen()
        .texts()
        .iter()
        .map(|shown| shown.replace('\u{200a}', ""))
        .collect()
}

/// The line over the moment panel's time, `… · 1 MIN · … STEP`, and its time.
fn moment(app: &Headless) -> (String, String) {
    let texts = plain(app);
    let at = texts
        .iter()
        .position(|shown| shown.ends_with("← → STEP"))
        .unwrap_or_else(|| panic!("no moment: {texts:?}"));
    // The display draws the ghost digits of the time first, then the time.
    let time = texts[at + 1..]
        .iter()
        .filter(|shown| shown.contains(':'))
        .nth(1)
        .expect("the time of the moment");
    (texts[at].clone(), time.clone())
}

impl Run {
    fn until(&mut self, what: &str, done: impl Fn(&Headless) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done(&self.app) {
            assert!(
                Instant::now() < deadline,
                "{what} never happened: {:?}",
                plain(&self.app)
            );
            self.app.wait(Duration::from_millis(50)).unwrap();
        }
    }

    fn wait(&mut self) {
        self.app.wait(Duration::from_millis(500)).unwrap();
    }

    fn two_samples(&mut self) {
        let probe = self.probe.clone();
        let seen = probe.ticks.load(Ordering::Acquire);
        self.until("two samples", |_| {
            probe.ticks.load(Ordering::Acquire) >= seen + 2
        });
        self.wait();
    }

    fn next_minute(&mut self) {
        format::skip_to_next_minute();
        self.two_samples();
    }

    fn shows(&mut self, text: &str) {
        self.until(text, |app| plain(app).iter().any(|shown| shown == text));
    }

    /// Opens the 1 h span with its newest moment and its ranking.
    fn span_with_moment(&mut self) {
        self.shows("LAST HOUR");
        self.app.press_key("1").unwrap();
        self.until("the ranking", |app| {
            plain(app)
                .iter()
                .any(|shown| shown.starts_with("TOP PROCESSES"))
        });
        self.wait();
    }

    fn values(&self) -> [u64; 4] {
        std::array::from_fn(|i| self.probe.history_updates[i].load(Ordering::Acquire))
    }

    fn runs(&self, part: HistoryPart) -> u64 {
        self.probe.history_projections[part as usize].load(Ordering::Acquire)
    }

    fn count(&self, selector: &str) -> usize {
        self.app.screen().count(selector).unwrap_or(0)
    }

    fn moment(&self) -> (String, String) {
        moment(&self.app)
    }

    fn release(&mut self, target: nsh_core::NodeId) {
        let payload = EventPayload::Press(nsh_core::PressEvent {
            position: Point::default(),
            page_position: Point::default(),
            modifiers: Default::default(),
            clicks: 1,
        });
        self.app
            .engine()
            .control()
            .dispatch_event(target, EventKind::Press, payload);
        self.app.wait(Duration::from_millis(50)).unwrap();
    }

    fn edge(&mut self, selector: &str, edge: EventKind, x: Option<f32>) -> nsh_core::NodeId {
        let screen = self.app.screen();
        let target = screen.press_target(selector).unwrap().unwrap();
        let bounds = screen.layout(selector).unwrap().unwrap().bounds;
        let mut position: Point<nsh_core::Points> = bounds.size.center();
        if let Some(x) = x {
            position.x = px(x * bounds.size.width.0);
        }
        let payload = EventPayload::Press(nsh_core::PressEvent {
            position,
            page_position: bounds.origin + position,
            modifiers: Default::default(),
            clicks: 1,
        });
        self.app
            .engine()
            .control()
            .dispatch_event(target, edge, payload);
        self.app.wait(Duration::from_millis(50)).unwrap();
        target
    }
}

fn alter_store(dir: &Path, script: &str) {
    let status = std::process::Command::new("sqlite3")
        .args(["-cmd", ".timeout 5000"])
        .arg(dir.join("history.sqlite"))
        .arg(script)
        .status()
        .expect("the sqlite3 tool");
    assert!(status.success(), "{script}");
}

#[test]
fn a_sample_that_changes_no_text_gives_tsx_nothing_and_the_hidden_part_computes_nothing() {
    let mut run = launch();
    run.shows("LAST HOUR");
    run.next_minute();
    let [controls, live, span, moment] = run.values();
    assert!(live > 0 && controls > 0, "TSX read the LIVE values");
    assert_eq!((span, moment), (0, 0));
    run.two_samples();
    assert_eq!(run.values(), [controls, live, 0, 0], "a sample in LIVE");
    assert_eq!(run.runs(HistoryPart::Span), 0);
    assert_eq!(run.runs(HistoryPart::Moment), 0);

    alter_store(
        run._home.path(),
        "UPDATE process SET cpu_seconds = cpu_seconds * 100;",
    );
    run.next_minute();
    assert_eq!(
        run.values(),
        [controls, live + 1, 0, 0],
        "the first sample of a new minute"
    );

    let hidden = run.runs(HistoryPart::Live);
    run.span_with_moment();
    run.next_minute();
    let before = run.values();
    assert!(before[2] > 0 && before[3] > 0, "TSX read the span values");
    run.two_samples();
    assert_eq!(run.values(), before, "a sample in a span");
    assert_eq!(run.runs(HistoryPart::Live), hidden);
}

#[test]
fn a_held_close_does_not_close_the_moment_stepped_to() {
    let mut run = launch();
    run.span_with_moment();
    let first = run.moment();
    run.edge("id:close-moment", EventKind::PressDown, None);
    run.app.press_key("left").unwrap();
    run.until("the step", |app| moment(app).1 != first.1);
    run.wait();
    let stepped = run.moment();
    run.edge("id:close-moment", EventKind::Press, None);
    run.wait();
    assert_eq!(run.count("id:moment-panel"), 1, "the new moment stays");
    assert_eq!(run.moment(), stepped);
    // A whole press on the new moment closes it.
    run.app.press("id:close-moment").unwrap();
    run.until("the panel to close", |app| {
        app.screen().count("id:moment-panel").unwrap_or(0) == 0
    });
}

/// A moment's panel shows before the read of its readings lands: a press on Close that
/// starts then still closes it after the readings came.
#[test]
fn a_close_held_while_the_readings_arrive_closes_its_moment() {
    let mut run = launch();
    run.span_with_moment();
    let store = HELD.lock().unwrap().clone().expect("the mounted store");
    // The store is busy: the moment stepped to has no readings yet.
    let busy = store.lock().unwrap();
    run.app.press_key("left").unwrap();
    run.until("the bare panel", |app| {
        !plain(app)
            .iter()
            .any(|shown| shown.starts_with("TOP PROCESSES"))
    });
    run.wait();
    let target = run.edge("id:close-moment", EventKind::PressDown, None);
    drop(busy);
    run.until("the readings", |app| {
        plain(app)
            .iter()
            .any(|shown| shown.starts_with("TOP PROCESSES"))
    });
    run.wait();
    // The platform releases on the view the press started on.
    run.release(target);
    run.until("the panel to close", |app| {
        app.screen().count("id:moment-panel").unwrap_or(0) == 0
    });
}

#[test]
fn a_held_full_hour_does_not_leave_live_for_the_moment_picked_since() {
    let mut run = launch();
    run.span_with_moment();
    run.app.press("id:view-live").unwrap();
    run.until("LIVE with the moment", |app| {
        app.screen().count("id:moment-full-hour").unwrap_or(0) == 1
    });
    run.wait();
    let first = run.moment();
    run.edge("id:moment-full-hour", EventKind::PressDown, None);
    // LIVE steps no moment by the arrow keys: the strip's tape picks another.
    run.edge("id:live-tape", EventKind::Press, Some(0.75));
    run.wait();
    let picked = run.moment();
    assert_ne!(picked, first, "the tape picked another moment");
    run.edge("id:moment-full-hour", EventKind::Press, None);
    run.wait();
    assert_eq!(run.count("id:live-strip"), 1, "the view stays LIVE");
    assert_eq!(run.moment(), picked);
    run.app.press("id:moment-full-hour").unwrap();
    run.until("the 1 h span", |app| {
        app.screen().count("id:history-table").unwrap_or(0) == 1
    });
}

#[test]
fn a_metric_and_a_span_show_in_the_tab_the_heading_and_the_ranking_at_once() {
    // No sample comes to repair a text that a press left behind.
    let mut run = launch_with(test_data::snapshot, Duration::from_secs(60));
    run.span_with_moment();
    // Waits for the heading, then reads the rest of the same screen.
    let agree = |run: &mut Run, metric: &str, hours: u32, ranking: &str| {
        let step = match hours {
            1 => 1,
            8 => 5,
            _ => 10,
        };
        let heading = format!("{metric} · LAST {hours} H · ONE COLUMN PER {step} MIN");
        run.shows(&heading);
        run.until("the ranking of the moment", |app| {
            plain(app)
                .iter()
                .any(|shown| shown.starts_with("TOP PROCESSES"))
        });
        let texts = plain(&run.app);
        assert!(texts.contains(&heading), "{texts:?}");
        assert!(texts.contains(&format!("■ {metric}")), "{texts:?}");
        assert!(
            texts.contains(&format!("TOP PROCESSES · {ranking}")),
            "{texts:?}"
        );
    };
    agree(&mut run, "CPU", 1, "CORE TIME");
    run.app
        .press(&format!("text:{}", format::tracked("□ MEMORY")))
        .unwrap();
    agree(&mut run, "MEMORY", 1, "PEAK MEMORY");
    run.app.press_key("v").unwrap();
    agree(&mut run, "GPU", 1, "GPU TIME");
    run.app.press("id:view-8h").unwrap();
    agree(&mut run, "GPU", 8, "GPU TIME");
    run.app.press_key("2").unwrap();
    agree(&mut run, "GPU", 24, "GPU TIME");
    run.app.press_key("1").unwrap();
    agree(&mut run, "GPU", 1, "GPU TIME");
    run.app.press_key("8").unwrap();
    agree(&mut run, "GPU", 8, "GPU TIME");
    run.app.press("id:view-24h").unwrap();
    agree(&mut run, "GPU", 24, "GPU TIME");
    run.app.press("id:view-1h").unwrap();
    agree(&mut run, "GPU", 1, "GPU TIME");
    // H and L step the moment: the metric stays.
    let newest = run.moment().1;
    run.app.press_key("h").unwrap();
    run.until("the step back", |app| moment(app).1 != newest);
    run.app.press_key("l").unwrap();
    run.until("the step on", |app| moment(app).1 == newest);
    agree(&mut run, "GPU", 1, "GPU TIME");
    run.app.press("id:view-live").unwrap();
    run.shows("■ GPU");
    run.shows("TOP PROCESSES · GPU TIME");
    run.app.press_key("tab").unwrap();
    agree(&mut run, "GPU", 1, "GPU TIME");
}

/// The first rows of the table under `id` that show.
fn rows(run: &Run, id: &str) -> Vec<String> {
    let screen = run.app.screen();
    let Some(table) = screen.layout(id).unwrap() else {
        return Vec::new();
    };
    let (top, bottom) = (
        table.bounds.origin.y.0,
        table.bounds.origin.y.0 + table.bounds.size.height.0,
    );
    let mut shown: Vec<(f32, String)> = screen
        .texts()
        .iter()
        .filter(|text| text.starts_with("proc-"))
        .filter_map(|text| {
            let layout = screen
                .layout(&format!("{id} >> text:{text} >> nth=0"))
                .ok()??;
            let y = layout.bounds.origin.y.0;
            (y >= top && y < bottom).then(|| (y, (*text).to_owned()))
        })
        .collect();
    shown.sort_by(|a, b| a.0.total_cmp(&b.0));
    shown.into_iter().take(3).map(|(_, name)| name).collect()
}

#[test]
fn the_scroll_of_both_tables_stays_over_a_sample_a_metric_and_a_palette() {
    let mut run = launch_with(many, SAMPLE);
    for (view, id, scrolled) in [
        ("id:view-1h", "id:history-table", "id:history-table"),
        ("id:view-live", "id:process-rows", "id:process-rows"),
    ] {
        run.shows("RUNNING");
        run.app.press(view).unwrap();
        run.until("the rows", |app| {
            app.screen()
                .count(&format!("{id} >> text:/^proc-/"))
                .unwrap_or(0)
                > 0
        });
        run.wait();
        let top = rows(&run, id);
        run.app.scroll(scrolled, px(400.0)).unwrap();
        run.wait();
        let at = rows(&run, id);
        assert_ne!(at, top, "{id} scrolled");
        run.next_minute();
        assert_eq!(rows(&run, id), at, "{id} after a sample");
        run.app
            .press(&format!("text:{}", format::tracked("□ MEMORY")))
            .unwrap();
        run.shows("■ MEMORY");
        assert_eq!(rows(&run, id), at, "{id} after a metric");
        run.app.press_key("t").unwrap();
        run.wait();
        // A new palette makes the history table again, as it always did; the
        // process table keeps its place.
        let kept = rows(&run, id);
        eprintln!("{id} after a palette: {kept:?}, scrolled {at:?}, top {top:?}");
        if id == "id:process-rows" {
            assert_eq!(kept, at, "{id} after a palette");
        }
        run.app
            .press(&format!("text:{}", format::tracked("□ CPU")))
            .unwrap();
        run.shows("■ CPU");
    }
}

#[test]
fn the_typed_search_and_its_focus_stay_over_a_sample_and_a_metric() {
    let mut run = launch();
    run.shows("LAST HOUR");
    run.app.type_text("id:search", "cargo").unwrap();
    run.next_minute();
    run.app
        .press(&format!("text:{}", format::tracked("□ MEMORY")))
        .unwrap();
    run.shows("■ MEMORY");
    run.two_samples();
    assert_eq!(
        run.app.screen().input_field_text("id:search").unwrap(),
        Some("cargo")
    );
    // V switches the metric only while no field has the keyboard.
    run.app.press_key("v").unwrap();
    run.wait();
    assert!(plain(&run.app).iter().any(|shown| shown == "■ MEMORY"));
}

#[test]
fn a_span_picked_while_a_read_runs_draws_nothing_of_the_old_span() {
    let mut run = launch();
    run.span_with_moment();
    let store = HELD.lock().unwrap().clone().expect("the mounted store");
    let clocks = |app: &Headless| {
        plain(app)
            .iter()
            .filter(|shown| shown.len() == 5 && shown.as_bytes()[2] == b':')
            .count()
    };
    assert!(clocks(&run.app) >= 5, "the 1 h axis: {:?}", plain(&run.app));
    // The store is busy: the 24 h read cannot land yet.
    let busy = store.lock().unwrap();
    run.app.press("id:view-24h").unwrap();
    run.shows("CPU · LAST 24 H · ONE COLUMN PER 10 MIN");
    run.wait();
    let texts = plain(&run.app);
    assert!(
        texts.iter().any(|shown| shown == "RECORDED 0 OF 1440 MIN"),
        "{texts:?}"
    );
    assert_eq!(clocks(&run.app), 0, "an axis of the old span: {texts:?}");
    drop(busy);
    run.until("the 24 h read", |app| {
        plain(app)
            .iter()
            .any(|shown| shown.starts_with("RECORDED") && shown != "RECORDED 0 OF 1440 MIN")
    });
}

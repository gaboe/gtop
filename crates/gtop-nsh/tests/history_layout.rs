//! The frames, texts and styles of the history view, case by case, against the
//! file `history-layout.txt`: what the Rust drawing of the view gave.
//! `history-layout-boxes.txt` holds the frames of the views without a text or an id.
//! `GTOP_HISTORY_LAYOUT_DUMP=<path>` writes what this run shows instead.

mod common;

use std::{
    collections::HashSet,
    path::Path,
    time::{Duration, Instant},
};

use gtop_model::{format, history::History, test_data};
use gtop_nsh::{AppConfig, Source};
use nsh_core::{Points, Size, prelude::*};
use nsh_testing::Headless;

const IDS: [&str; 16] = [
    "view-live",
    "view-1h",
    "view-8h",
    "view-24h",
    "search-bar",
    "pause",
    "settings",
    "live-strip",
    "well-dots",
    "live-tape",
    "history-tape",
    "history-table",
    "moment-panel",
    "close-moment",
    "moment-full-hour",
    "keys",
];

/// The time every run stands at, ten seconds into a minute. The app then adds no
/// time to the seeded records, so each moment and each digit is the same in every
/// run, however long the run takes.
const START: u64 = 2_000_000_050;

fn seed(dir: &Path) {
    format::stop_clock(START);
    let now = format::now() as u64;
    let snapshot = test_data::snapshot();
    let mut history =
        History::open(&dir.join("history.sqlite"), &dir.join("history.json"), now).unwrap();
    // Ten minutes up to this very second, so the current minute holds a record at
    // whatever second the test starts.
    let start = now as f64 - 600.0;
    for sample in 0..=200 {
        history
            .record(&snapshot, start + sample as f64 * 3.0, 3.0)
            .unwrap();
    }
    history.persist(now).unwrap();
}

fn start(dir: &Path, width: f32, height: f32) -> Headless {
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: test_data::snapshot,
        },
        support_dir: dir.to_path_buf(),
        interval: Duration::from_millis(200),
        probe: Default::default(),
    };
    let app = common::app_with(config, |_| None);
    let engine = common::engine(app, Size::<Points>::new(px(width), px(height)));
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    app
}

fn settle(app: &mut Headless) {
    app.wait(Duration::from_millis(700)).unwrap();
}

fn run_until(app: &mut Headless, what: &str, done: impl Fn(&Headless) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done(app) {
        assert!(Instant::now() < deadline, "{what} never happened");
        app.wait(Duration::from_millis(50)).unwrap();
    }
    settle(app);
}

fn shows(app: &Headless, part: &str) -> bool {
    let part = format::tracked(part);
    app.screen().texts().iter().any(|t| t.contains(&part))
}

fn panel(app: &Headless) -> bool {
    app.screen().count("id:moment-panel").unwrap_or(0) == 1
}

/// One line for each known id and each text right of the tower.
fn dump(app: &Headless, case: &str) -> String {
    let screen = app.screen();
    let mut out = format!("== {case}\n");
    let frame = |selector: &str| {
        screen.layout(selector).ok().flatten().map(|layout| {
            let b = layout.bounds;
            (b.origin.x.0, b.origin.y.0, b.size.width.0, b.size.height.0)
        })
    };
    for id in IDS {
        let selector = format!("id:{id}");
        match frame(&selector) {
            Some((x, y, w, h)) => out.push_str(&format!(
                "{id}|{x:.1} {y:.1} {w:.1} {h:.1}|{}\n",
                screen
                    .view_style(&selector)
                    .ok()
                    .flatten()
                    .map(|s| format!(
                        "bg {:08x?} border {:?} {:08x?}",
                        s.background_color, s.border_widths, s.border_colors
                    ))
                    .unwrap_or_default()
            )),
            None => out.push_str(&format!("{id}|-|\n")),
        }
    }
    let mut seen = HashSet::new();
    for text in screen.texts() {
        if text.is_empty() || !seen.insert(text) {
            continue;
        }
        let selector = format!("text:{text}");
        for nth in 0..screen.count(&selector).unwrap_or(0) {
            let one = format!("{selector} >> nth={nth}");
            let Some((x, y, w, h)) = frame(&one) else {
                continue;
            };
            // The tower shows the machine's readings; its drawing is not this view's.
            if x < 318.0 {
                continue;
            }
            let shown: String = text
                .chars()
                .filter(|c| *c != '\u{200a}' && *c != '\u{2060}')
                .map(|c| if c.is_ascii_digit() { '#' } else { c })
                .collect();
            out.push_str(&format!(
                "{shown}|{x:.1} {y:.1} {w:.1} {h:.1}|{}\n",
                screen
                    .span_style(&one)
                    .map(|s| format!(
                        "{:08x} {} {} {} {}",
                        s.color.0,
                        s.font_size.0,
                        s.font_weight,
                        s.font_family
                            .as_ref()
                            .map(|f| f.name().to_string())
                            .unwrap_or_default(),
                        s.letter_spacing.0
                    ))
                    .unwrap_or_default()
            ));
        }
    }
    out
}

/// The frame of every view right of the tower, once each: lamps, boxes and rules
/// that hold no text.
fn boxes(app: &Headless, case: &str) -> String {
    let mut found: Vec<String> = app
        .screen()
        .layout_nodes()
        .iter()
        .filter(|node| !node.hidden && node.bounds.origin.x.0 >= 318.0)
        .map(|node| {
            let b = node.bounds;
            format!(
                "{:6.1} {:6.1} {:6.1} {:6.1}",
                b.origin.y.0, b.origin.x.0, b.size.width.0, b.size.height.0
            )
        })
        .collect();
    found.sort();
    found.dedup();
    format!("== {case}\n{}\n", found.join("\n"))
}

fn differences(expected: &str, actual: &str) -> Vec<String> {
    let (expected, actual): (Vec<&str>, Vec<&str>) =
        (expected.lines().collect(), actual.lines().collect());
    let mut found = Vec::new();
    if expected.len() != actual.len() {
        found.push(format!(
            "{} lines, expected {}",
            actual.len(),
            expected.len()
        ));
    }
    for (want, got) in expected.iter().zip(&actual) {
        if want != got {
            found.push(format!("expected {want}\n     got {got}"));
        }
    }
    found
}

#[test]
fn the_history_view_keeps_its_frames_and_styles() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mut out, mut all) = (String::new(), String::new());
    {
        let mut app = start(dir.path(), 1480.0, 930.0);
        format::skip_to_next_minute();
        run_until(&mut app, "the leaders", |app| {
            app.screen().texts().iter().any(|t| t.ends_with('m'))
                && app.screen().count("id:live-tape").unwrap_or(0) == 1
        });
        out += &dump(&app, "live");
        all += &boxes(&app, "live");
        for (key, case, heading) in [
            ("1", "span 1 h", "LAST 1 H"),
            ("8", "span 8 h", "LAST 8 H"),
            ("2", "span 24 h", "LAST 24 H"),
        ] {
            app.press_key(key).unwrap();
            run_until(&mut app, case, |app| {
                shows(app, heading) && panel(app) && shows(app, "TOP PROCESSES")
            });
            out += &dump(&app, &format!("{case} with a moment"));
            all += &boxes(&app, &format!("{case} with a moment"));
            app.press_key("escape").unwrap();
            run_until(&mut app, "the panel to close", |app| !panel(app));
            out += &dump(&app, case);
            all += &boxes(&app, case);
        }
        app.press_key("1").unwrap();
        run_until(&mut app, "the 1 h span", |app| {
            shows(app, "LAST 1 H") && panel(app) && shows(app, "TOP PROCESSES")
        });
        app.press(&format!("text:{}", format::tracked("LIVE")))
            .unwrap();
        run_until(&mut app, "LIVE with the moment", |app| {
            panel(app)
                && shows(app, "LAST HOUR")
                && shows(app, "TOP PROCESSES")
                && app.screen().count("id:moment-full-hour").unwrap_or(0) == 1
        });
        out += &dump(&app, "live with a moment");
        all += &boxes(&app, "live with a moment");
        app.press(&format!("text:{}", format::tracked("1 H")))
            .unwrap();
        run_until(&mut app, "the 1 h span again", |app| {
            shows(app, "LAST 1 H") && panel(app)
        });
        for _ in 0..20 {
            app.press_key("left").unwrap();
            app.wait(Duration::from_millis(30)).unwrap();
        }
        run_until(&mut app, "a moment with no record", |app| {
            shows(app, "0 RECORDED")
                && app
                    .screen()
                    .texts()
                    .iter()
                    .any(|t| t.starts_with("gtop was not"))
        });
        out += &dump(&app, "moment with no record");
        all += &boxes(&app, "moment with no record");
    }
    {
        let mut app = start(dir.path(), 1200.0, 720.0);
        run_until(&mut app, "the small LIVE", |app| {
            app.screen().count("id:live-tape").unwrap_or(0) == 1
                && app.screen().texts().iter().any(|t| t.ends_with('m'))
        });
        out += &dump(&app, "smallest live");
        all += &boxes(&app, "smallest live");
        app.press_key("1").unwrap();
        run_until(&mut app, "the small span", |app| {
            shows(app, "LAST 1 H") && panel(app) && shows(app, "TOP PROCESSES")
        });
        out += &dump(&app, "smallest span 1 h with a moment");
        all += &boxes(&app, "smallest span 1 h with a moment");
    }
    if let Some(path) = std::env::var_os("GTOP_HISTORY_LAYOUT_DUMP") {
        std::fs::write(&path, &out).unwrap();
        let mut boxes = path;
        boxes.push(".boxes");
        std::fs::write(boxes, &all).unwrap();
        return;
    }
    let mut found = differences(include_str!("history-layout.txt"), &out);
    found.extend(differences(include_str!("history-layout-boxes.txt"), &all));
    assert!(found.is_empty(), "{}", found.join("\n"));
}

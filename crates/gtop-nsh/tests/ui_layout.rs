//! The window's chrome run headless on the fixture source: the toolbar buttons
//! centre their labels and share the search bar's height, the tower fills its
//! slot to the bottom, and every text resolves to one of the bundled fonts.
//!
//! What no headless run shows: the glyphs themselves. The layout frames and the
//! resolved text styles are what these tests can hold on to.

use std::{
    path::Path,
    sync::{Mutex, MutexGuard},
    time::Duration,
};

use gtop_model::format::tracked;
use gtop_nsh::{
    AppConfig, Source,
    app::ROOT_PADDING,
    refresh::DEFAULT_INTERVAL,
    theme::{ARCHIVO_DISPLAY, ARCHIVO_LABELS, DOTO_DISPLAY, JETBRAINS_MONO, SILKSCREEN},
};
use nsh_core::{Bounds, Points, Size, prelude::*};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

static CONFIG: Mutex<Option<AppConfig>> = Mutex::new(None);
static ONE_APP: Mutex<()> = Mutex::new(());

#[component]
fn Shell() -> impl IntoElement {
    let config = CONFIG.lock().unwrap().clone().expect("a config to mount");
    gtop_nsh::screen(config)
}

fn launch(dir: &Path, width: f32, height: f32) -> (Headless, MutexGuard<'static, ()>) {
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: gtop_model::test_data::snapshot,
        },
        support_dir: dir.join("gtop-nsh"),
        interval: DEFAULT_INTERVAL,
        probe: Default::default(),
    };
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    *CONFIG.lock().unwrap() = Some(config);
    let engine = EngineConfig {
        viewport: Size::new(px(width), px(height)),
        ..EngineConfig::new(windowed_root::<Shell>())
    };
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    app.wait(Duration::from_millis(500)).unwrap();
    (app, guard)
}

fn bounds(app: &Headless, selector: &str) -> Bounds<Points> {
    app.screen()
        .layout(selector)
        .unwrap()
        .unwrap_or_else(|| panic!("no view {selector}"))
        .bounds
}

fn center_y(b: Bounds<Points>) -> f32 {
    b.origin.y.0 + b.size.height.0 / 2.0
}

#[test]
fn toolbar_labels_sit_in_the_middle_of_their_buttons_and_settings_is_gpui_small() {
    let home = tempfile::tempdir().unwrap();
    let (app, _guard) = launch(home.path(), 1600.0, 1000.0);
    let search = bounds(&app, "id:search-bar");
    // GPUI's FIND box: a 32 point input and its 1 point borders.
    assert_eq!(search.size.height.0, 34.0);
    let buttons = [
        ("id:view-live", format!("text:{}", tracked("LIVE"))),
        ("id:view-1h", format!("text:{}", tracked("1 H"))),
        ("id:view-8h", format!("text:{}", tracked("8 H"))),
        ("id:view-24h", format!("text:{}", tracked("24 H"))),
        ("id:pause", format!("text:{}", tracked("RUNNING"))),
        ("id:settings", "text:Settings · S".to_owned()),
    ];
    for (button, label) in buttons {
        let (frame, text) = (bounds(&app, button), bounds(&app, &label));
        // Settings is GPUI's small button, 24 points high at the top of the row.
        let height = if button == "id:settings" {
            24.0
        } else {
            search.size.height.0
        };
        assert_eq!(frame.size.height.0, height, "{button} height");
        assert_eq!(frame.origin.y.0, search.origin.y.0, "{button} top");
        assert!(
            (center_y(text) - center_y(frame)).abs() <= 0.5,
            "{button}: the label centre {} is not the button centre {}",
            center_y(text),
            center_y(frame)
        );
    }
}

#[test]
fn the_tower_frame_reaches_the_bottom_edge_the_top_edge_mirrors() {
    let home = tempfile::tempdir().unwrap();
    // The tallest case has room to spare: the readings are shorter than the slot.
    for (width, height) in [(1480.0, 930.0), (1600.0, 1000.0), (1600.0, 1400.0)] {
        let (app, _guard) = launch(home.path(), width, height);
        let frame = bounds(&app, "id:tower-frame");
        assert_eq!(frame.origin.y.0, ROOT_PADDING, "{width}x{height} top");
        assert_eq!(
            frame.origin.y.0 + frame.size.height.0,
            height - ROOT_PADDING,
            "{width}x{height} bottom"
        );
    }
}

#[test]
fn the_tower_frame_grows_past_the_slot_and_scrolls_when_the_readings_are_taller() {
    let home = tempfile::tempdir().unwrap();
    let (app, _guard) = launch(home.path(), 1200.0, 400.0);
    let frame = bounds(&app, "id:tower-frame");
    assert!(
        frame.size.height.0 > 400.0 - 2.0 * ROOT_PADDING,
        "the frame shrank to {}",
        frame.size.height.0
    );
}

/// The footer is pinned to the foot of the tower frame, not to the readings above
/// it: its bottom is the frame's content bottom, which the 12 point padding and the
/// 1 point rule lie above.
#[test]
fn the_tower_footer_sits_at_the_foot_of_the_frame() {
    let home = tempfile::tempdir().unwrap();
    let (app, _guard) = launch(home.path(), 1600.0, 1000.0);
    let frame = bounds(&app, "id:tower-frame");
    let footer = bounds(&app, "id:tower-footer");
    let content_bottom = frame.origin.y.0 + frame.size.height.0 - 13.0;
    let footer_bottom = footer.origin.y.0 + footer.size.height.0;
    assert!(
        (footer_bottom - content_bottom).abs() <= 1.0,
        "the footer ends at {footer_bottom}, the frame's content at {content_bottom}"
    );
}

const BUNDLED: [&str; 5] = [
    DOTO_DISPLAY,
    ARCHIVO_DISPLAY,
    JETBRAINS_MONO,
    ARCHIVO_LABELS,
    SILKSCREEN,
];

/// Every distinct text on screen, with the family it resolves to, or a note
/// when no family answers. A text a selector cannot name (a path starts like a
/// regex) is left out.
fn families(app: &Headless) -> Vec<(String, String)> {
    let screen = app.screen();
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for text in screen.texts() {
        let text = text.trim();
        if text.is_empty() || text.starts_with('/') || !seen.insert(text.to_owned()) {
            continue;
        }
        let style = screen
            .span_style(&format!("text:{text} >> nth=0"))
            .unwrap_or_else(|error| panic!("{text:?}: {error}"));
        let family = style
            .font_family
            .map_or_else(|| "<system font>".to_owned(), |f| f.name().to_string());
        out.push((text.to_owned(), family));
    }
    out
}

fn assert_bundled(app: &Headless, state: &str) {
    let all = families(app);
    assert!(all.len() > 20, "{state}: only {} texts", all.len());
    let stray: Vec<_> = all
        .iter()
        .filter(|(_, family)| !BUNDLED.contains(&family.as_str()))
        .collect();
    assert!(
        stray.is_empty(),
        "{state}: texts outside the bundled fonts: {stray:?}"
    );
}

#[test]
fn every_text_resolves_to_a_bundled_font_in_every_panel() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _guard) = launch(home.path(), 1600.0, 1000.0);
    assert_bundled(&app, "main screen");

    app.press("label:/ PID / >> nth=0").unwrap();
    app.wait(Duration::from_millis(500)).unwrap();
    assert!(
        app.screen().count("id:analysis-history").unwrap() > 0,
        "no details panel"
    );
    assert_bundled(&app, "details");
    app.press_key("escape").unwrap();

    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    app.wait(Duration::from_millis(500)).unwrap();
    assert_bundled(&app, "history");
    app.press(&format!("text:{}", tracked("LIVE"))).unwrap();

    app.press("id:settings").unwrap();
    app.wait(Duration::from_millis(500)).unwrap();
    assert_bundled(&app, "settings");
}

#[test]
fn a_text_with_no_style_of_its_own_is_twelve_point_jetbrains_mono_as_in_the_gpui_root() {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _guard) = launch(home.path(), 1600.0, 1000.0);
    app.press("label:/ PID / >> nth=0").unwrap();
    app.wait(Duration::from_millis(500)).unwrap();
    // The summary sentence and the value of a detail line set no family.
    let all = families(&app);
    let family_of = |prefix: &str| {
        all.iter()
            .find(|(text, _)| text.starts_with(prefix))
            .unwrap_or_else(|| panic!("no text starting {prefix:?}"))
            .1
            .clone()
    };
    assert_eq!(family_of("Compiles one Rust crate"), JETBRAINS_MONO);
    assert_eq!(family_of("0.0 min"), JETBRAINS_MONO);
    let value = app.screen().span_style("text:0.0 min >> nth=0").unwrap();
    assert_eq!(value.font_size.0, 12.0);
}

#[test]
fn the_find_label_is_the_gpui_label_face_on_the_centre_line_of_the_search_input() {
    let home = tempfile::tempdir().unwrap();
    let (app, _guard) = launch(home.path(), 1600.0, 1000.0);
    // GPUI: the FIND label is Archivo Labels 10 point bold. The harness reads no
    // placeholder box or face; the input's own text is JetBrains Mono 14 point.
    let label = app
        .screen()
        .span_style(&format!("text:{} >> nth=0", tracked("FIND")))
        .unwrap();
    assert_eq!(
        label.font_family.map(|f| f.name().to_string()).as_deref(),
        Some(ARCHIVO_LABELS)
    );
    assert_eq!(label.font_size.0, 10.0);
    let (label_box, input_box) = (
        bounds(&app, &format!("text:{} >> nth=0", tracked("FIND"))),
        bounds(&app, "id:search"),
    );
    assert!(
        (center_y(label_box) - center_y(input_box)).abs() <= 1.0,
        "FIND centre {} and the input centre {}",
        center_y(label_box),
        center_y(input_box)
    );
}

/// Waits until `selector` names a view on screen.
fn wait_for_view(app: &mut Headless, selector: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while app.screen().layout(selector).ok().flatten().is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "{selector} never showed"
        );
        app.wait(Duration::from_millis(50)).unwrap();
    }
}

fn seed_history(dir: &Path) {
    let support = dir.join("gtop-nsh");
    std::fs::create_dir_all(&support).unwrap();
    let now = gtop_model::format::now() as u64;
    let snapshot = gtop_model::test_data::snapshot();
    let mut history = gtop_model::history::History::open(
        &support.join("history.sqlite"),
        &support.join("history.json"),
        now,
    )
    .unwrap();
    for sample in 0..200 {
        history
            .record(&snapshot, now as f64 - 600.0 + sample as f64 * 3.0, 3.0)
            .unwrap();
    }
    history.persist(now).unwrap();
}

/// GPUI's moment panel is `h_full`: its frame reaches the bottom of its slot, as
/// the table beside it does, and its buttons sit at its foot.
#[test]
fn the_moment_panel_frame_reaches_the_bottom_of_its_slot() {
    let home = tempfile::tempdir().unwrap();
    seed_history(home.path());
    let (mut app, _guard) = launch(home.path(), 1600.0, 1000.0);
    app.press(&format!("text:{}", tracked("1 H"))).unwrap();
    wait_for_view(&mut app, "id:moment-panel");
    app.wait(Duration::from_millis(500)).unwrap();
    let (panel, table) = (
        bounds(&app, "id:moment-panel"),
        bounds(&app, "id:history-table"),
    );
    let (panel_bottom, table_bottom) = (
        panel.origin.y.0 + panel.size.height.0,
        table.origin.y.0 + table.size.height.0,
    );
    assert!(
        (panel_bottom - table_bottom).abs() <= 1.0,
        "the panel ends at {panel_bottom}, the table beside it at {table_bottom}"
    );
    let close = bounds(&app, "id:close-moment");
    assert!(
        panel_bottom - (close.origin.y.0 + close.size.height.0) <= 10.0,
        "the buttons are not at the foot of the panel"
    );
}

#[test]
fn the_live_moment_panel_frame_reaches_the_bottom_too() {
    let home = tempfile::tempdir().unwrap();
    seed_history(home.path());
    let (mut app, _guard) = launch(home.path(), 1600.0, 1000.0);
    wait_for_view(&mut app, "id:live-tape");
    app.press_at("id:live-tape", nsh_core::Point::new(px(20.0), px(20.0)))
        .unwrap();
    wait_for_view(&mut app, "id:moment-panel");
    app.wait(Duration::from_millis(500)).unwrap();
    let (panel, strip) = (
        bounds(&app, "id:moment-panel"),
        bounds(&app, "id:process-table"),
    );
    let panel_bottom = panel.origin.y.0 + panel.size.height.0;
    let table_bottom = strip.origin.y.0 + strip.size.height.0;
    assert!(
        (panel_bottom - table_bottom).abs() <= 1.0,
        "the panel ends at {panel_bottom}, the process table beside it at {table_bottom}"
    );
}

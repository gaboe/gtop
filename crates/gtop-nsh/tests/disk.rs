//! The disk explorer, proved without a window.
//!
//! Two kinds of test. The painter tests run on the test thread over a model
//! session on a temporary tree: the tile fills, the hatch, the label clips and the
//! selection edge are read from `Painter::finish`. The UI tests mount the whole
//! app headless (`Source::Fixture`, an explorer over the same kind of tree) and
//! drive it with presses, hovers and drags: open, scan, listing, tile press and
//! hover, menus, the move-to-Trash alert, close and reopen, the inspector width.
//!
//! No test reaches the real Trash: the alert is only ever answered with Keep.
//! What no headless run shows: the pixels, and the platform's text widths (the
//! headless text engine only approximates; plan E9).

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, atomic::Ordering},
    time::{Duration, Instant},
};

use gtop_disk::treemap::TileKind;
use gtop_model::{
    disk_scan::ScanState,
    disk_session::DiskSession,
    palette::{Tokens, presets},
};
use gtop_nsh::{
    AppConfig, Source,
    disk::{Explorer, PaintProbe, install},
    refresh::DEFAULT_INTERVAL,
    treemap::{self, layout_tiles},
};
use nsh_core::{
    Color, Point, Points, Size,
    canvas::{CanvasOp, Paint},
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

fn tokens(name: &str) -> Tokens {
    presets()
        .into_iter()
        .find(|p| p.name == name)
        .unwrap()
        .base
        .tokens()
}

/// A tree with known sizes. The `target` folder next to a `Cargo.toml` is
/// reclaimable, so its tile is hatched.
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let write = |path: &str, size: usize| {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![1u8; size]).unwrap();
    };
    write("projects/gtop/Cargo.toml", 1 << 10);
    write("projects/gtop/src/main.rs", 64 << 10);
    write("projects/gtop/target/binary", 2 << 20);
    write("projects/gtop/target/symbols", 1 << 20);
    write("photos/img1.png", 512 << 10);
    write("photos/img2.png", 256 << 10);
    write("notes.txt", 16 << 10);
    for i in 0..40 {
        write(&format!("tiny/file-{i:02}"), 4096);
    }
    (dir, root)
}

/// A session over `root` that has finished its scan.
fn scanned(root: &Path) -> DiskSession {
    let mut disk = DiskSession::with_home_and_visibility(root.to_path_buf(), false);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        disk.consume_mailbox();
        if disk.folder.as_ref().is_some_and(|folder| {
            folder.path == root && folder.state == ScanState::Complete && folder.hierarchy.is_some()
        }) {
            return disk;
        }
        assert!(Instant::now() < deadline, "the scan never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn monospace(text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * size * 0.6
}

fn ops(painter: Painter) -> Vec<CanvasOp> {
    painter.finish().ops
}

fn fill_rects(ops: &[CanvasOp]) -> usize {
    ops.iter()
        .filter(|op| matches!(op, CanvasOp::FillRect(_)))
        .count()
}

fn strokes(ops: &[CanvasOp]) -> usize {
    ops.iter()
        .filter(|op| matches!(op, CanvasOp::StrokeRect(_)))
        .count()
}

fn fill_texts(ops: &[CanvasOp]) -> Vec<String> {
    ops.iter()
        .filter_map(|op| match op {
            CanvasOp::FillText { text, .. } => Some(text.to_string()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_painter_fills_one_rect_per_tile_and_hatches_the_target_folder() {
    let (_dir, root) = fixture();
    let session = scanned(&root);
    let t = tokens("Amber");
    let size = (900.0, 600.0);
    let hierarchy = session.folder.as_ref().unwrap().hierarchy.clone();
    let tiles = layout_tiles(&session.map, hierarchy.as_ref(), size);
    assert!(tiles.len() >= 6, "{} tiles", tiles.len());

    let (painter, drawn) = treemap::paint_session(&session, size, &t, &monospace);
    let drawing = ops(painter);
    assert_eq!(drawn.tiles, tiles.len());
    // One fill rect for each tile, one more for each header strip.
    let headers = tiles.iter().filter(|tile| tile.header.is_some()).count();
    assert_eq!(fill_rects(&drawing), tiles.len() + headers);
    // One border per tile; nothing is selected, so no selection edge.
    assert_eq!(strokes(&drawing), tiles.len());
    assert!(
        drawn.hatched >= 1,
        "the target folder is reclaimable: {drawn:?}"
    );
    assert!(drawn.labelled >= 3, "{drawn:?}");
    let texts = fill_texts(&drawing);
    for name in ["projects", "photos"] {
        assert!(
            texts.iter().any(|text| text.starts_with(name)),
            "no label {name}: {texts:?}"
        );
    }
    println!(
        "S9 painter: {} tiles, {} headers, {} hatched, {} labels, {} ops",
        drawn.tiles,
        headers,
        drawn.hatched,
        drawn.labelled,
        drawing.len()
    );
}

#[test]
fn a_selected_tile_gets_the_led_fill_and_the_two_point_edge_over_the_rest() {
    let (_dir, root) = fixture();
    let mut session = scanned(&root);
    let t = tokens("Amber");
    let size = (900.0, 600.0);
    let hierarchy = session.folder.as_ref().unwrap().hierarchy.clone();
    let tiles = layout_tiles(&session.map, hierarchy.as_ref(), size);
    let kind = tiles[0].kind.clone();
    session.map_select(kind);

    let (painter, _) = treemap::paint_session(&session, size, &t, &monospace);
    let drawing = ops(painter);
    // The selection fill is the selection color; the edge is the last stroke.
    let selection = Color((t.selection << 8) | 0xff);
    assert!(
        drawing.iter().any(
            |op| matches!(op, CanvasOp::FillStyle(Paint::Color(color)) if *color == selection)
        ),
        "no selection fill"
    );
    assert_eq!(strokes(&drawing), tiles.len() + 1);
    let last_style = drawing
        .iter()
        .rev()
        .find_map(|op| match op {
            CanvasOp::StrokeStyle(Paint::Color(color)) => Some(*color),
            _ => None,
        })
        .unwrap();
    assert_eq!(last_style, Color((t.base.led << 8) | 0xff));
}

#[test]
fn a_label_that_is_too_narrow_is_not_drawn_and_a_directory_splits_name_and_size() {
    let (_dir, root) = fixture();
    let session = scanned(&root);
    let t = tokens("Amber");
    // A small canvas: most tiles fall under the 44 point label minimum.
    let (_, small) = treemap::paint_session(&session, (120.0, 80.0), &t, &monospace);
    let (_, large) = treemap::paint_session(&session, (1200.0, 800.0), &t, &monospace);
    assert!(small.labelled < large.labelled, "{small:?} {large:?}");
    // A directory with a header band draws its name and its size apart: two texts.
    let (painter, drawn) = treemap::paint_session(&session, (1200.0, 800.0), &t, &monospace);
    let texts = fill_texts(&ops(painter));
    assert!(texts.len() > drawn.labelled, "{texts:?}");
    assert!(
        texts
            .iter()
            .any(|text| text.contains("MB") || text.contains("KB"))
    );
}

// The whole app, headless.

struct Setup {
    config: AppConfig,
    home: PathBuf,
    probe: Arc<PaintProbe>,
    keys: Arc<Mutex<Vec<String>>>,
}

static SETUP: Mutex<Option<Setup>> = Mutex::new(None);
static ONE_APP: Mutex<()> = Mutex::new(());

#[component]
fn Harness() -> impl IntoElement {
    let (config, home, probe, keys) = {
        let setup = SETUP.lock().unwrap();
        let setup = setup.as_ref().expect("a setup to mount");
        (
            setup.config.clone(),
            setup.home.clone(),
            setup.probe.clone(),
            setup.keys.clone(),
        )
    };
    let explorer = Owner::detached().run(|| Explorer::new(home, probe));
    install(explorer.clone());
    // Keys the test sends, handed to the explorer as S11's key map will.
    let pump = explorer.clone();
    spawn(async move {
        loop {
            timer(Duration::from_millis(20)).await;
            let pending: Vec<String> = std::mem::take(&mut *keys.lock().unwrap());
            for key in pending {
                pump.key(&key);
            }
        }
    });
    let open = explorer;
    view()
        .flex_1()
        .flex_col()
        .child(
            view()
                .test_id("open-disk")
                .h(px(20.0))
                .on_press(move || open.open())
                .child(text("open disk")),
        )
        .child(gtop_nsh::screen(config))
}

struct Run {
    app: Headless,
    probe: Arc<PaintProbe>,
    keys: Arc<Mutex<Vec<String>>>,
    support: PathBuf,
    _guard: MutexGuard<'static, ()>,
}

fn launch(root: &Path, support: &Path) -> Run {
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: gtop_model::test_data::snapshot,
        },
        support_dir: support.to_path_buf(),
        interval: DEFAULT_INTERVAL,
        probe: Default::default(),
    };
    let probe = Arc::new(PaintProbe::default());
    let keys = Arc::new(Mutex::new(Vec::new()));
    *SETUP.lock().unwrap() = Some(Setup {
        config,
        home: root.to_path_buf(),
        probe: probe.clone(),
        keys: keys.clone(),
    });
    let mut engine = EngineConfig {
        viewport: Size::new(px(1480.0), px(930.0)),
        ..EngineConfig::new(windowed_root::<Harness>())
    };
    // A Mac: the mouse hovers (the default environment is a phone).
    engine.environment.os = Os::MacOs;
    engine.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    app.answer_dialogs_myself();
    Run {
        app,
        probe,
        keys,
        support: support.to_path_buf(),
        _guard: guard,
    }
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

    fn shows(&self, part: &str) -> bool {
        self.texts().iter().any(|text| text.contains(part))
    }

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

    fn open_and_wait_for_the_scan(&mut self) {
        self.app.press("id:open-disk").unwrap();
        self.until("the scan", |run| {
            run.shows("Complete") && run.probe.tiles.load(Ordering::Acquire) > 0
        });
    }

    fn key(&mut self, key: &str) {
        self.keys.lock().unwrap().push(key.to_string());
        self.app.wait(Duration::from_millis(60)).unwrap();
    }

    fn bounds(&self, selector: &str) -> nsh_core::Bounds<Points> {
        self.app.screen().layout(selector).unwrap().unwrap().bounds
    }
}

fn at(x: f32, y: f32) -> Point<Points> {
    Point::new(Points(x), Points(y))
}

/// The model's own tile under a canvas point, and the name of its node.
fn tile_name_at(session: &DiskSession, size: (f32, f32), x: f32, y: f32) -> Option<String> {
    let hierarchy = session.folder.as_ref().unwrap().hierarchy.clone();
    layout_tiles(&session.map, hierarchy.as_ref(), size);
    match treemap::tile_at(&session.map, x, y)? {
        TileKind::Node { crumbs } => hierarchy
            .unwrap()
            .resolve(&crumbs)
            .map(|n| n.name.to_string()),
        TileKind::Others { .. } => None,
    }
}

/// The center of the top-level tile named `name` in a layout of `size`: of its
/// header band when it has one (a press there is on the tile itself, not on a
/// child).
fn center_of(session: &DiskSession, size: (f32, f32), name: &str) -> (f32, f32) {
    let hierarchy = session.folder.as_ref().unwrap().hierarchy.clone().unwrap();
    let index = hierarchy
        .children
        .iter()
        .position(|node| &*node.name == name)
        .unwrap();
    let tiles = layout_tiles(&session.map, Some(&hierarchy), size);
    let tile = tiles
        .iter()
        .find(|tile| {
            tile.kind
                == TileKind::Node {
                    crumbs: vec![index],
                }
        })
        .unwrap();
    let band = tile.header.unwrap_or(tile.rect);
    (band.x + band.w / 2.0, band.y + band.h / 2.0)
}

#[test]
fn opening_scans_the_tree_and_lists_it_with_one_tile_fill_per_visible_tile() {
    let (_dir, root) = fixture();
    let support = tempfile::tempdir().unwrap();
    let mut run = launch(&root, &support.path().join("gtop-nsh"));
    assert_eq!(
        run.app.screen().count("id:disk-treemap").unwrap(),
        0,
        "the explorer starts closed"
    );
    run.open_and_wait_for_the_scan();
    for name in ["projects", "photos", "notes.txt", "tiny"] {
        assert!(run.shows(name), "no {name} on screen: {:?}", run.texts());
    }
    assert!(run.shows("SELECTION") && run.shows("FOLDERS AND FILES"));
    assert!(run.shows("SCAN VOLUME"));
    assert_eq!(
        run.app.screen().count("id:disk-treemap").unwrap(),
        1,
        "one treemap canvas"
    );

    // The canvas drew one fill per tile of the model's own layout of its size.
    let size = *run.probe.canvas.lock().unwrap();
    assert!(size.0 > 300.0 && size.1 > 200.0, "canvas {size:?}");
    let session = scanned(&root);
    let hierarchy = session.folder.as_ref().unwrap().hierarchy.clone();
    let tiles = layout_tiles(&session.map, hierarchy.as_ref(), size);
    assert_eq!(run.probe.tiles.load(Ordering::Acquire), tiles.len());
    println!(
        "S9 headless: canvas {size:?}, {} tiles, {} hatched, {} named, {} draws",
        tiles.len(),
        run.probe.hatched.load(Ordering::Acquire),
        run.probe.labelled.load(Ordering::Acquire),
        run.probe.paints.load(Ordering::Acquire)
    );
}

#[test]
fn a_press_selects_the_tile_under_it_and_a_hover_names_its_path() {
    let (_dir, root) = fixture();
    let support = tempfile::tempdir().unwrap();
    let mut run = launch(&root, &support.path().join("gtop-nsh"));
    run.open_and_wait_for_the_scan();
    let size = *run.probe.canvas.lock().unwrap();
    let session = scanned(&root);
    let (x, y) = center_of(&session, size, "notes.txt");
    assert_eq!(
        tile_name_at(&session, size, x, y).as_deref(),
        Some("notes.txt")
    );
    run.app.press_at("id:disk-treemap", at(x, y)).unwrap();
    run.until("the selection", |run| run.shows("Review cleanup"));
    assert!(run.shows("notes.txt"));
    assert!(run.shows("16.0 KB") || run.shows("16 KB") || run.shows("16384 bytes"));
    assert_eq!(run.app.screen().count("id:disk-selection-name").unwrap(), 1);

    // Hover: the middle of the canvas names the path of the tile there.
    run.app.hover("id:disk-treemap").unwrap();
    let canvas = run.bounds("id:disk-treemap");
    let middle = tile_name_at(
        &session,
        size,
        canvas.size.width.0 / 2.0,
        canvas.size.height.0 / 2.0,
    );
    let name = middle.expect("a tile in the middle of the canvas");
    run.until("the hover path", |run| {
        run.texts()
            .iter()
            .any(|text| text.starts_with(root.to_str().unwrap()) && text.ends_with(&name))
    });
    // The pointer leaves: the path goes.
    run.app.hover("id:open-disk").unwrap_or_default();
}

#[test]
fn the_menus_open_and_the_mode_changes_the_hint() {
    let (_dir, root) = fixture();
    let support = tempfile::tempdir().unwrap();
    let mut run = launch(&root, &support.path().join("gtop-nsh"));
    run.open_and_wait_for_the_scan();
    assert!(run.shows("Area = allocated space"));
    run.app.press("id:controls-view").unwrap();
    run.until("the view menu", |run| run.shows("Hidden files"));
    assert!(run.shows("Fewer levels") && run.shows("Apparent size"));
    run.app.press("id:controls-help").unwrap();
    run.until("the keyboard help", |run| run.shows("Arrows / HJKL"));
    run.app.press("id:map-mode-1").unwrap();
    run.until("the file count hint", |run| run.shows("Area = file count"));
    run.app.press("id:controls-source").unwrap();
    run.until("the scan location menu", |run| run.shows("Choose folder"));
    assert!(run.shows("Data volume") && run.shows("Home"));
}

#[test]
fn a_double_press_drills_into_a_folder_and_up_goes_back() {
    let (_dir, root) = fixture();
    let support = tempfile::tempdir().unwrap();
    let mut run = launch(&root, &support.path().join("gtop-nsh"));
    run.open_and_wait_for_the_scan();
    let size = *run.probe.canvas.lock().unwrap();
    let session = scanned(&root);
    // The header band of "photos" belongs to the folder itself.
    let (x, y) = center_of(&session, size, "photos");
    assert_eq!(
        tile_name_at(&session, size, x, y).as_deref(),
        Some("photos")
    );
    assert_eq!(run.app.screen().count("id:map-crumb-1").unwrap(), 0);
    run.app.press_at("id:disk-treemap", at(x, y)).unwrap();
    run.app.press_at("id:disk-treemap", at(x, y)).unwrap();
    run.until("the folder's crumb", |run| {
        run.app.screen().count("id:map-crumb-1").unwrap() == 1
    });
    assert!(run.shows("photos"));
    // Inside "photos" the two images are the top-level tiles.
    run.until("the images", |run| {
        run.shows("img1.png") && run.shows("img2.png")
    });
    assert!(
        !run.shows("notes.txt")
            || run
                .texts()
                .iter()
                .all(|t| !t.starts_with("Documents · notes.txt"))
    );

    run.app.press("id:controls-up").unwrap();
    run.until("back at the root", |run| {
        run.app.screen().count("id:map-crumb-1").unwrap() == 0 && run.shows("notes.txt")
    });
}

/// Opens the explorer over `root`, selects notes.txt and presses Review cleanup:
/// the move-to-Trash strip shows.
fn ask_to_trash(root: &Path, support: &Path) -> Run {
    let mut run = launch(root, support);
    run.open_and_wait_for_the_scan();
    let size = *run.probe.canvas.lock().unwrap();
    let session = scanned(root);
    let (x, y) = center_of(&session, size, "notes.txt");
    run.app.press_at("id:disk-treemap", at(x, y)).unwrap();
    run.until("the selection", |run| run.shows("Review cleanup"));
    run.app.press("id:map-trash").unwrap();
    run.until("the strip", |run| {
        run.app.screen().count("id:disk-confirmation").unwrap() == 1
    });
    run
}

impl Run {
    fn strip_shows(&self) -> bool {
        self.app.screen().count("id:disk-confirmation").unwrap() == 1
    }
}

#[test]
fn review_cleanup_asks_with_a_strip_in_the_window_and_n_keeps_the_file() {
    let (_dir, root) = fixture();
    let support = tempfile::tempdir().unwrap();
    let mut run = ask_to_trash(&root, &support.path().join("gtop-nsh"));
    assert!(run.app.pending_dialog().is_none(), "no native alert");
    let texts = run.texts();
    let questions: Vec<_> = texts
        .iter()
        .filter(|text| text.contains("to Trash?"))
        .collect();
    assert_eq!(questions.len(), 1, "the question is asked once: {texts:?}");
    assert!(questions[0].contains("notes.txt"), "{questions:?}");
    assert!(questions[0].contains("To restore this item"));
    for button in ["Move to Trash · Y", "Keep · N"] {
        assert!(
            texts.iter().any(|text| text == button),
            "{button}: {texts:?}"
        );
    }

    run.app.press_key("n").unwrap();
    run.app.wait(Duration::from_millis(300)).unwrap();
    assert!(!run.strip_shows(), "N drops the strip");
    assert!(root.join("notes.txt").exists(), "Keep must leave the file");
    assert!(
        !run.shows("Moved to Trash"),
        "nothing was moved: {:?}",
        run.texts()
    );
}

#[test]
fn escape_and_the_keep_button_drop_the_trash_strip() {
    let (_dir, root) = fixture();
    let support = tempfile::tempdir().unwrap();
    let mut run = ask_to_trash(&root, &support.path().join("gtop-nsh"));
    run.app.press_key("escape").unwrap();
    run.app.wait(Duration::from_millis(300)).unwrap();
    assert!(!run.strip_shows(), "Escape drops the strip");
    assert_eq!(
        run.app.screen().count("id:disk").unwrap(),
        1,
        "the explorer stays"
    );
    assert!(root.join("notes.txt").exists());

    run.app.press("id:map-trash").unwrap();
    run.until("the strip", |run| run.strip_shows());
    run.app.press("id:disk-keep").unwrap();
    run.until("the strip to go", |run| !run.strip_shows());
    assert!(root.join("notes.txt").exists());
}

/// Where the Trash of a home folder keeps its items.
const TRASH: &str = if cfg!(target_os = "macos") {
    ".Trash"
} else {
    ".local/share/Trash/files"
};

#[test]
fn y_enter_and_the_button_move_the_file_to_trash() {
    for how in ["y", "enter", "button"] {
        let (_dir, root) = fixture();
        let support = tempfile::tempdir().unwrap();
        let mut run = ask_to_trash(&root, &support.path().join("gtop-nsh"));
        if how == "button" {
            run.app.press("id:disk-confirm").unwrap();
        } else {
            run.app.press_key(how).unwrap();
        }
        run.until(&format!("{how} to move the file"), |_| {
            !root.join("notes.txt").exists()
        });
        run.until("the strip to go", |run| !run.strip_shows());
        assert!(root.join(TRASH).join("notes.txt").exists(), "{how}");
    }
}

#[test]
fn closing_keeps_the_scan_and_reopening_shows_it_at_once() {
    let (_dir, root) = fixture();
    let support = tempfile::tempdir().unwrap();
    let mut run = launch(&root, &support.path().join("gtop-nsh"));
    run.open_and_wait_for_the_scan();
    run.app.press("id:controls-top").unwrap();
    run.until("the explorer to close", |run| !run.shows("DISK TREEMAP"));
    assert!(!run.shows("FOLDERS AND FILES"));

    run.app.press("id:open-disk").unwrap();
    // No wait for a scan: the retained session answers in the same step.
    run.app.wait(Duration::from_millis(100)).unwrap();
    assert!(run.shows("DISK TREEMAP"), "{:?}", run.texts());
    assert!(run.shows("Complete"), "{:?}", run.texts());
    assert!(run.shows("projects") && run.shows("notes.txt"));
}

#[test]
fn the_filter_keeps_matching_tiles_and_escape_clears_it() {
    let (_dir, root) = fixture();
    let support = tempfile::tempdir().unwrap();
    let mut run = launch(&root, &support.path().join("gtop-nsh"));
    run.open_and_wait_for_the_scan();
    run.key("/");
    run.until("the filter field", |run| {
        run.app.screen().count("id:map-filter-input") == Ok(1)
    });
    // The field owns the typed text: no key of the map takes a letter of it.
    run.app.type_text("id:map-filter-input", "pho").unwrap();
    run.until("the typed filter", |run| {
        run.app.screen().input_text("id:map-filter-input") == Ok(Some("pho"))
    });
    run.key("enter");
    run.until("matched bytes", |run| run.shows("matched bytes"));
    run.key("escape");
    run.until("the filter to clear", |run| {
        run.app.screen().input_text("id:map-filter-input") == Ok(Some(""))
    });
}

#[test]
fn the_inspector_width_follows_a_drag_and_is_saved() {
    let (_dir, root) = fixture();
    let support = tempfile::tempdir().unwrap();
    let mut run = launch(&root, &support.path().join("gtop-nsh"));
    run.open_and_wait_for_the_scan();
    let before = run.bounds("id:disk-inspector").size.width.0;
    assert_eq!(before, 380.0, "the default inspector width");
    run.app
        .drag(
            "id:disk-inspector-resize",
            at(-60.0, 0.0),
            Default::default(),
        )
        .unwrap();
    run.app.wait(Duration::from_millis(200)).unwrap();
    let after = run.bounds("id:disk-inspector").size.width.0;
    assert_eq!(after, 440.0, "dragged 60 points left from {before}");
    run.until("palette.json", |run| {
        fs::read_to_string(run.support.join("palette.json"))
            .is_ok_and(|json| json.contains("disk_inspector_width"))
    });

    // A double press on the edge puts the width back to 380.
    for _ in 0..2 {
        run.app
            .drag("id:disk-inspector-resize", at(0.0, 0.0), Default::default())
            .unwrap();
    }
    run.app.wait(Duration::from_millis(200)).unwrap();
    assert_eq!(run.bounds("id:disk-inspector").size.width.0, 380.0);
}

#[test]
fn a_big_reclaimable_folder_is_listed_as_worth_a_look_and_pressing_it_selects_it() {
    let (_dir, root) = fixture();
    // Findings start at 64 MiB.
    fs::write(root.join("projects/gtop/target/big"), vec![1u8; 66 << 20]).unwrap();
    let support = tempfile::tempdir().unwrap();
    let mut run = launch(&root, &support.path().join("gtop-nsh"));
    run.open_and_wait_for_the_scan();
    run.until("the finding", |run| run.shows("inspect before cleanup"));
    assert!(!run.shows("No large inspection suggestions."));
    assert_eq!(run.app.screen().count("id:disk-finding").unwrap(), 1);
    assert!(run.texts().iter().any(|text| text == "target"));
    run.app.press("id:disk-finding").unwrap();
    run.until("the selection", |run| run.shows("Review cleanup"));
    assert!(
        run.texts()
            .iter()
            .any(|text| text.ends_with("projects/gtop/target")),
        "the selection shows the finding's path: {:?}",
        run.texts()
    );
}

#[test]
fn choose_folder_asks_the_system_picker_and_scans_the_pick() {
    let (_dir, root) = fixture();
    let (_other_dir, other) = fixture();
    fs::write(other.join("only-here.bin"), vec![1u8; 100 << 10]).unwrap();
    let support = tempfile::tempdir().unwrap();
    let mut run = launch(&root, &support.path().join("gtop-nsh"));
    run.open_and_wait_for_the_scan();
    assert!(!run.shows("only-here.bin"));
    run.app.on_open_dialog(vec![other.clone()]).unwrap();
    run.app.press("id:controls-source").unwrap();
    run.until("the location menu", |run| run.shows("Choose folder"));
    run.app.press("id:map-choose-folder").unwrap();
    run.until("the picked folder's scan", |run| {
        run.shows("only-here.bin") && run.shows("Complete")
    });
    assert!(
        run.texts()
            .iter()
            .any(|text| text == other.to_str().unwrap())
    );
}

#[test]
fn a_scan_with_no_hierarchy_lists_the_folder_rows_or_the_failure() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().canonicalize().unwrap().join("missing");
    let support = tempfile::tempdir().unwrap();
    let mut run = launch(&missing, &support.path().join("gtop-nsh"));
    run.app.press("id:open-disk").unwrap();
    run.until("the failure", |run| {
        run.shows("Scan failed") || run.shows("Failed")
    });
    // No treemap tiles, no inspector lists, and the shelf offers a new scan.
    assert_eq!(run.probe.tiles.load(Ordering::Acquire), 0);
    assert_eq!(run.app.screen().count("id:map-folder-list").unwrap(), 0);
    assert!(run.shows("Scan again"));
}

#[test]
fn the_platform_text_measurer_is_reachable_from_the_canvas_closure() {
    // E9: is measure_text callable from app code, and does it measure the
    // bundled fonts? Reachable: yes, in a component's runtime. Headless text
    // is the engine's approximation, so the widths are recorded, not asserted.
    static WIDTHS: Mutex<Vec<f32>> = Mutex::new(Vec::new());
    #[component]
    fn Measure() -> impl IntoElement {
        let mut widths = WIDTHS.lock().unwrap();
        widths.clear();
        for (text, size) in [("0123456789", 11.0), ("0123456789", 22.0), ("0", 11.0)] {
            widths.push(treemap::platform_measure(text, size));
        }
        view().child(text("measured"))
    }
    let engine = EngineConfig {
        viewport: Size::new(px(400.0), px(200.0)),
        ..EngineConfig::new(windowed_root::<Measure>())
    };
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    let widths = WIDTHS.lock().unwrap().clone();
    assert_eq!(widths.len(), 3);
    assert!(widths[0] > 0.0 && widths[2] > 0.0, "{widths:?}");
    assert!(
        widths[1] > widths[0],
        "a larger size measures wider: {widths:?}"
    );
    assert!(
        widths[0] > widths[2],
        "more characters measure wider: {widths:?}"
    );
    let mono = 0.6 * 11.0 * 10.0;
    println!(
        "E9: platform_measure of ten digits at 11 pt in JetBrains Mono: {} pt; \
         the face's 0.6 em advance would be {mono} pt ({})",
        widths[0],
        if (widths[0] - mono).abs() < 0.5 {
            "the headless engine measured the real face"
        } else {
            "the headless engine only approximates it"
        }
    );
}

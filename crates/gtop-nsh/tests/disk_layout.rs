//! The frames, texts and styles of the disk explorer and of the two questions, case by
//! case, against the file `disk-layout.txt`: what the Rust drawing gave.
//! `GTOP_DISK_LAYOUT_DUMP=<path>` writes what this run shows instead.
//!
//! macOS only: the file holds the sizes the file system of a Mac reports and the text
//! of the macOS Trash. The scan volume's own lines follow the machine, so their frames
//! are left out. Each run makes its tree in a folder of its own, whose name is as long
//! as [`NAME`] and is written as it: the Trash question and the crumbs wrap the path.
#![cfg(target_os = "macos")]

mod common;

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, SyncSender},
    },
    time::{Duration, Instant},
};

use gtop_disk::treemap::TileKind;
use gtop_model::{disk_scan::ScanState, disk_session::DiskSession};
use gtop_nsh::{
    AppConfig, Source,
    disk::{Explorer, PaintProbe, install},
    treemap::layout_tiles,
};
use nsh_core::{NodeId, Point, Points, Size, prelude::*};
use nsh_testing::Headless;

/// What the file says in place of the folder a run made.
const NAME: &str = "gtop-disk-layout";

/// The two ends of a held scan: it says when it waits, and waits to be told to go on.
type Gate = (Receiver<()>, SyncSender<()>);
static GATE: Mutex<Option<Gate>> = Mutex::new(None);
/// What the treemap of the app drew last: its canvas size.
static PAINTED: Mutex<Option<Arc<PaintProbe>>> = Mutex::new(None);

/// Where the grouped tail of the scan of `root` lies on the app's treemap.
fn tail_at(root: &Path) -> Point<Points> {
    let mut disk = DiskSession::with_home_and_visibility(root.to_path_buf(), false);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !disk
        .folder
        .as_ref()
        .is_some_and(|folder| folder.state == ScanState::Complete && folder.hierarchy.is_some())
    {
        assert!(Instant::now() < deadline, "the scan never finished");
        std::thread::sleep(Duration::from_millis(5));
        disk.consume_mailbox();
    }
    let probe = PAINTED.lock().unwrap().clone().expect("a mounted treemap");
    let size = *probe.canvas.lock().unwrap();
    let hierarchy = disk.folder.as_ref().unwrap().hierarchy.clone();
    let tiles = layout_tiles(&disk.map, hierarchy.as_ref(), size);
    let tail = tiles
        .iter()
        .find(|tile| matches!(tile.kind, TileKind::Others { .. }))
        .expect("a grouped tail");
    Point::new(
        Points(tail.rect.x + tail.rect.w / 2.0),
        Points(tail.rect.y + tail.rect.h / 2.0),
    )
}

const IDS: [&str; 62] = [
    "disk",
    "controls-top",
    "controls-scan-shelf",
    "disk-root",
    "controls-source",
    "controls-previous-result",
    "controls-scan-status",
    "disk-cancel",
    "disk-rescan",
    "controls-navigation",
    "map-back",
    "map-forward",
    "controls-up",
    "map-crumb-0",
    "map-crumb-1",
    "map-siblings-0",
    "map-siblings-1",
    "map-sibling-menu",
    "map-sibling-entry",
    "map-mode-0",
    "map-mode-1",
    "map-mode-2",
    "map-filter",
    "map-filter-input",
    "controls-view",
    "map-hint",
    "disk-treemap",
    "map-kind-legend",
    "map-matched",
    "map-hover-path",
    "controls-help",
    "controls-disclosure",
    "disk-home",
    "disk-system",
    "map-choose-folder",
    "map-depth-less",
    "map-depth-more",
    "map-zoom-in",
    "map-zoom-out",
    "map-reset",
    "map-hidden",
    "map-apparent",
    "disk-inspector",
    "disk-inspector-resize",
    "disk-screws",
    "disk-body",
    "disk-selection",
    "disk-selection-name",
    "disk-current-path",
    "map-trash",
    "disk-findings",
    "disk-no-findings",
    "disk-finding",
    "map-folder-list",
    "map-entry",
    "disk-volume",
    "disk-confirmation",
    "disk-confirm",
    "disk-keep",
    "disk-status",
    "kill-confirmation",
    "confirm-kill",
];

fn write(root: &Path, path: &str, size: usize) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![1u8; size]).unwrap();
}

/// A tree with known sizes: enough files at the root for a grouped tail, and with
/// `finding` a reclaimable folder big enough to be worth a look. The folder goes when
/// the value does.
fn tree(finding: bool) -> (tempfile::TempDir, PathBuf) {
    let prefix = "gtop-layout-";
    let dir = tempfile::Builder::new()
        .prefix(prefix)
        .rand_bytes(NAME.len() - prefix.len())
        .tempdir_in("/private/tmp")
        .unwrap();
    let root = dir.path().to_path_buf();
    write(&root, "projects/gtop/Cargo.toml", 1 << 10);
    write(&root, "projects/gtop/src/main.rs", 64 << 10);
    write(&root, "projects/gtop/target/binary", 2 << 20);
    write(&root, "photos/img1.png", 512 << 10);
    write(&root, "notes.txt", 16 << 10);
    for number in 0..300 {
        write(&root, &format!("small-{number:03}"), 4096);
    }
    if finding {
        write(&root, "projects/gtop/target/big", 66 << 20);
    }
    (dir, root)
}

/// The button over the app that holds the next scan.
fn hold(explorer: Explorer) -> View {
    view()
        .test_id("hold-scan")
        .absolute()
        .z_index(1)
        .w(px(1.0))
        .h(px(1.0))
        .on_press(move || {
            *GATE.lock().unwrap() = explorer.with_session(|disk| disk.hold_next_scan());
        })
}

fn start(home: PathBuf, support: &Path, width: f32, height: f32) -> Headless {
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: gtop_model::test_data::snapshot,
        },
        support_dir: support.to_path_buf(),
        interval: Duration::from_secs(3600),
        probe: Default::default(),
    };
    let app = common::app_with(config, move |_| {
        let probe = Arc::new(PaintProbe::default());
        *PAINTED.lock().unwrap() = Some(probe.clone());
        let explorer = Owner::detached().run(|| Explorer::new(home, probe));
        install(explorer.clone());
        Some(hold(explorer))
    });
    let engine = common::engine(app, Size::<Points>::new(px(width), px(height)));
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    app
}

fn until(app: &mut Headless, what: &str, done: impl Fn(&Headless) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done(app) {
        assert!(
            Instant::now() < deadline,
            "{what} never happened: {:?}",
            app.screen().texts()
        );
        app.wait(Duration::from_millis(50)).unwrap();
    }
    app.wait(Duration::from_millis(600)).unwrap();
}

fn count(app: &Headless, id: &str) -> usize {
    app.screen().count(&format!("id:{id}")).unwrap_or(0)
}

fn shows(app: &Headless, part: &str) -> bool {
    app.screen()
        .texts()
        .iter()
        .any(|text| text.replace('\u{200a}', "").contains(part))
}

/// The nodes under the one with `test_id`, itself with them, without what is under the
/// nodes of `skipped`.
fn under(app: &Headless, test_id: &str, skipped: &str) -> Vec<String> {
    let nodes = app.screen().layout_nodes();
    let mut inside: HashSet<NodeId> = HashSet::new();
    let mut left_out: HashSet<NodeId> = HashSet::new();
    let mut frames = Vec::new();
    // Parents come before their children.
    for node in &nodes {
        let named = node.test_id.as_deref();
        if named == Some(test_id) || inside.contains(&node.parent) {
            inside.insert(node.id);
        } else {
            continue;
        }
        if left_out.contains(&node.parent) {
            left_out.insert(node.id);
            continue;
        }
        if named == Some(skipped) {
            left_out.insert(node.id);
        }
        let b = node.bounds;
        if !node.hidden && b.size.width.0 > 0.0 && b.size.height.0 > 0.0 {
            frames.push(format!(
                "box {:6.1} {:6.1} {:6.1} {:6.1}",
                b.origin.y.0, b.origin.x.0, b.size.width.0, b.size.height.0
            ));
        }
    }
    frames.sort();
    frames.dedup();
    frames
}

/// The selector of exactly `text`. A text that starts with a slash would else be read
/// as a regular expression.
fn exactly(text: &str) -> String {
    if !text.starts_with('/') {
        return format!("text:{text}");
    }
    let mut pattern = String::new();
    for c in text.chars() {
        if c.is_ascii_punctuation() && c != '<' && c != '>' {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    format!("text:/^{pattern}$/")
}

/// One line for each known id, each text and each box of the explorer or the strip,
/// with the folder of the run written as [`NAME`].
fn dump(app: &Headless, case: &str, root: &Path) -> String {
    let name = root.file_name().unwrap().to_str().unwrap();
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
        let shown = screen.count(&selector).unwrap();
        let first = format!("{selector} >> nth=0");
        if let Some((x, y, w, h)) = frame(&first) {
            out.push_str(&format!(
                "{id} x{shown}|{x:.1} {y:.1} {w:.1} {h:.1}|{}\n",
                screen
                    .view_style(&first)
                    .ok()
                    .flatten()
                    .map(|s| format!(
                        "bg {:08x?} border {:?} {:08x?}",
                        s.background_color, s.border_widths, s.border_colors
                    ))
                    .unwrap_or_default()
            ));
        }
    }
    let volume = frame("id:disk-volume");
    for scope in ["disk", "kill-confirmation"] {
        let mut seen = HashSet::new();
        for text in screen.texts() {
            if text.is_empty() || !seen.insert(text) {
                continue;
            }
            let selector = format!("id:{scope} >> {}", exactly(text));
            for nth in 0..screen.count(&selector).unwrap() {
                let one = format!("{selector} >> nth={nth}");
                let Some((x, y, w, h)) = frame(&one) else {
                    continue;
                };
                // The lines of the scan volume follow the free space of the machine.
                if volume.is_some_and(|(vx, vy, vw, vh)| {
                    x >= vx && x < vx + vw && y > vy + 20.0 && y < vy + vh
                }) {
                    continue;
                }
                let shown: String = text
                    .replace(name, NAME)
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
    }
    for line in under(app, "disk", "disk-volume").into_iter().chain(under(
        app,
        "kill-confirmation",
        "disk-volume",
    )) {
        out.push_str(&line);
        out.push('\n');
    }
    out
}

fn open(app: &mut Headless) {
    app.press_key("d").unwrap();
    until(app, "the scan", |app| {
        shows(app, "Complete") && count(app, "map-folder-list") == 1
    });
}

fn press(app: &mut Headless, selector: &str, what: &str, done: impl Fn(&Headless) -> bool) {
    app.press(selector).unwrap();
    until(app, what, done);
}

fn key(app: &mut Headless, key: &str, what: &str, done: impl Fn(&Headless) -> bool) {
    app.press_key(key).unwrap();
    until(app, what, done);
}

fn entry(name: &str) -> String {
    format!("id:map-entry >> text:/^.*{name}/ >> nth=0")
}

/// A border of no width shows no color.
fn visible(line: &str) -> String {
    const NONE: &str = "border [0pt, 0pt, 0pt, 0pt] [";
    match line.find(NONE) {
        Some(at) => format!("{}no border", &line[..at]),
        None => line.to_owned(),
    }
}

fn differences(expected: &str, actual: &str) -> Vec<String> {
    let cases = |text: &str| -> Vec<(String, Vec<String>)> {
        let mut cases: Vec<(String, Vec<String>)> = Vec::new();
        for line in text.lines() {
            if line.starts_with("== ") {
                cases.push((line.to_owned(), Vec::new()));
            } else if let Some((_, lines)) = cases.last_mut() {
                lines.push(visible(line));
            }
        }
        cases
    };
    let (expected, actual) = (cases(expected), cases(actual));
    let mut found = Vec::new();
    for ((case, want), (_, got)) in expected.iter().zip(&actual) {
        found.extend(
            want.iter()
                .filter(|line| !got.contains(line))
                .map(|line| format!("{case}: missing {line}")),
        );
        found.extend(
            got.iter()
                .filter(|line| !want.contains(line))
                .map(|line| format!("{case}: new {line}")),
        );
    }
    if expected.len() != actual.len() {
        found.push(format!(
            "{} cases, expected {}",
            actual.len(),
            expected.len()
        ));
    }
    found
}

#[test]
fn the_explorer_and_the_questions_keep_their_frames_and_styles() {
    let support = tempfile::tempdir().unwrap();
    let mut out = String::new();
    {
        let (_tree, root) = tree(false);
        let mut app = start(root.clone(), &support.path().join("a"), 1480.0, 900.0);
        open(&mut app);
        out += &dump(&app, "no selection, no findings", &root);
        press(&mut app, &entry("notes.txt"), "the selection", |app| {
            count(app, "map-trash") == 1
        });
        out += &dump(&app, "a selection", &root);
        press(&mut app, "id:map-trash", "the Trash strip", |app| {
            count(app, "disk-confirmation") == 1
        });
        out += &dump(&app, "the Trash strip", &root);
        key(&mut app, "n", "no strip", |app| {
            count(app, "disk-confirmation") == 0
        });
        let at = tail_at(&root);
        app.press_at("id:disk-treemap", at).unwrap();
        until(&mut app, "the grouped tail", |app| {
            shows(app, "Grouped items")
        });
        out += &dump(&app, "the grouped tail", &root);
        for (button, case) in [
            ("id:controls-source", "the scan location menu"),
            ("id:controls-view", "the view menu"),
            ("id:controls-help", "the keyboard help"),
        ] {
            press(&mut app, button, case, |app| {
                count(app, "controls-disclosure") == 1
            });
            out += &dump(&app, case, &root);
            key(&mut app, "escape", "no menu", |app| {
                count(app, "controls-disclosure") == 0
            });
        }
        app.press_key("/").unwrap();
        app.wait(Duration::from_millis(200)).unwrap();
        app.type_text("id:map-filter-input", "img").unwrap();
        until(&mut app, "the match line", |app| {
            shows(app, "matched bytes")
        });
        out += &dump(&app, "filtering with a match line", &root);
        key(&mut app, "enter", "the applied filter", |app| {
            !shows(app, "Enter applies")
        });
        key(&mut app, "escape", "no filter", |app| {
            !shows(app, "matched bytes")
        });
        press(&mut app, "id:map-siblings-0", "the sibling menu", |app| {
            count(app, "map-sibling-menu") == 1
        });
        out += &dump(&app, "the sibling menu", &root);
        key(&mut app, "escape", "no sibling menu", |app| {
            count(app, "map-sibling-menu") == 0
        });
        // The explorer covers the button: hold while it is closed.
        key(&mut app, "d", "no explorer", |app| count(app, "disk") == 0);
        app.press("id:hold-scan").unwrap();
        key(&mut app, "d", "the explorer again", |app| {
            count(app, "disk") == 1
        });
        app.press_key("r").unwrap();
        let (waits, resume) = GATE.lock().unwrap().take().expect("a gate");
        waits
            .recv_timeout(Duration::from_secs(30))
            .expect("a held scan");
        until(&mut app, "the running scan", |app| {
            count(app, "disk-cancel") == 1
        });
        out += &dump(&app, "a scan that runs", &root);
        resume.send(()).unwrap();
        until(&mut app, "the end of the scan", |app| {
            shows(app, "Complete")
        });
        key(&mut app, "d", "no explorer", |app| count(app, "disk") == 0);
        key(&mut app, "x", "the Kill strip", |app| {
            count(app, "kill-confirmation") == 1
        });
        out += &dump(&app, "the Kill strip", &root);
    }
    {
        let (_tree, root) = tree(true);
        let mut app = start(root.clone(), &support.path().join("b"), 1480.0, 900.0);
        open(&mut app);
        until(&mut app, "the finding", |app| {
            count(app, "disk-finding") == 1
        });
        out += &dump(&app, "findings", &root);
        for (button, hint, case) in [
            ("id:map-mode-1", "Area = file count", "file count mode"),
            ("id:map-mode-2", "colour = newest write", "age mode"),
            (
                "id:map-mode-0",
                "Area = allocated space",
                "space mode again",
            ),
        ] {
            press(&mut app, button, case, |app| shows(app, hint));
            out += &dump(&app, case, &root);
        }
        press(&mut app, &entry("projects"), "the selection", |app| {
            count(app, "map-trash") == 1
        });
        key(&mut app, "enter", "the folder", |app| {
            count(app, "map-crumb-1") == 1 && shows(app, "gtop/")
        });
        press(&mut app, "id:map-siblings-1", "the sibling rows", |app| {
            count(app, "map-sibling-entry") == 2
        });
        out += &dump(&app, "the sibling menu in a folder", &root);
    }
    {
        let (_tree, root) = tree(false);
        let missing = root.join("missing");
        let mut app = start(missing, &support.path().join("c"), 1480.0, 900.0);
        key(&mut app, "d", "the failure", |app| {
            shows(app, "Scan failed")
        });
        out += &dump(&app, "a failed scan", &root);
    }
    {
        let (_tree, root) = tree(true);
        let mut app = start(root.clone(), &support.path().join("d"), 1200.0, 720.0);
        open(&mut app);
        press(&mut app, &entry("notes.txt"), "the selection", |app| {
            count(app, "map-trash") == 1
        });
        out += &dump(&app, "smallest, a selection", &root);
        press(&mut app, "id:controls-view", "the view menu", |app| {
            count(app, "controls-disclosure") == 1
        });
        out += &dump(&app, "smallest, the view menu", &root);
        key(&mut app, "escape", "no menu", |app| {
            count(app, "controls-disclosure") == 0
        });
        press(&mut app, "id:map-trash", "the Trash strip", |app| {
            count(app, "disk-confirmation") == 1
        });
        out += &dump(&app, "smallest, the Trash strip", &root);
        key(&mut app, "n", "no strip", |app| {
            count(app, "disk-confirmation") == 0
        });
        key(&mut app, "d", "no explorer", |app| count(app, "disk") == 0);
        key(&mut app, "x", "the Kill strip", |app| {
            count(app, "kill-confirmation") == 1
        });
        out += &dump(&app, "smallest, the Kill strip", &root);
    }
    if let Some(path) = std::env::var_os("GTOP_DISK_LAYOUT_DUMP") {
        std::fs::write(&path, &out).unwrap();
        return;
    }
    let expected = include_str!("disk-layout.txt");
    let found = differences(expected, &out);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

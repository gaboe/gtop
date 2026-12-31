//! What TSX gets from the disk explorer and what its presses and the two questions
//! can do. The explorer scans a tree the test made; the kill is the fixture's, which
//! records it and signals nothing.

mod common;

use std::{
    fs,
    path::PathBuf,
    process::{Child, Command},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use gtop_core::Snapshot;
use gtop_model::{disk_session::ScanActivity, model::ProcessKey, test_data};
use gtop_nsh::{
    AppConfig, Source,
    details::{fixture_kills, fixture_reset, projection::ProcessDetails},
    disk::{Explorer, PaintProbe, install, projection::Disk},
    refresh::Probe,
    tsx,
};
use nsh_core::{MountItem, Point, Points, Size, platform::Os, prelude::*, time::Clock};
use nsh_testing::Headless;

static ONE_APP: Mutex<()> = Mutex::new(());
/// What the "poke" button does next: the views run on the engine's thread, so the
/// explorer is changed from a press.
static NEXT: Mutex<Option<Poke>> = Mutex::new(None);
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
/// A process the test itself started: the snapshot lists it while it runs.
static CHILD: Mutex<Option<Child>> = Mutex::new(None);
/// Presses of the button that only holds the keyboard.
static OTHER: AtomicUsize = AtomicUsize::new(0);
/// 0: the fixture's processes; 1: without cargo; 2: another process under its pid.
static CARGO: AtomicUsize = AtomicUsize::new(0);
static SAMPLES: AtomicU64 = AtomicU64::new(0);
static GATE: Mutex<Option<(mpsc::Receiver<()>, mpsc::SyncSender<()>)>> = Mutex::new(None);

enum Poke {
    /// The scan counted more bytes: a step that changes only the scan's status.
    Bytes(u64),
    Enter(PathBuf),
    /// Reads the state a test asserts, as [`Seen`].
    Look,
    /// A late call of the Trash answer.
    Answer(u64, bool),
    /// A late call of the Kill answer.
    AnswerKill(u32, bool),
    HoldScan,
    /// Late calls of the explorer's buttons.
    Orders,
    /// Asks to trash the selected item and presses `key` before anything is drawn.
    AskAndPress(&'static str),
    Palette(usize),
    FocusOther,
    /// Puts the caret of the filter field after its first `n` letters.
    Caret(u32),
}

#[derive(Debug, Clone, Default)]
struct Seen {
    proposal: u64,
    folder: String,
    scanning: bool,
    mode: String,
    trash_answers: u32,
    /// The number of the last Kill question.
    question: u32,
}

fn snapshot() -> Snapshot {
    SAMPLES.fetch_add(1, Ordering::SeqCst);
    let mut snapshot = test_data::snapshot();
    let processes = Arc::make_mut(&mut snapshot.processes);
    match CARGO.load(Ordering::SeqCst) {
        1 => processes.retain(|process| process.name != "cargo"),
        2 => {
            for process in processes.iter_mut().filter(|p| p.name == "cargo") {
                process.start_time += 1;
            }
        }
        _ => {}
    }
    if let Some(child) = CHILD.lock().unwrap().as_mut()
        && child.try_wait().unwrap().is_none()
    {
        let mut entry = processes[0].clone();
        entry.pid = child.id();
        entry.name = "own-child".to_owned();
        processes.push(entry);
    }
    snapshot
}

struct Run {
    app: Headless,
    probe: Arc<Probe>,
    root: PathBuf,
    _dir: tempfile::TempDir,
    _support: tempfile::TempDir,
    _guard: MutexGuard<'static, ()>,
}

/// The test's two views over the app: one changes what the test asks for, one
/// takes the keyboard focus.
fn poke_buttons(explorer: Explorer) -> View {
    let other = element_ref();
    let poke = view()
        .test_id("poke")
        .absolute()
        .z_index(1)
        .w(px(1.0))
        .h(px(1.0))
        .on_press(move || match NEXT.lock().unwrap().take() {
            Some(Poke::Bytes(bytes)) => {
                explorer.with_session(|disk| disk.scan_bytes = Some(bytes));
            }
            Some(Poke::Enter(path)) => {
                explorer.with_session(|disk| disk.enter(path));
            }
            Some(Poke::Look) => {
                let question = tsx::details_state().question_number();
                let seen = explorer.with_session(|disk| Seen {
                    proposal: disk.proposal_id,
                    folder: disk
                        .folder
                        .as_ref()
                        .map(|f| f.path.display().to_string())
                        .unwrap_or_default(),
                    scanning: disk
                        .session
                        .as_ref()
                        .is_some_and(|s| s.activity == ScanActivity::Running),
                    mode: format!("{:?}", disk.map.mode),
                    trash_answers: disk.trash_answers,
                    question,
                });
                *SEEN.lock().unwrap() = Some(seen.unwrap_or(Seen {
                    question,
                    ..Seen::default()
                }));
            }
            Some(Poke::AnswerKill(number, yes)) => {
                ProcessDetails::answer_kill(number, yes, &mut ModuleCx::default());
            }
            Some(Poke::Orders) => {
                let cx = &mut ModuleCx::default();
                Disk::command("disk-rescan".into(), cx);
                Disk::command("map-choose-folder".into(), cx);
                Disk::set_mode("map-mode-1".into(), cx);
            }
            Some(Poke::AskAndPress(key)) => {
                explorer.with_session(|disk| {
                    let row = disk.map_row().expect("a selection");
                    disk.request_trash(&row);
                    let deadline = Instant::now() + Duration::from_secs(30);
                    while disk.confirmation.is_none() {
                        assert!(Instant::now() < deadline, "no proposal");
                        std::thread::yield_now();
                        disk.consume_mailbox();
                    }
                });
                tsx::keys().handle(key);
            }
            Some(Poke::Palette(index)) => tsx::palette_state().use_palette(index),
            Some(Poke::FocusOther) => other.focus(),
            Some(Poke::Caret(at)) => {
                let field = explorer.filter_field().expect("a filter field");
                field.set_selection(at, at);
            }
            Some(Poke::Answer(proposal, yes)) => {
                Disk::answer_trash(proposal.to_string(), yes, &mut ModuleCx::default());
            }
            Some(Poke::HoldScan) => {
                *GATE.lock().unwrap() = explorer.with_session(|disk| disk.hold_next_scan());
            }
            None => {}
        });
    let other_button = view()
        .test_id("other")
        .element_ref(&other)
        .focusable(true)
        .absolute()
        .right_0()
        .w(px(1.0))
        .h(px(1.0))
        .on_press(|| {
            OTHER.fetch_add(1, Ordering::SeqCst);
        });
    view().child(poke).child(other_button)
}

fn launch() -> Run {
    launch_on(None)
}

/// The app on a clock that only the test moves, so it can stand between a layout
/// and the next display frame.
const FRAME: Duration = Duration::from_millis(16);

fn launch_between_frames() -> Run {
    launch_on(Some(Clock::manual(std::time::SystemTime::now())))
}

fn launch_on(clock: Option<Clock>) -> Run {
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    CARGO.store(0, Ordering::SeqCst);
    fixture_reset();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (path, size) in [
        ("notes.txt", 16 << 10),
        ("photos/img1.png", 512 << 10),
        ("projects/code.rs", 256 << 10),
        ("projects/deep/notes.md", 8 << 10),
    ]
    .into_iter()
    .map(|(path, size)| (path.to_owned(), size))
    .chain((0..40).map(|i| (format!("small-{i:02}"), 4096)))
    {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![1u8; size]).unwrap();
    }
    let support = tempfile::tempdir().unwrap();
    let config = AppConfig {
        source: Source::Fixture { snapshot },
        support_dir: support.path().join("gtop-nsh"),
        interval: Duration::from_millis(200),
        probe: Default::default(),
    };
    let probe = config.probe.clone();
    let home = root.clone();
    let app = common::app_with(config, move |_| {
        let explorer =
            Owner::detached().run(|| Explorer::new(home, Arc::new(PaintProbe::default())));
        install(explorer.clone());
        Some(poke_buttons(explorer))
    });
    let mut engine = common::engine(app, Size::new(px(1480.0), px(930.0)));
    engine.environment.os = Os::MacOs;
    if let Some(clock) = clock {
        engine.clock = clock;
    }
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    Run {
        app,
        probe,
        root,
        _dir: dir,
        _support: support,
        _guard: guard,
    }
}

impl Run {
    fn count(&self, id: &str) -> usize {
        self.app.screen().count(&format!("id:{id}")).unwrap_or(0)
    }

    fn shows(&self, part: &str) -> bool {
        let screen = self.app.screen();
        screen
            .texts()
            .iter()
            .any(|text| text.replace('\u{200a}', "").contains(part))
    }

    fn wait(&mut self) {
        self.app.wait(Duration::from_millis(300)).unwrap();
    }

    fn until(&mut self, what: &str, done: impl Fn(&Run) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !done(self) {
            assert!(
                Instant::now() < deadline,
                "{what} never happened: {:?}",
                self.app.screen().texts()
            );
            self.app.wait(Duration::from_millis(50)).unwrap();
        }
        self.wait();
    }

    fn open(&mut self) {
        self.app.press_key("d").unwrap();
        self.until("the scan", |run| {
            run.shows("Complete") && run.count("map-folder-list") == 1
        });
    }

    fn key(&mut self, key: &str) {
        self.app.press_key(key).unwrap();
        self.wait();
    }

    fn press(&mut self, id: &str) {
        self.app.press(&format!("id:{id}")).unwrap();
        self.wait();
    }

    /// The view with the test id `id`.
    fn node(&self, id: &str) -> nsh_core::NodeId {
        let nodes = self.app.screen().layout_nodes();
        let found = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id));
        found.unwrap_or_else(|| panic!("no {id}")).id
    }

    /// Presses the "poke" button by its view: the explorer's overlay covers it.
    fn poke(&mut self, poke: Poke) {
        *NEXT.lock().unwrap() = Some(poke);
        let button = self.node("poke");
        self.send(button, EventKind::Press);
    }

    fn look(&mut self) -> Seen {
        self.poke(Poke::Look);
        SEEN.lock().unwrap().clone().expect("a look")
    }

    fn select(&mut self, name: &str) {
        self.app
            .press(&format!("id:map-entry >> text:/^.*{name}/ >> nth=0"))
            .unwrap();
        let name = name.to_owned();
        self.until("the selection", move |run| {
            run.app
                .screen()
                .count(&format!("id:disk-selection-name >> text:{name}"))
                .unwrap_or(0)
                > 0
                || run.count("map-trash") == 1
        });
    }

    /// Starts a press on `id` and returns the view it is on.
    fn hold(&mut self, id: &str) -> nsh_core::NodeId {
        let target = self.target(id);
        self.send(target, EventKind::PressDown);
        target
    }

    fn target(&self, id: &str) -> nsh_core::NodeId {
        let found = self.app.screen().press_target(&format!("id:{id}"));
        found.unwrap().unwrap()
    }

    /// Ends the press that started on `target`.
    fn release(&mut self, target: nsh_core::NodeId) {
        self.send(target, EventKind::Press);
    }

    fn send(&mut self, target: nsh_core::NodeId, kind: EventKind) {
        self.dispatch(target, kind, 1);
        self.wait();
    }

    /// Queues one event of a press; the app takes it with what follows.
    fn dispatch(&mut self, target: nsh_core::NodeId, kind: EventKind, clicks: u8) {
        let payload = EventPayload::Press(nsh_core::PressEvent {
            position: Point::default(),
            page_position: Point::default(),
            modifiers: Default::default(),
            clicks: clicks.into(),
        });
        self.app
            .engine()
            .control()
            .dispatch_event(target, kind, payload);
    }

    /// Two clicks on `id`, the second one before the app drew anything.
    fn double_click(&mut self, id: &str) {
        let target = self.target(id);
        for clicks in [1, 2] {
            self.dispatch(target, EventKind::PressDown, clicks);
            self.dispatch(target, EventKind::Press, clicks);
        }
        self.wait();
    }

    /// A press on `id` and the Y key in one turn.
    fn click_and_y(&mut self, id: &str) {
        let target = self.hold(id);
        self.dispatch(target, EventKind::Press, 1);
        self.app.press_key("y").unwrap();
        self.wait();
    }

    /// The path under the pointer: the only text that names something in the tree.
    fn hovered(&self) -> String {
        let prefix = format!("{}/", self.root.display());
        let screen = self.app.screen();
        let texts = screen.texts();
        let found = texts.iter().find(|text| text.starts_with(&prefix));
        found.map_or_else(String::new, |text| (*text).to_owned())
    }

    /// How far the list `list` has moved its first row `row` from its own top.
    fn scrolled(&self, row: &'static str, list: &'static str) -> f32 {
        let nodes = self.app.screen().layout_nodes();
        let tops = |id: &'static str| {
            let named = nodes
                .iter()
                .filter(move |n| n.test_id.as_deref() == Some(id));
            named.map(|n| n.bounds.origin.y.0)
        };
        let first = tops(row).min_by(f32::total_cmp);
        first.expect("a row") - tops(list).next().expect("the list")
    }

    /// Moves the pointer to `at` in the view `target`.
    fn move_to(&mut self, target: nsh_core::NodeId, at: Point<Points>) {
        let event = nsh_core::MouseEvent::new(at, at, Default::default(), None);
        self.app.engine().control().dispatch_event(
            target,
            EventKind::MouseMove,
            EventPayload::Mouse(event),
        );
        self.wait();
    }

    fn file(&self, path: &str) -> bool {
        self.root.join(path).exists()
    }

    /// Where the Trash of the test's home keeps `name`.
    fn trashed(&self, name: &str) -> bool {
        let trash = if cfg!(target_os = "macos") {
            ".Trash"
        } else {
            ".local/share/Trash/files"
        };
        self.root.join(trash).join(name).exists()
    }

    fn updates(&self) -> [u64; 7] {
        std::array::from_fn(|i| self.probe.disk_updates[i].load(Ordering::SeqCst))
    }

    fn projections(&self) -> [u64; 7] {
        std::array::from_fn(|i| self.probe.disk_projections[i].load(Ordering::SeqCst))
    }
}

fn kills() -> Vec<ProcessKey> {
    fixture_kills().lock().unwrap().clone()
}

#[test]
fn a_hover_a_wheel_and_a_list_scroll_change_the_screen_and_send_nothing_to_tsx() {
    let mut run = launch();
    run.open();
    let drawings = Arc::new(Mutex::new(Vec::new()));
    let drawn = drawings.clone();
    run.app.observe(move |_, batch| {
        for item in &batch.items {
            if let MountItem::Canvas { id, drawing } = item {
                drawn.lock().unwrap().push((*id, format!("{drawing:?}")));
            }
        }
    });
    let map = run.node("disk-treemap");
    let painted = || {
        let drawings = drawings.lock().unwrap();
        let last = drawings.iter().rev().find(|(id, _)| *id == map);
        last.map(|(_, drawing)| drawing.clone())
    };
    let before = run.updates();
    // Two points of the map, each over its own tile.
    let size = run
        .app
        .screen()
        .layout("id:disk-treemap")
        .unwrap()
        .unwrap()
        .bounds
        .size;
    run.move_to(map, Point::new(px(20.0), px(40.0)));
    let first = run.hovered();
    assert_ne!(first, "", "no path under the pointer");
    run.move_to(
        map,
        Point::new(size.width - px(20.0), size.height - px(20.0)),
    );
    let second = run.hovered();
    assert_ne!(second, "", "no path under the pointer");
    assert_ne!(first, second, "the path did not follow the pointer");
    let at_rest = painted();
    run.app
        .wheel("id:disk-treemap", Point::new(px(0.0), px(200.0)))
        .unwrap();
    run.wait();
    assert!(painted().is_some(), "the wheel drew no map");
    assert_ne!(painted(), at_rest, "the wheel did not zoom the map");
    let top = run.scrolled("map-entry", "map-folder-list");
    run.app.scroll("id:map-entry >> nth=2", px(40.0)).unwrap();
    run.wait();
    assert_ne!(
        run.scrolled("map-entry", "map-folder-list"),
        top,
        "the list did not scroll"
    );
    assert_eq!(
        run.updates(),
        before,
        "shelf, crumbs, map, legend, menu, inspector, question"
    );
}

#[test]
fn a_scan_step_that_changes_only_the_status_sends_only_the_shelf() {
    let mut run = launch();
    run.open();
    let before = run.updates();
    run.poke(Poke::Bytes(123_000_000));
    run.until("the status", |run| run.shows("123.0 MB observed"));
    let after = run.updates();
    let sent: [u64; 7] = std::array::from_fn(|i| after[i] - before[i]);
    assert_eq!(
        sent,
        [1, 0, 0, 0, 0, 0, 0],
        "shelf, crumbs, map, legend, menu, inspector, question"
    );
}

#[test]
fn a_closed_explorer_computes_nothing_after_a_change_of_its_session() {
    let mut run = launch();
    run.open();
    run.key("d");
    run.until("the close", |run| run.count("disk") == 0);
    let before = run.projections();
    run.poke(Poke::Bytes(7));
    run.wait();
    assert_eq!(run.projections(), before);
}

#[test]
fn a_held_trash_answer_does_not_answer_the_next_question() {
    let mut run = launch();
    run.open();
    run.select("notes.txt");
    run.press("map-trash");
    run.until("the question", |run| run.count("disk-confirm") == 1);
    let first = run.look().proposal;
    let held = run.hold("disk-confirm");
    run.key("n");
    run.key("x");
    run.until("the next question", |run| run.count("disk-confirm") == 1);
    let second = run.look().proposal;
    assert_ne!(first, second);
    run.release(held);
    assert!(run.file("notes.txt"), "the held answer moved the file");
    assert_eq!(
        run.count("disk-confirm"),
        1,
        "the next question still waits"
    );
    // A call that names the earlier question does nothing either way.
    run.poke(Poke::Answer(first, true));
    assert!(run.file("notes.txt"), "a late answer moved the file");
    run.poke(Poke::Answer(first, false));
    assert_eq!(
        run.count("disk-confirm"),
        1,
        "a late Keep dropped the question"
    );
    run.poke(Poke::Answer(second, true));
    run.until("the move", |run| !run.file("notes.txt"));
    assert!(run.trashed("notes.txt"));
}

#[test]
fn a_click_and_a_key_in_one_turn_move_the_file_once() {
    let mut run = launch();
    run.open();
    run.select("notes.txt");
    run.press("map-trash");
    run.until("the question", |run| run.count("disk-confirm") == 1);
    run.click_and_y("disk-confirm");
    run.until("the move", |run| !run.file("notes.txt"));
    assert_eq!(run.look().trash_answers, 1, "accepted answers");
    assert!(run.trashed("notes.txt"));
    assert!(!run.trashed("notes.txt 2"), "moved twice");
    assert!(!run.shows("refused") && !run.shows("unconfirmed"));
}

#[test]
fn a_held_crumb_does_nothing_after_the_folder_changed() {
    let mut run = launch();
    run.open();
    run.poke(Poke::Enter(run.root.join("photos")));
    run.until("the photos", |run| {
        run.count("map-crumb-1") == 1 && run.shows("img1.png")
    });
    let held = run.hold("map-crumb-1");
    // Two levels down another branch: the same button now names "projects".
    run.poke(Poke::Enter(run.root.join("projects/deep")));
    run.until("the other branch", |run| {
        run.count("map-crumb-2") == 1 && run.shows("notes.md")
    });
    assert_eq!(
        run.target("map-crumb-1"),
        held,
        "the button under the press stays"
    );
    let before = run.look().folder;
    run.release(held);
    assert_eq!(
        run.look().folder,
        before,
        "the held crumb changed the folder"
    );
}

#[test]
fn a_held_review_cleanup_asks_about_neither_item_after_another_was_selected() {
    let mut run = launch();
    run.open();
    run.select("notes.txt");
    let held = run.hold("map-trash");
    run.select("photos");
    run.until("the other selection", |run| run.shows("photos"));
    assert_eq!(
        run.target("map-trash"),
        held,
        "the button under the press stays"
    );
    run.release(held);
    assert_eq!(
        run.count("disk-confirm"),
        0,
        "a question for {:?}",
        run.app.screen().texts()
    );
}

/// Mode, scan step and palette in turn: the field keeps its text, caret and keyboard.
#[test]
fn the_filter_keeps_its_text_and_caret_over_a_mode_a_scan_step_and_a_palette() {
    let mut run = launch();
    run.open();
    run.key("/");
    run.app.type_text("id:map-filter-input", "img").unwrap();
    run.until("the match line", |run| run.shows("matched bytes"));
    let field = run.node("map-filter-input");
    let typed = |run: &Run| {
        let screen = run.app.screen();
        let text = screen.input_field_text("id:map-filter-input").unwrap();
        text.map(str::to_owned).unwrap_or_default()
    };
    // The caret goes between "m" and "g".
    run.poke(Poke::Caret(2));
    run.press("map-mode-1");
    run.key("x");
    assert_eq!(typed(&run), "imxg", "after the mode");
    run.poke(Poke::Bytes(5_000_000));
    run.key("y");
    assert_eq!(typed(&run), "imxyg", "after the scan step");
    run.poke(Poke::Palette(1));
    run.key("z");
    assert_eq!(typed(&run), "imxyzg", "after the palette");
    assert_eq!(run.node("map-filter-input"), field, "after the palette");
}

#[test]
fn the_list_keeps_its_scroll_over_a_scan_step_a_mode_and_a_palette() {
    let mut run = launch();
    run.open();
    let top = run.scrolled("map-entry", "map-folder-list");
    run.app.scroll("id:map-entry >> nth=2", px(200.0)).unwrap();
    run.wait();
    let scrolled = run.scrolled("map-entry", "map-folder-list");
    assert_ne!(scrolled, top, "the list did not scroll");
    run.poke(Poke::Bytes(5_000_000));
    assert_eq!(
        run.scrolled("map-entry", "map-folder-list"),
        scrolled,
        "after the scan step"
    );
    run.press("map-mode-1");
    assert_eq!(
        run.scrolled("map-entry", "map-folder-list"),
        scrolled,
        "after the mode"
    );
    run.poke(Poke::Palette(1));
    assert_eq!(
        run.scrolled("map-entry", "map-folder-list"),
        scrolled,
        "after the palette"
    );
}

#[test]
fn the_findings_keep_their_scroll_over_a_scan_step_a_mode_and_a_palette() {
    let mut run = launch();
    for project in ["projects/one", "projects/two"] {
        let project = run.root.join(project);
        fs::create_dir_all(project.join("target")).unwrap();
        fs::write(project.join("Cargo.toml"), vec![1u8; 1024]).unwrap();
        fs::write(project.join("target/big"), vec![1u8; 66 << 20]).unwrap();
    }
    run.open();
    run.until("the findings", |run| run.count("disk-findings") == 1);
    let scrolled = |run: &Run| run.scrolled("disk-finding", "disk-findings");
    let top = scrolled(&run);
    run.app.scroll("id:disk-findings", px(200.0)).unwrap();
    run.wait();
    let moved = scrolled(&run);
    assert_ne!(moved, top, "the findings did not scroll");
    run.poke(Poke::Bytes(5_000_000));
    assert_eq!(scrolled(&run), moved, "after the scan step");
    run.press("map-mode-1");
    assert_eq!(scrolled(&run), moved, "after the mode");
    run.poke(Poke::Palette(1));
    assert_eq!(scrolled(&run), moved, "after the palette");
}

#[test]
fn a_crumb_has_an_arrow_only_when_its_menu_has_rows() {
    let mut run = launch();
    run.open();
    assert_eq!(run.count("map-crumb-0"), 1);
    assert_eq!(run.count("map-siblings-0"), 0, "the scan root");
    run.select("projects");
    run.key("enter");
    run.until("the folder", |run| run.count("map-crumb-1") == 1);
    assert_eq!(run.count("map-siblings-0"), 0, "the scan root");
    assert_eq!(run.count("map-siblings-1"), 1);
}

#[test]
fn the_siblings_keep_their_scroll_over_a_scan_step_and_a_palette() {
    let mut run = launch();
    for folder in 0..12 {
        let folder = run.root.join(format!("folder-{folder:02}"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("file"), vec![1u8; 1 << 20]).unwrap();
    }
    run.open();
    run.select("folder-00");
    run.key("enter");
    run.until("the folder", |run| run.count("map-crumb-1") == 1);
    run.press("map-siblings-1");
    run.until("the rows", |run| run.count("map-sibling-entry") > 2);
    let scrolled = |run: &Run| run.scrolled("map-sibling-entry", "map-sibling-menu");
    let top = scrolled(&run);
    run.app
        .scroll("id:map-sibling-entry >> nth=2", px(100.0))
        .unwrap();
    run.wait();
    let moved = scrolled(&run);
    assert_ne!(moved, top, "the siblings did not scroll");
    run.poke(Poke::Bytes(5_000_000));
    assert_eq!(scrolled(&run), moved, "after the scan step");
    run.poke(Poke::Palette(1));
    assert_eq!(scrolled(&run), moved, "after the palette");
}

#[test]
fn held_buttons_stay_over_a_scan_step() {
    let mut run = launch();
    run.open();
    // A held Scan again over a scan step still scans.
    run.poke(Poke::HoldScan);
    let held = run.hold("disk-rescan");
    run.poke(Poke::Bytes(9_000_000));
    assert_eq!(
        run.target("disk-rescan"),
        held,
        "the button under the press was made again"
    );
    run.release(held);
    run.until("the scan", |run| run.count("disk-cancel") == 1);
    let held = run.hold("disk-cancel");
    run.poke(Poke::Bytes(11_000_000));
    assert_eq!(run.target("disk-cancel"), held);
    // The held scan goes on only after the press.
    run.release(held);
    let gate = GATE.lock().unwrap().take().expect("a held scan");
    gate.0.recv_timeout(Duration::from_secs(30)).unwrap();
    gate.1.send(()).unwrap();
    run.until("the cancel", |run| run.shows("Cancelled"));
}

#[test]
fn the_kill_question_takes_the_keyboard_once() {
    let mut run = launch();
    ask_to_kill(&mut run);
    run.app.type_text("id:search", "a").unwrap();
    run.wait();
    run.poke(Poke::Palette(1));
    run.key("y");
    let typed = run.app.screen().input_text("id:search").unwrap();
    assert_eq!(typed, Some("ay"), "the question took the keyboard again");
    assert_eq!(kills(), []);
}

/// Selects cargo and asks to kill it with the panel's button.
fn ask_to_kill(run: &mut Run) {
    run.app.wait_for("label:/^cargo PID /").unwrap();
    run.app.press("label:/^cargo PID /").unwrap();
    run.until("the details", |run| run.count("kill") == 1);
    run.press("kill");
    run.until("the question", |run| run.count("confirm-kill") == 1);
}

#[test]
fn a_held_kill_kills_nothing_once_the_process_exited_or_was_replaced() {
    for change in [1, 2] {
        let mut run = launch();
        ask_to_kill(&mut run);
        let held = run.hold("confirm-kill");
        CARGO.store(change, Ordering::SeqCst);
        let from = SAMPLES.load(Ordering::SeqCst);
        run.until("the question to go", |run| {
            SAMPLES.load(Ordering::SeqCst) > from + 1 && run.count("confirm-kill") == 0
        });
        run.release(held);
        assert_eq!(kills(), [], "change {change}");
    }
}

#[test]
fn a_held_kill_does_not_answer_the_next_question_and_kills_once() {
    let mut run = launch();
    ask_to_kill(&mut run);
    let held = run.hold("confirm-kill");
    run.key("n");
    assert_eq!(run.count("confirm-kill"), 0, "N keeps");
    run.key("x");
    run.until("the next question", |run| run.count("confirm-kill") == 1);
    // New buttons: the press that began on the first question has nothing to end on.
    assert_ne!(
        run.target("confirm-kill"),
        held,
        "the next question has new buttons"
    );
    // The release reaches the button that was removed, with the number of its question.
    run.release(held);
    assert_eq!(kills(), [], "the held Kill answered the next question");
    let next = run.target("confirm-kill");
    run.release(next);
    assert_eq!(kills(), [], "a release without a press answered");
    let held = run.hold("confirm-kill");
    run.release(held);
    run.release(held);
    run.until("the kill", |_| !kills().is_empty());
    assert_eq!(kills().len(), 1, "killed once");
}

#[test]
fn a_late_call_of_an_earlier_kill_question_does_nothing() {
    let mut run = launch();
    ask_to_kill(&mut run);
    let first = run.look().question;
    run.key("n");
    run.key("x");
    run.until("the next question", |run| run.count("confirm-kill") == 1);
    let second = run.look().question;
    assert_ne!(first, second, "each opening has its own number");
    run.poke(Poke::AnswerKill(first, true));
    assert_eq!(kills(), [], "a late Kill sent a signal");
    run.poke(Poke::AnswerKill(first, false));
    assert_eq!(
        run.count("confirm-kill"),
        1,
        "a late Keep dropped the question"
    );
    run.poke(Poke::AnswerKill(second, true));
    run.until("the kill", |_| !kills().is_empty());
}

#[test]
fn a_key_before_the_kill_question_is_drawn_does_nothing() {
    for answer in ["y", "enter", "n", "escape"] {
        let mut run = launch();
        run.app.wait_for("label:/^cargo PID /").unwrap();
        run.app.press("label:/^cargo PID /").unwrap();
        run.until("the details", |run| run.count("kill") == 1);
        run.app.press_keys(&["x", answer]).unwrap();
        run.until("the question or its answer", |run| {
            run.count("confirm-kill") == 1 || !kills().is_empty()
        });
        assert_eq!(kills(), [], "{answer} answered a question nobody saw");
        run.key("y");
        run.until("the kill", |_| !kills().is_empty());
    }
}

#[test]
fn a_key_before_the_trash_question_is_drawn_does_nothing() {
    for answer in ["y", "enter", "n", "escape"] {
        let mut run = launch();
        run.open();
        run.select("notes.txt");
        run.poke(Poke::AskAndPress(answer));
        run.until("the question or its answer", |run| {
            run.count("disk-confirm") == 1 || !run.file("notes.txt")
        });
        assert!(
            run.file("notes.txt"),
            "{answer} moved a file nobody was asked about"
        );
        assert_eq!(
            run.count("disk-confirm"),
            1,
            "{answer} dropped the question"
        );
        run.key("y");
        run.until("the move", |run| !run.file("notes.txt"));
    }
}

#[test]
fn a_key_after_the_layout_and_before_the_next_frame_does_not_kill() {
    let mut run = launch_between_frames();
    run.app.wait_for("label:/^cargo PID /").unwrap();
    run.app.press("label:/^cargo PID /").unwrap();
    run.until("the details", |run| run.count("kill") == 1);
    run.app.pause_clock().unwrap();
    run.key("x");
    run.until("the question", |run| run.count("confirm-kill") == 1);
    run.key("y");
    assert_eq!(kills(), [], "y answered before the question was on screen");
    // One frame may be one that was asked for before this layout.
    run.app.run_for(FRAME).unwrap();
    run.key("y");
    assert_eq!(kills(), [], "y answered after one frame");
    run.app.resume_clock().unwrap();
    run.wait();
    run.key("y");
    run.until("the kill", |_| !kills().is_empty());
}

#[test]
fn a_key_after_the_layout_and_before_the_next_frame_does_not_trash() {
    let mut run = launch_between_frames();
    run.open();
    run.select("notes.txt");
    run.app.pause_clock().unwrap();
    run.press("map-trash");
    run.until("the question", |run| run.count("disk-confirm") == 1);
    run.key("y");
    run.wait();
    assert!(
        run.file("notes.txt"),
        "y answered before the question was on screen"
    );
    assert_eq!(run.count("disk-confirm"), 1);
    // One frame may be one that was asked for before this layout.
    run.app.run_for(FRAME).unwrap();
    run.key("y");
    run.wait();
    assert!(run.file("notes.txt"), "y answered after one frame");
    run.app.resume_clock().unwrap();
    run.wait();
    run.key("y");
    run.until("the move", |run| !run.file("notes.txt"));
}

#[test]
fn a_press_with_y_and_a_double_click_answer_the_trash_question_once() {
    for gesture in [Run::double_click, Run::click_and_y] {
        let mut run = launch();
        run.open();
        run.select("notes.txt");
        run.press("map-trash");
        run.until("the question", |run| run.count("disk-confirm") == 1);
        gesture(&mut run, "disk-confirm");
        run.until("the move", |run| !run.file("notes.txt"));
        assert_eq!(run.look().trash_answers, 1, "accepted answers");
    }
}

#[test]
fn a_press_with_y_and_a_double_click_answer_the_kill_question_once() {
    for gesture in [Run::click_and_y, Run::double_click] {
        let mut run = launch();
        ask_to_kill(&mut run);
        gesture(&mut run, "confirm-kill");
        run.until("the kill", |_| !kills().is_empty());
        assert_eq!(kills().len(), 1, "accepted answers");
    }
}

/// A child of the test, stopped also when the test fails.
struct OwnChild;

impl OwnChild {
    fn start() -> Self {
        let child = Command::new("sleep").arg("600").spawn().unwrap();
        *CHILD.lock().unwrap() = Some(child);
        Self
    }

    fn exit(&self) {
        if let Some(child) = CHILD.lock().unwrap().as_mut() {
            child.kill().ok();
            child.wait().unwrap();
        }
    }
}

impl Drop for OwnChild {
    fn drop(&mut self) {
        self.exit();
        CHILD.lock().unwrap().take();
    }
}

#[test]
fn a_held_kill_sends_nothing_once_the_tests_own_child_exited() {
    let mut run = launch();
    let child = OwnChild::start();
    run.app.wait_for("label:/^own-child PID /").unwrap();
    run.app.press("label:/^own-child PID /").unwrap();
    run.until("the details", |run| run.count("kill") == 1);
    run.press("kill");
    run.until("the question", |run| run.count("confirm-kill") == 1);
    let held = run.hold("confirm-kill");
    child.exit();
    run.until("the question to go", |run| run.count("confirm-kill") == 0);
    run.release(held);
    assert_eq!(kills(), []);
}

#[test]
fn enter_answers_the_trash_question_while_another_button_has_the_focus() {
    let mut run = launch();
    run.open();
    run.select("notes.txt");
    run.press("map-trash");
    run.until("the question", |run| run.count("disk-confirm") == 1);
    OTHER.store(0, Ordering::SeqCst);
    run.poke(Poke::FocusOther);
    run.key("enter");
    run.until("the answer or the press", |run| {
        !run.file("notes.txt") || OTHER.load(Ordering::SeqCst) > 0
    });
    assert_eq!(OTHER.load(Ordering::SeqCst), 0, "Return pressed the button");
    // The button does hold the keyboard: without a question Return presses it.
    run.key("enter");
    assert_eq!(OTHER.load(Ordering::SeqCst), 1, "the button had no focus");
}

#[test]
fn a_closed_explorer_takes_no_order() {
    let mut run = launch();
    run.open();
    run.poke(Poke::HoldScan);
    run.key("d");
    run.until("the close", |run| run.count("disk") == 0);
    run.poke(Poke::Orders);
    run.wait();
    let seen = run.look();
    assert!(!seen.scanning, "a closed explorer started a scan");
    assert_eq!(seen.mode, "Size", "a closed explorer changed its mode");
    assert_eq!(run.app.picks(), [], "a closed explorer opened the picker");
}

/// Two names that show the same text: a press on one is no press on the other.
#[cfg(target_os = "linux")]
#[test]
fn a_held_review_cleanup_keeps_two_names_that_show_the_same_apart() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let mut run = launch();
    for name in [b"tie\xff".as_slice(), "tie\u{fffd}".as_bytes()] {
        fs::write(run.root.join(OsStr::from_bytes(name)), vec![1u8; 8 << 20]).unwrap();
    }
    run.open();
    run.press("map-entry >> text:/tie/ >> nth=0");
    run.until("the selection", |run| run.count("map-trash") == 1);
    let held = run.hold("map-trash");
    run.press("map-entry >> text:/tie/ >> nth=1");
    run.release(held);
    assert_eq!(
        run.count("disk-confirm"),
        0,
        "a question for the other name"
    );
}

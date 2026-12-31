//! What TSX gets from the disk explorer and what its presses and the two questions
//! can do. The explorer scans a tree the test made; the kill is the fixture's, which
//! records it and signals nothing.

mod common;

use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use gtop_core::Snapshot;
use gtop_model::{model::ProcessKey, test_data};
use gtop_nsh::{
    AppConfig, Source,
    details::{fixture_kills, fixture_reset},
    disk::{Explorer, PaintProbe, install, projection::Disk},
    refresh::Probe,
};
use nsh_core::{Point, Size, platform::Os, prelude::*};
use nsh_testing::Headless;

static ONE_APP: Mutex<()> = Mutex::new(());
/// What the "poke" button does next: the views run on the engine's thread, so the
/// explorer is changed from a press.
static NEXT: Mutex<Option<Poke>> = Mutex::new(None);
static SEEN: Mutex<Option<(u64, String)>> = Mutex::new(None);
/// 0: the fixture's processes; 1: without cargo; 2: another process under its pid.
static CARGO: AtomicUsize = AtomicUsize::new(0);
static SAMPLES: AtomicU64 = AtomicU64::new(0);
static GATE: Mutex<Option<(mpsc::Receiver<()>, mpsc::SyncSender<()>)>> = Mutex::new(None);

enum Poke {
    /// The scan counted more bytes: a step that changes only the scan's status.
    Bytes(u64),
    Enter(PathBuf),
    /// Reads the proposal that waits and the folder shown.
    Look,
    /// A late call of the Trash answer.
    Answer(u64, bool),
    HoldScan,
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

fn poke_button(explorer: Explorer) -> View {
    view()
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
                *SEEN.lock().unwrap() = explorer.with_session(|disk| {
                    let folder = disk.folder.as_ref().map(|f| f.path.display().to_string());
                    (disk.proposal_id, folder.unwrap_or_default())
                });
            }
            Some(Poke::Answer(proposal, yes)) => {
                Disk::answer_trash(proposal.to_string(), yes, &mut ModuleCx::default());
            }
            Some(Poke::HoldScan) => {
                *GATE.lock().unwrap() = explorer.with_session(|disk| disk.hold_next_scan());
            }
            None => {}
        })
}

fn launch() -> Run {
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
        Some(poke_button(explorer))
    });
    let mut engine = common::engine(app, Size::new(px(1480.0), px(930.0)));
    engine.environment.os = Os::MacOs;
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

    /// The proposal that waits and the folder the explorer shows.
    fn look(&mut self) -> (u64, String) {
        self.poke(Poke::Look);
        SEEN.lock().unwrap().clone().expect("a session")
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
        let payload = EventPayload::Press(nsh_core::PressEvent {
            position: Point::default(),
            page_position: Point::default(),
            modifiers: Default::default(),
            clicks: 1,
        });
        self.app
            .engine()
            .control()
            .dispatch_event(target, kind, payload);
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

    fn updates(&self) -> [u64; 6] {
        std::array::from_fn(|i| self.probe.disk_updates[i].load(Ordering::SeqCst))
    }

    fn projections(&self) -> [u64; 6] {
        std::array::from_fn(|i| self.probe.disk_projections[i].load(Ordering::SeqCst))
    }
}

fn kills() -> Vec<ProcessKey> {
    fixture_kills().lock().unwrap().clone()
}

#[test]
fn a_hover_a_wheel_and_a_list_scroll_send_nothing_to_tsx() {
    let mut run = launch();
    run.open();
    let before = run.updates();
    run.app.hover("id:disk-treemap").unwrap();
    run.wait();
    assert!(run.shows("KB ·") || run.shows("· "), "the hover shows");
    run.app
        .wheel("id:disk-treemap", Point::new(px(0.0), px(-200.0)))
        .unwrap();
    run.wait();
    let first = run.node("map-entry");
    let top = |run: &Run| {
        let layout = run.app.screen().layout("id:map-entry >> nth=0");
        layout.unwrap().unwrap().bounds.origin.y.0
    };
    let at = top(&run);
    run.app.scroll("id:map-entry >> nth=2", px(40.0)).unwrap();
    run.wait();
    assert!(
        run.node("map-entry") != first || top(&run) != at,
        "the list scrolled"
    );
    assert_eq!(
        run.updates(),
        before,
        "shelf, crumbs, map, menu, inspector, question"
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
    let sent: [u64; 6] = std::array::from_fn(|i| after[i] - before[i]);
    assert_eq!(
        sent,
        [1, 0, 0, 0, 0, 0],
        "shelf, crumbs, map, menu, inspector, question"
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
    let (first, _) = run.look();
    let held = run.hold("disk-confirm");
    run.key("n");
    run.key("x");
    run.until("the next question", |run| run.count("disk-confirm") == 1);
    let (second, _) = run.look();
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
    let held = run.hold("disk-confirm");
    let payload = EventPayload::Press(nsh_core::PressEvent {
        position: Point::default(),
        page_position: Point::default(),
        modifiers: Default::default(),
        clicks: 1,
    });
    run.app
        .engine()
        .control()
        .dispatch_event(held, EventKind::Press, payload);
    run.app.press_key("y").unwrap();
    run.until("the move", |run| !run.file("notes.txt"));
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
    let before = run.look().1;
    run.release(held);
    assert_eq!(run.look().1, before, "the held crumb changed the folder");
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

#[test]
fn the_filter_keeps_its_text_and_held_buttons_stay_over_a_scan_step() {
    let mut run = launch();
    run.open();
    run.key("/");
    run.app.type_text("id:map-filter-input", "img").unwrap();
    run.until("the match line", |run| run.shows("matched bytes"));
    let field = run.node("map-filter-input");
    run.press("map-mode-1");
    run.poke(Poke::Bytes(5_000_000));
    assert_eq!(
        run.node("map-filter-input"),
        field,
        "the field was made again"
    );
    let typed = run.app.screen().input_field_text("id:map-filter-input");
    assert_eq!(typed.unwrap(), Some("img"));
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
    let next = run.target("confirm-kill");
    run.release(next);
    assert_eq!(kills(), [], "the held Kill answered the next question");
    let held = run.hold("confirm-kill");
    run.release(held);
    run.release(held);
    run.until("the kill", |_| !kills().is_empty());
    assert_eq!(kills().len(), 1, "killed once");
}

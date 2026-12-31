//! The treemap's selection, the inspector's texts and the scan shelf, on made-up trees.

use super::*;
use crate::inspector_model;
use gtop_disk::treemap::TileKind;
use gtop_disk::{
    exploration::Mode,
    tree::{Metric, Node},
};
use std::prelude::v1::test;
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

const AGE_NOW: i64 = 1_800_000_000;

struct SharedPair(PathBuf);
impl SharedPair {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "gtop-map-shared-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("a"), [1; 4096]).unwrap();
        fs::hard_link(path.join("a"), path.join("b")).unwrap();
        Self(path.canonicalize().unwrap())
    }
}
impl Drop for SharedPair {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn wait_folder(disk: &mut DiskSession, path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        disk.consume_mailbox();
        if disk
            .folder
            .as_ref()
            .is_some_and(|folder| folder.path == path && folder.state == ScanState::Complete)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "folder scan did not finish: {}",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn snapshot_disk() -> DiskSession {
    use gtop_disk::tree::{aggregate, NodeKind};
    fn file(name: &str, bytes: u64) -> Node {
        Node::entry(name, NodeKind::File, bytes)
    }
    fn dir(name: &str, children: Vec<Node>) -> Node {
        let mut node = Node::directory(name);
        node.children = children;
        aggregate(&mut node, Metric::Bytes);
        node
    }
    let mut unknown = dir("unknown", vec![file("observed", 32 << 10)]);
    unknown.complete = false;
    unknown.unreadable = 1;
    let root = Arc::new(dir(
        "Home",
        vec![
            dir(
                "projects",
                vec![dir(
                    "gtop",
                    vec![
                        dir(
                            "target",
                            vec![file("binary", 2 << 20), file("symbols", 1 << 20)],
                        ),
                        file("equal-a", 128 << 10),
                        file("equal-b", 128 << 10),
                        file("zero", 0),
                    ],
                )],
            ),
            dir(
                &"a-very-long-directory-name-".repeat(7),
                vec![file("document", 512 << 10)],
            ),
            dir(
                "tiny",
                (0..160)
                    .map(|i| file(&format!("file-{i:03}"), 4096))
                    .collect(),
            ),
            unknown,
        ],
    ));
    let path = PathBuf::from("/Users/demo");
    let folder = Folder {
        hierarchy: Some(root.clone()),
        root: path.clone(),
        path: path.clone(),
        state: ScanState::Complete,
        allocated: root.bytes,
        items: root.files + u64::from(root.dirs) - 1,
        errors: 1,
        rows: vec![],
        page: 0,
        pages: 1,
        cached: false,
        smaller_items: 0,
        smaller_bytes: 0,
        observed: std::time::SystemTime::now(),
    };
    let (sender, _) = mpsc::sync_channel(1);
    DiskSession {
        scroll_request: None,
        inspector_resize: Default::default(),
        volume: Some(gtop_disk::inspector::VolumeReadout::query_with(
            &path,
            |_| {
                Ok((
                    "Data · /dev/disk3s5".into(),
                    gtop_disk::space::SpaceInfo {
                        total: 1 << 40,
                        free: 120 << 30,
                        available: 94 << 30,
                    },
                ))
            },
        )),
        volume_query: Arc::new(gtop_disk::inspector::VolumeReadout::query),
        scan_bytes: Some(root.bytes),
        options: Default::default(),
        map: Default::default(),
        open: true,
        session: Some(ScanSession {
            root: path.clone(),
            generation: 1,
            force: false,
            options: Default::default(),
            outcome: Some(ScanState::Complete),
            view: ScanView {
                path: folder.path.clone(),
                page: 0,
            },
            activity: ScanActivity::Finished,
        }),
        navigation: 0,
        home: path,
        sender,
        mailbox: Arc::new(Mutex::new(Mailbox::default())),
        events: None,
        cancel: Arc::new(AtomicBool::new(false)),
        foreground: Arc::new(AtomicBool::new(false)),
        folder: Some(folder),
        selected: 0,
        confirmation: None,
        proposal_id: 0,
        trash_answers: 0,
        sending: false,
        row_children: Default::default(),
        status: "Complete · observed sizes".into(),
        status_kind: StatusKind::Message,
    }
}

fn kinds_snapshot_disk() -> DiskSession {
    use gtop_disk::tree::{aggregate, NodeKind};
    fn dir(name: &str, bytes: u64) -> Node {
        let mut node = Node::directory(name);
        node.children
            .push(Node::entry("content", NodeKind::File, bytes));
        node
    }
    let mut disk = snapshot_disk();
    let folder = disk.folder.as_mut().unwrap();
    let root = Arc::make_mut(folder.hierarchy.as_mut().unwrap());
    let project = root
        .children
        .iter_mut()
        .find(|node| &*node.name == "projects")
        .unwrap();
    project.children[0]
        .children
        .push(Node::entry("Cargo.toml", NodeKind::File, 500));
    project.children[0].children.extend([
        dir("node_modules", 900 << 10),
        dir(".venv", 700 << 10),
        dir("Pods", 600 << 10),
    ]);
    let mut cloud = Node::directory("CloudStorage");
    cloud.set_directory_bytes(650 << 10);
    cloud.in_cloud = true;
    cloud.complete = false;
    root.children.extend([
        dir("worktrees", 2 << 20),
        dir(".cargo", 2 << 20),
        cloud,
        dir(".git", 1 << 20),
        dir("Movies", 2 << 20),
        dir("Documents", 1 << 20),
        dir("Caches", 2 << 20),
        dir("target", 800 << 10),
    ]);
    aggregate(root, Metric::Bytes);
    gtop_disk::classify::classify(root);
    folder.allocated = root.bytes;
    folder.items = root.files + u64::from(root.dirs) - 1;
    disk.scan_bytes = Some(root.bytes);
    disk
}

fn insights_snapshot_disk() -> DiskSession {
    use gtop_disk::tree::{aggregate, NodeKind};
    fn dir(name: &str, children: Vec<Node>) -> Node {
        let mut node = Node::directory(name);
        node.children = children;
        node
    }
    fn file(name: &str, mib: u64, days: i64) -> Node {
        let mut node = Node::entry(name, NodeKind::File, mib << 20);
        node.modified = AGE_NOW - days * 86_400;
        node
    }
    let mut disk = kinds_snapshot_disk();
    disk.map.clock = Some(AGE_NOW);
    let folder = disk.folder.as_mut().unwrap();
    let root = Arc::make_mut(folder.hierarchy.as_mut().unwrap());
    let mut unknown = file("unknown-write", 128, 60);
    unknown.modified = 0;
    root.children.retain(|node| &*node.name != "worktrees");
    root.children.extend([
        dir(
            ".cache",
            vec![dir("nested-cache", vec![file("cache-data", 900, 1)])],
        ),
        dir(
            "worktrees",
            vec![
                dir("feature-a", vec![file("source", 700, 45)]),
                dir("feature-b", vec![file("source", 400, 2)]),
            ],
        ),
        dir(
            "experiments",
            vec![
                dir(
                    "old-parser",
                    vec![
                        file("Cargo.toml", 1, 70),
                        dir("target", vec![file("build", 500, 60)]),
                    ],
                ),
                dir("old-layout", vec![file("sketch", 300, 50)]),
                dir(
                    "fresh-editor",
                    vec![
                        file("source", 400, 1),
                        dir("node_modules", vec![file("dependency", 200, 1)]),
                    ],
                ),
                dir("unknown-time", vec![file("old-known", 200, 70), unknown]),
            ],
        ),
    ]);
    aggregate(root, Metric::Bytes);
    gtop_disk::classify::classify(root);
    folder.allocated = root.bytes;
    folder.items = root.files + u64::from(root.dirs) - 1;
    disk.scan_bytes = Some(root.bytes);
    disk
}

fn assert_cancelled_queued_scan_shows_terminal_shelf(option_rescan: bool) {
    let fixture = SharedPair::new();
    let home = fixture.0.clone();
    let mut disk = DiskSession::with_home(home.clone());
    let (started, ready) = mpsc::sync_channel(1);
    let (resume, suspended) = mpsc::sync_channel(1);
    disk.mailbox.lock().unwrap().scan_gate = Some((started, suspended));
    disk.start(home.clone(), true);
    ready.recv_timeout(Duration::from_secs(10)).unwrap();

    if option_rescan {
        disk.change_scan_option(true);
    } else {
        assert!(disk.key("r"));
    }
    let generation = disk.generation();
    assert!(disk.key("c"));
    resume.send(()).unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        disk.consume_mailbox();
        if disk
            .session
            .as_ref()
            .is_some_and(|session| session.outcome == Some(ScanState::Cancelled))
        {
            break;
        }
        assert!(Instant::now() < deadline, "cancelled scan did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(disk.generation(), generation);
    assert!(
        disk.scan_shelf_status().starts_with("Cancelled"),
        "{}",
        disk.scan_shelf_status()
    );
    drop(disk);
}

#[test]
fn controls_v2_fix2_queued_cancel_shows_terminal_shelf() {
    assert_cancelled_queued_scan_shows_terminal_shelf(false);
}

#[test]
fn controls_v2_fix2_option_rescan_cancel_shows_terminal_shelf() {
    assert_cancelled_queued_scan_shows_terminal_shelf(true);
}

#[test]
fn fix1_filtered_list_has_no_obsolete_other() {
    let mut disk = snapshot_disk();
    disk.map.filter = "file-159".into();
    disk.map.committed_filter = disk.map.filter.clone();
    disk.map.applied = true;
    let root = disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap();
    let rows = disk.map.entries(root);
    assert!(!rows
        .iter()
        .any(|row| matches!(row.kind, TileKind::Others { .. })));
    assert!(rows.iter().any(|row| row.label.contains("file-159")));
}

#[test]
fn map_selection_uses_raw_names_and_observed_identity() {
    use std::os::unix::ffi::OsStringExt;
    let mut disk = snapshot_disk();
    let folder = disk.folder.as_mut().unwrap();
    let root = Arc::make_mut(folder.hierarchy.as_mut().unwrap());
    for (index, byte) in [0xff, 0xfe].into_iter().enumerate() {
        let raw = std::ffi::OsString::from_vec(vec![b'f', byte]);
        let node = &mut root.children[index];
        node.name = raw.to_string_lossy().into_owned().into();
        node.raw_name = Some(raw.into_boxed_os_str());
        node.inode = Some((42, std::num::NonZeroU64::new(index as u64 + 10).unwrap()));
    }
    for (index, byte) in [0xff, 0xfe].into_iter().enumerate() {
        disk.map_select(TileKind::Node {
            crumbs: vec![index],
        });
        let row = disk.map_row().unwrap();
        assert_eq!(
            row.path,
            Path::new("/Users/demo").join(std::ffi::OsString::from_vec(vec![b'f', byte]))
        );
        assert_eq!(
            row.identity,
            disk_scan::FileId {
                device: 42,
                inode: index as u64 + 10
            }
        );
    }
}

#[test]
fn fix1_terminal_folder_reply_keeps_previous_label() {
    for state in [
        ScanState::Cancelled,
        ScanState::Failed("root missing".into()),
    ] {
        let mut disk = snapshot_disk();
        let (sender, _pending) = mpsc::sync_channel(4);
        disk.sender = sender;
        disk.change_scan_option(true);
        let mut failed = disk.folder.clone().unwrap();
        failed.hierarchy = None;
        failed.state = state.clone();
        disk.mailbox.lock().unwrap().folder = Some((disk.generation(), 0, failed));
        assert!(disk.consume_mailbox());
        assert_eq!(disk.folder.as_ref().unwrap().state, state);
        assert!(disk.folder.as_ref().unwrap().hierarchy.is_some());
        assert!(disk.status.starts_with("Previous result"));
        assert!(!disk.status.contains("Scanning"));
    }
    let mut disk = snapshot_disk();
    let (sender, _pending) = mpsc::sync_channel(4);
    disk.sender = sender;
    disk.start("/new-root".into(), false);
    disk.mailbox.lock().unwrap().outcome.push_back((
        disk.generation(),
        0,
        ScanReply::Outcome(ScanState::Cancelled),
    ));
    disk.consume_mailbox();
    assert_eq!(disk.status, "Scan cancelled.");
    assert!(disk.folder.is_none());
}

#[test]
fn controls_v2_fix3_shelf_command_end_retention_table() {
    let fixture = SharedPair::new();
    let mut scanned = DiskSession::with_home(fixture.0.clone());
    wait_folder(&mut scanned, &fixture.0);
    let row = scanned.folder.as_ref().unwrap().rows[0].clone();
    drop(scanned);
    for command in [
        "root scan",
        "option rescan",
        "child Browse",
        "Trash refresh",
    ] {
        for (end, state, label) in [
            ("Complete", ScanState::Complete, "Complete"),
            ("Partial", ScanState::Complete, "Partial · partial sizes"),
            (
                "Failed",
                ScanState::Failed("denied".into()),
                "Failed · partial sizes",
            ),
            (
                "Cancelled running",
                ScanState::Cancelled,
                "Cancelled · partial sizes",
            ),
            (
                "Cancelled queued",
                ScanState::Cancelled,
                "Cancelled · partial sizes",
            ),
        ] {
            for retained in ["none", "without hierarchy", "with hierarchy"] {
                for previous in [false, true] {
                    let mut disk = insights_snapshot_disk();
                    let (sender, commands) = mpsc::sync_channel(32);
                    disk.sender = sender;
                    let mut folder = disk.folder.take().unwrap();
                    folder.state = ScanState::Scanning;
                    folder.errors = 0;
                    if retained == "without hierarchy" {
                        folder.hierarchy = None;
                    }
                    disk.folder = Some(folder.clone());
                    let root = disk.session.as_ref().unwrap().root.clone();
                    match command {
                        "root scan" => disk.start(root, true),
                        "option rescan" => disk.change_scan_option(true),
                        "child Browse" => disk.browse(root.join("worktrees"), 0),
                        "Trash refresh" => {
                            disk.confirmation = Some(
                                Confirmation::new(
                                    &row.path,
                                    row.allocated,
                                    row.identity,
                                    &fixture.0,
                                )
                                .unwrap(),
                            );
                            {
                                let proposal = disk.proposal_id;
                                disk.confirm(proposal);
                            }
                        }
                        _ => unreachable!(),
                    }
                    let accepted = commands.try_recv().unwrap();
                    assert!(match command {
                        "root scan" | "option rescan" => matches!(accepted, Command::Scan(..)),
                        "child Browse" => matches!(accepted, Command::Browse(..)),
                        "Trash refresh" => matches!(accepted, Command::Trash(..)),
                        _ => unreachable!(),
                    });
                    assert!(disk.session.as_ref().unwrap().outcome.is_none());
                    disk.folder = (retained != "none").then_some(folder);
                    disk.map.previous_result = previous;
                    disk.scan_bytes = Some(0);
                    let session = disk.session.as_mut().unwrap();
                    session.activity = ScanActivity::Running;
                    session.outcome = Some(ScanState::Complete);
                    assert_eq!(
                        disk.scan_shelf_status(),
                        "Scanning · partial sizes · 0.0 B observed · 0 unreadable",
                        "{command}/{end}/{retained}/{previous} while running",
                    );
                    let generation = disk.generation();
                    let reply = if matches!(end, "Complete" | "Partial") {
                        let mut current = insights_snapshot_disk().folder.take().unwrap();
                        current.state = ScanState::Complete;
                        current.errors = u64::from(end == "Partial");
                        Arc::make_mut(current.hierarchy.as_mut().unwrap()).complete = true;
                        ScanReply::Folder(current)
                    } else {
                        ScanReply::Outcome(state.clone())
                    };
                    disk.mailbox.lock().unwrap().outcome.push_back((
                        generation,
                        disk.navigation,
                        reply,
                    ));
                    disk.consume_mailbox();
                    assert!(disk.session.as_ref().unwrap().activity == ScanActivity::Finished);
                    let unreadable = u64::from(end == "Partial");
                    assert_eq!(
                        disk.scan_shelf_status(),
                        format!("{label} · 0.0 B observed · {unreadable} unreadable"),
                        "{command}/{end}/{retained}/{previous}",
                    );
                }
            }
        }
    }
}

#[test]
fn controls_v2_fix3_terminal_identity_does_not_end_newer_command() {
    let mut disk = insights_snapshot_disk();
    let (sender, commands) = mpsc::sync_channel(32);
    disk.sender = sender;
    let root = disk.session.as_ref().unwrap().root.clone();
    disk.browse(root.join("worktrees"), 0);
    let generation = disk.generation();
    let navigation = disk.navigation;
    disk.apply_outcome(generation - 1, navigation, ScanState::Cancelled);
    disk.apply_outcome(generation, navigation - 1, ScanState::Complete);
    assert!(disk.scan_shelf_status().starts_with("Scanning"));
    disk.apply_outcome(generation, navigation, ScanState::Cancelled);
    assert!(disk.scan_shelf_status().starts_with("Cancelled"));
    disk.browse(root, 0);
    disk.apply_outcome(generation, navigation, ScanState::Failed("old".into()));
    assert!(disk.scan_shelf_status().starts_with("Scanning"));
    assert_eq!(commands.try_iter().count(), 2);
}

#[test]
fn controls_v2_fix1_shelf_tracks_browse_and_retained_result() {
    let mut disk = insights_snapshot_disk();
    let (sender, commands) = mpsc::sync_channel(32);
    disk.sender = sender;
    let path = disk.folder.as_ref().unwrap().path.join("worktrees");
    disk.enter(path.clone());
    assert!(matches!(commands.try_recv().unwrap(), Command::Browse(..)));
    assert!(disk.scan_shelf_status().starts_with("Scanning"));
    disk.mailbox.lock().unwrap().outcome.push_back((
        disk.generation(),
        0,
        ScanReply::Outcome(ScanState::Complete),
    ));
    disk.consume_mailbox();
    assert!(
        disk.scan_shelf_status().starts_with("Scanning"),
        "a root outcome does not finish a running child Browse"
    );
    for state in [
        ScanState::Scanning,
        ScanState::Cancelled,
        ScanState::Failed("denied".into()),
        ScanState::Complete,
    ] {
        let mut folder = disk.folder.as_ref().unwrap().clone();
        folder.path = path.clone();
        folder.state = state.clone();
        if state == ScanState::Complete {
            folder.errors = 0;
            Arc::make_mut(folder.hierarchy.as_mut().unwrap()).complete = true;
        }
        disk.mailbox.lock().unwrap().folder = Some((disk.generation(), disk.navigation, folder));
        if state != ScanState::Scanning {
            disk.mailbox.lock().unwrap().outcome.push_back((
                disk.generation(),
                disk.navigation,
                ScanReply::Outcome(state.clone()),
            ));
        }
        disk.consume_mailbox();
        let expected = match state {
            ScanState::Scanning => "Scanning",
            ScanState::Cancelled => "Cancelled",
            ScanState::Failed(_) => "Failed",
            _ => "Complete",
        };
        assert!(
            disk.scan_shelf_status().starts_with(expected),
            "{}",
            disk.scan_shelf_status()
        );
    }
}

#[test]
fn resort_restores_raw_path_and_identity_and_rejects_replacement() {
    let mut disk = snapshot_disk();
    let root = Arc::make_mut(disk.folder.as_mut().unwrap().hierarchy.as_mut().unwrap());
    root.children[0].inode = Some((42, std::num::NonZeroU64::new(99).unwrap()));
    disk.map_select(TileKind::Node { crumbs: vec![0] });
    let selected = disk.map_row().unwrap();
    let mut replacement = disk.folder.clone().unwrap();
    Arc::make_mut(replacement.hierarchy.as_mut().unwrap())
        .children
        .reverse();
    disk.restore_map_selection(&replacement);
    disk.folder = Some(replacement.clone());
    let restored = disk.map_row().unwrap();
    assert_eq!(restored.path, selected.path);
    assert_eq!(restored.identity, selected.identity);
    let TileKind::Node { crumbs } = disk.map.selected.as_ref().unwrap() else {
        panic!("node");
    };
    let index = crumbs[0];
    Arc::make_mut(replacement.hierarchy.as_mut().unwrap()).children[index].inode =
        Some((42, std::num::NonZeroU64::new(100).unwrap()));
    disk.restore_map_selection(&replacement);
    assert!(disk.map.selected.is_none());
}

#[test]
fn fix1_replacement_scan_restores_selection() {
    for option in [false, true] {
        let mut disk = snapshot_disk();
        let root = Arc::make_mut(disk.folder.as_mut().unwrap().hierarchy.as_mut().unwrap());
        root.children[0].inode = Some((42, std::num::NonZeroU64::new(99).unwrap()));
        disk.map_select(TileKind::Node { crumbs: vec![0] });
        let selected = disk.map_row().unwrap();
        let mut replacement = disk.folder.clone().unwrap();
        Arc::make_mut(replacement.hierarchy.as_mut().unwrap())
            .children
            .reverse();
        let (sender, _pending) = mpsc::sync_channel(4);
        disk.sender = sender;
        if option {
            disk.change_scan_option(true);
        } else {
            disk.start_over();
            disk.start_over();
        }
        let mut starting = replacement.clone();
        starting.state = ScanState::Scanning;
        starting.hierarchy = None;
        disk.mailbox.lock().unwrap().folder = Some((disk.generation(), 0, starting));
        assert!(disk.consume_mailbox());
        let mut partial = replacement.clone();
        Arc::make_mut(partial.hierarchy.as_mut().unwrap())
            .children
            .clear();
        partial.state = ScanState::Scanning;
        disk.mailbox.lock().unwrap().folder = Some((disk.generation(), 0, partial));
        assert!(disk.consume_mailbox());
        assert!(disk.map.selected.is_none());
        disk.mailbox.lock().unwrap().folder = Some((disk.generation(), 0, replacement));
        assert!(disk.consume_mailbox());
        let restored = disk
            .map_row()
            .expect("selection restored after production start");
        assert_eq!(restored.path, selected.path);
        assert_eq!(restored.identity, selected.identity);
    }
}

#[test]
fn fix1_closed_cancel_reply_preserves_restart_selection() {
    use std::os::unix::ffi::OsStringExt;
    let mut disk = snapshot_disk();
    let root = Arc::make_mut(disk.folder.as_mut().unwrap().hierarchy.as_mut().unwrap());
    let node = &mut root.children[0].children[0].children[0].children[0];
    node.inode = Some((42, std::num::NonZeroU64::new(99).unwrap()));
    node.raw_name = Some(std::ffi::OsString::from_vec(b"binary-\xff".to_vec()).into_boxed_os_str());
    disk.map_select(TileKind::Node {
        crumbs: vec![0, 0, 0, 0],
    });
    let selected = disk.map_row().unwrap();
    let complete = disk.folder.clone().unwrap();
    let (sender, _pending) = mpsc::sync_channel(8);
    disk.sender = sender;
    disk.start_over();
    disk.close();
    let mut cancelled = complete.clone();
    Arc::make_mut(cancelled.hierarchy.as_mut().unwrap())
        .children
        .clear();
    cancelled.state = ScanState::Cancelled;
    {
        let mut mailbox = disk.mailbox.lock().unwrap();
        mailbox.folder = Some((disk.generation(), 0, cancelled));
        mailbox.outcome.push_back((
            disk.generation(),
            0,
            ScanReply::Outcome(ScanState::Cancelled),
        ));
    }
    disk.consume_mailbox();
    disk.reopen(std::time::Instant::now(), false);
    disk.mailbox.lock().unwrap().folder = Some((disk.generation(), 0, complete));
    assert!(disk.consume_mailbox());
    let restored = disk
        .map_row()
        .expect("restart must restore the selected item");
    assert_eq!(restored.path, selected.path);
    assert_eq!(restored.identity, selected.identity);
}

#[test]
fn fix1_rejected_history_preserves_next_destination() {
    let mut disk = snapshot_disk();
    let (sender, pending) = mpsc::sync_channel(1);
    disk.sender = sender;
    for path in ["/Users/demo/a", "/Users/demo/b", "/Users/demo/c"] {
        disk.map_visit(path.into());
    }
    disk.sender
        .try_send(Command::Browse(
            "/busy".into(),
            0,
            1,
            1,
            disk.cancel.clone(),
        ))
        .unwrap();
    disk.map_travel(false);
    pending.recv().unwrap();
    disk.map_travel(false);
    let Command::Browse(path, ..) = pending.recv().unwrap() else {
        panic!("browse")
    };
    assert_eq!(path, Path::new("/Users/demo/b"));
}

#[test]
fn inspector_selection_metadata_preserves_scan_denominator_while_browsing() {
    let mut disk = snapshot_disk();
    let root = disk
        .folder
        .as_ref()
        .unwrap()
        .hierarchy
        .as_ref()
        .unwrap()
        .clone();
    let index = root
        .children
        .iter()
        .position(|node| &*node.name == "projects")
        .unwrap();
    let mut viewed = root.children[index].clone();
    viewed.modified = 1_700_000_000;
    viewed.in_cloud = true;
    viewed.complete = false;
    viewed.unreadable = 3;
    let bytes = viewed.bytes;
    let files = viewed.files;
    let dirs = viewed.dirs;
    disk.folder.as_mut().unwrap().hierarchy = Some(Arc::new(viewed));
    disk.folder.as_mut().unwrap().path.push("projects");
    disk.map_select(TileKind::Node { crumbs: vec![] });
    let lines = disk.selection_details();
    assert_eq!(lines[0], "Unknown of parent · Unknown bytes");
    assert_eq!(
        lines[1],
        format!(
            "{} of scan root · {} bytes",
            inspector_model::share(bytes, root.bytes),
            root.bytes
        )
    );
    assert_eq!(lines[2], format!("{files} files · {dirs} directories"));
    assert_eq!(lines[3], "Newest subtree write · 2023-11-14 22:13 UTC");
    assert_eq!(lines[4], "Kind · Cloud entry · content not read");
    assert!(lines[5].contains("Cloud content was not read"));
    assert!(lines[5].contains("Incomplete"));
    assert!(lines[5].contains("3 unreadable entries"));
    disk.mailbox.lock().unwrap().scan_bytes = Some((1, root.bytes + 1));
    disk.consume_mailbox();
    assert_eq!(disk.scan_bytes, Some(root.bytes + 1));
    disk.mailbox.lock().unwrap().scan_bytes = Some((0, 1));
    disk.consume_mailbox();
    assert_eq!(disk.scan_bytes, Some(root.bytes + 1));
}

#[test]
fn inspector_nested_selection_uses_parent_and_scan_root_denominators() {
    let mut disk = snapshot_disk();
    let root = disk
        .folder
        .as_ref()
        .unwrap()
        .hierarchy
        .as_ref()
        .unwrap()
        .clone();
    let projects = root
        .children
        .iter()
        .position(|node| &*node.name == "projects")
        .unwrap();
    let gtop = root.children[projects]
        .children
        .iter()
        .position(|node| &*node.name == "gtop")
        .unwrap();
    let target = root.children[projects].children[gtop]
        .children
        .iter()
        .position(|node| &*node.name == "target")
        .unwrap();
    let target_bytes = root.children[projects].children[gtop].children[target].bytes;
    disk.map_select(TileKind::Node {
        crumbs: vec![projects, gtop, target],
    });

    let lines = disk.selection_details();

    assert_eq!(target_bytes, 3_145_728);
    assert_eq!(lines[0], "92.3% of parent · 3407872 bytes");
    assert_eq!(lines[1], "68.1% of scan root · 4620288 bytes");
}

#[test]
fn fix1_terminal_replacement_reports_failure_and_cancel() {
    for state in [
        ScanState::Failed("root missing".into()),
        ScanState::Cancelled,
    ] {
        let mut disk = snapshot_disk();
        let (sender, _pending) = mpsc::sync_channel(4);
        disk.sender = sender;
        disk.change_scan_option(true);
        let generation = disk.generation();
        disk.mailbox.lock().unwrap().outcome.push_back((
            generation,
            0,
            ScanReply::Outcome(state.clone()),
        ));
        disk.consume_mailbox();
        assert!(!disk.status.contains("Scanning"), "{}", disk.status);
        assert!(disk.status.contains("Previous result"), "{}", disk.status);
        assert!(
            disk.status
                .contains(if matches!(state, ScanState::Cancelled) {
                    "cancelled"
                } else {
                    "root missing"
                }),
            "{}",
            disk.status
        );
    }
}

#[test]
fn fix3_other_reports_only_tail_bytes_in_each_mode() {
    let mut disk = snapshot_disk();
    for mode in [Mode::Size, Mode::Files, Mode::Age] {
        for filter in ["", "file-"] {
            disk.map.mode = mode;
            disk.map.filter = filter.into();
            disk.map.committed_filter = filter.into();
            disk.map.applied = !filter.is_empty();
            disk.map.listing.borrow_mut().take();
            let root = disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap();
            let rows = disk.map.entries(root);
            let other = rows
                .iter()
                .find(|row| matches!(row.kind, TileKind::Others { .. }))
                .expect("tiny folder has an Other row");
            assert_eq!(
                other.label, "Other · 64 items · 262.1 KB",
                "mode {mode:?}, filter {filter:?}"
            );
        }
    }
}

#[test]
fn fix3_partial_other_reports_only_matched_tail_bytes() {
    use gtop_disk::tree::{aggregate, NodeKind};

    let mut root = Node::directory("Home");
    for index in 0..97 {
        let mut directory = Node::directory(format!("directory-{index:02}"));
        directory.children = vec![
            Node::entry("matching-file", NodeKind::File, 4096),
            Node::entry("unmatched-file", NodeKind::File, 1 << 20),
        ];
        aggregate(&mut directory, Metric::Bytes);
        root.children.push(directory);
    }
    aggregate(&mut root, Metric::Bytes);
    let root = Arc::new(root);
    let mut disk = snapshot_disk();
    disk.map.mode = Mode::Size;
    disk.map.filter = "matching-file".into();
    disk.map.committed_filter = disk.map.filter.clone();
    disk.map.applied = true;
    disk.map.listing.borrow_mut().take();

    let rows = disk.map.entries(&root);
    let other = rows
        .iter()
        .find(|row| matches!(row.kind, TileKind::Others { .. }))
        .expect("the 97th matching directory is in Other");
    assert_eq!(other.label, "Other · 1 items · 4.1 KB");
}

#[test]
fn fix1_reopening_filter_keeps_preview_geometry() {
    let mut disk = snapshot_disk();
    disk.key("/");
    disk.key("t");
    disk.key("enter");
    disk.key("/");
    disk.key("z");
    assert!(disk.map.filtering);
    assert!(disk.map.applied);
    assert_eq!(disk.map.committed_filter, "t");
    assert_eq!(disk.map.filter, "tz");
}

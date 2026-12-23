use super::session::WORKER_FAILED;
use super::*;
use std::prelude::v1::test;
use std::{fs, time::Duration};

fn scratch() -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "gtop-disk-service-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    fs::create_dir_all(&path).unwrap();
    path.canonicalize().unwrap()
}

#[test]
fn volume_query_follows_scan_lifecycle_root_and_replaces_success_with_unknown() {
    use gtop_disk::space::SpaceInfo;

    let home = PathBuf::from("/Users/test-home");
    let root = PathBuf::from("/Volumes/External/projects");
    let queried = Arc::new(Mutex::new(Vec::new()));
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let query_paths = queried.clone();
    let query_calls = calls.clone();
    let (sender, _receiver) = mpsc::sync_channel(4);
    let (wake, events) = futures::channel::mpsc::channel(1);
    let mailbox = Arc::new(Mutex::new(Mailbox {
        wake: Some(wake),
        ..Mailbox::default()
    }));
    let mut disk = DiskSession {
        inspector_resize: Default::default(),
        scroll_request: None,
        volume: None,
        volume_query: Arc::new(move |received| {
            query_paths.lock().unwrap().push(received.to_path_buf());
            if query_calls.fetch_add(1, Ordering::Relaxed) >= 2 {
                gtop_disk::inspector::VolumeReadout::query_with(received, |_| {
                    Err(std::io::Error::other("injected volume failure"))
                })
            } else {
                gtop_disk::inspector::VolumeReadout::query_with(received, |_| {
                    Ok((
                        "External · /dev/test".into(),
                        SpaceInfo {
                            total: 100,
                            free: 40,
                            available: 30,
                        },
                    ))
                })
            }
        }),
        scan_bytes: None,
        options: Default::default(),
        map: Default::default(),
        open: true,
        session: None,
        navigation: 0,
        home: home.clone(),
        sender,
        mailbox: mailbox.clone(),
        events: Some(events),
        cancel: Arc::new(AtomicBool::new(false)),
        foreground: Arc::new(AtomicBool::new(false)),
        folder: None,
        selected: 0,
        confirmation: None,
        proposal_id: 0,
        sending: false,
        row_children: Default::default(),
        status: String::new(),
        status_kind: StatusKind::Message,
    };

    disk.start(root.clone(), true);
    assert_eq!(disk.volume.as_ref().unwrap().root, root);
    assert_eq!(
        disk.volume.as_ref().unwrap().identity_label(),
        "External · /dev/test"
    );
    assert_eq!(disk.volume.as_ref().unwrap().space.unwrap().available, 30);
    let generation = disk.generation();

    disk.apply_outcome(generation, disk.navigation, ScanState::Complete);
    assert_eq!(disk.volume.as_ref().unwrap().root, root);
    assert_eq!(
        disk.volume.as_ref().unwrap().identity_label(),
        "External · /dev/test"
    );
    assert_eq!(disk.volume.as_ref().unwrap().space.unwrap().available, 30);

    disk.sending = true;
    mailbox.lock().unwrap().status = Some("Trash completed".into());
    disk.consume_mailbox();
    assert_eq!(disk.status, "Trash completed");
    assert_eq!(disk.volume.as_ref().unwrap().root, root);
    assert_eq!(disk.volume.as_ref().unwrap().identity_label(), "Unknown");
    assert_eq!(disk.volume.as_ref().unwrap().space, None);
    assert_eq!(
        *queried.lock().unwrap(),
        vec![root.clone(), root.clone(), root]
    );
    assert_ne!(disk.home, disk.volume.as_ref().unwrap().root);
}
#[test]
fn the_explorer_scans_again_after_the_worker_panicked() {
    let home = tempfile::tempdir().unwrap();
    let mut disk = DiskSession::with_home(home.path().to_path_buf());
    let _ = receive(&mut disk, ScanState::Complete);
    let (started, ready) = mpsc::sync_channel(1);
    let (resume, suspended) = mpsc::sync_channel(1);
    disk.mailbox.lock().unwrap().scan_gate = Some((started, suspended));
    disk.start(home.path().to_path_buf(), true);
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    // The worker waits in the gate: without its other end it panics there.
    drop(resume);
    let start = Instant::now();
    while disk.status != WORKER_FAILED {
        assert!(start.elapsed() < Duration::from_secs(10), "{}", disk.status);
        disk.consume_mailbox();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(disk.session.as_ref().unwrap().activity == ScanActivity::Finished);
    assert!(disk
        .folder
        .as_ref()
        .is_none_or(|folder| folder.state != ScanState::Scanning));

    disk.close();
    assert!(!disk.open);
    disk.reopen(Instant::now(), false);
    assert!(disk.open);
    disk.start_over();
    let _ = receive(&mut disk, ScanState::Complete);
}
#[test]
fn scan_priority_keeps_normal_qos_across_visibility_changes() {
    fn current_qos_class() -> u32 {
        let mut class = libc::qos_class_t::QOS_CLASS_UNSPECIFIED;
        let mut priority = 0;
        let result = unsafe {
            libc::pthread_get_qos_class_np(libc::pthread_self(), &mut class, &mut priority)
        };
        assert_eq!(result, 0);
        class as u32
    }

    let foreground = Arc::new(AtomicBool::new(false));
    let mut priority = ScanPriority::new(foreground.clone());
    assert!(!priority.applied_foreground);
    assert_eq!(
        current_qos_class(),
        libc::qos_class_t::QOS_CLASS_DEFAULT as u32
    );

    foreground.store(true, Ordering::Release);
    priority.update();
    assert_eq!(
        current_qos_class(),
        libc::qos_class_t::QOS_CLASS_DEFAULT as u32
    );

    foreground.store(false, Ordering::Release);
    priority.update();
    assert_eq!(
        current_qos_class(),
        libc::qos_class_t::QOS_CLASS_DEFAULT as u32
    );
}
#[test]
fn worker_without_visibility_scans_at_normal_priority() {
    let home = scratch();
    fs::write(home.join("file"), [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    assert!(!disk.foreground.load(Ordering::Acquire));
    assert_eq!(
        receive(&mut disk, ScanState::Complete).state,
        ScanState::Complete
    );
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}
fn receive(disk: &mut DiskSession, expected: ScanState) -> Folder {
    let start = Instant::now();
    loop {
        if disk.consume_mailbox() {
            if let Some(folder) = &disk.folder {
                if folder.state == expected {
                    return folder.clone();
                }
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "worker timed out"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn receive_cleanup_refresh(disk: &DiskSession) -> (String, Folder) {
    let (status, ScanReply::Folder(folder)) = receive_cleanup_reply(disk) else {
        panic!("expected cleanup refresh folder");
    };
    (status, folder)
}
fn receive_cleanup_reply(disk: &DiskSession) -> (String, ScanReply) {
    let start = Instant::now();
    loop {
        let mut mailbox = disk.mailbox.lock().unwrap();
        let status = mailbox.status.take();
        let Some(status) = status else {
            drop(mailbox);
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "cleanup timed out"
            );
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        if status.contains("Rescanning") {
            drop(mailbox);
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "cleanup timed out"
            );
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        let reply = mailbox
            .outcome
            .iter()
            .position(|(g, n, _)| (*g, *n) == (disk.generation(), disk.navigation))
            .and_then(|index| mailbox.outcome.remove(index));
        drop(mailbox);
        let (generation, navigation, reply) = reply.expect("cleanup terminal reply");
        assert_eq!(
            (generation, navigation),
            (disk.generation(), disk.navigation)
        );
        return (status, reply);
    }
}
fn receive_proposal(disk: &DiskSession) -> (u64, u64, Result<Confirmation, String>) {
    let start = Instant::now();
    loop {
        if let Some(proposal) = disk.mailbox.lock().unwrap().proposal.take() {
            return proposal;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "worker timed out"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}
#[cfg(target_os = "macos")]
#[test]
fn missing_trash_is_created_and_worker_refreshes_after_native_move() {
    use std::os::unix::fs::MetadataExt;
    let home = scratch();
    fs::create_dir_all(home.join("node_modules/pkg")).unwrap();
    fs::write(home.join("node_modules/pkg/index.js"), b"scratch fixture").unwrap();
    let expected = fs::metadata(home.join("node_modules")).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let folder = receive(&mut disk, ScanState::Complete);
    let row = folder
        .rows
        .iter()
        .find(|row| row.path.ends_with("node_modules"))
        .unwrap()
        .clone();
    disk.folder = Some(folder);
    disk.request_trash(&row);
    let (generation, proposal, result) = receive_proposal(&disk);
    assert!(disk.apply_proposal(generation, proposal, result));
    disk.confirm(disk.proposal_id);
    let (status, folder) = receive_cleanup_refresh(&disk);
    let destination = home.join(".Trash/node_modules");
    assert_eq!(status, format!("Moved to {}.", destination.display()));
    assert!(!folder.rows.iter().any(|item| item.path == row.path));
    assert!(!row.path.exists());
    let moved = fs::metadata(&destination).unwrap();
    assert_eq!((moved.dev(), moved.ino()), (expected.dev(), expected.ino()));
    assert_eq!(
        fs::read(destination.join("pkg/index.js")).unwrap(),
        b"scratch fixture"
    );
    disk.close();
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}
#[test]
fn boundary_page_commands_do_not_rescan() {
    let home = scratch();
    let child = home.join("child");
    fs::create_dir_all(&child).unwrap();
    fs::write(child.join("one"), [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    disk.folder = Some(receive(&mut disk, ScanState::Complete));
    disk.enter(child.clone());
    disk.folder = Some(receive(&mut disk, ScanState::Complete));
    let navigation = disk.navigation;
    fs::write(child.join("two"), [2; 4096]).unwrap();
    for key in ["pagedown", "pageup"] {
        disk.key(key);
        assert_eq!(disk.navigation, navigation);
        assert_eq!(disk.folder.as_ref().unwrap().items, 1);
    }
    assert!(disk.mailbox.lock().unwrap().folder.is_none());
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}
#[test]
fn completed_subtree_can_prepare_after_root_cancellation() {
    let home = scratch();
    let child = home.join("child");
    fs::create_dir(&child).unwrap();
    fs::write(child.join("file"), [1; 4096]).unwrap();
    let token = AtomicBool::new(false);
    let root = disk_scan::scan(&home, &home, &token, |_| {
        token.store(true, Ordering::Relaxed);
    });
    assert_eq!(root.state, ScanState::Cancelled);
    let output = Mutex::new(Mailbox::default());
    let foreground = Arc::new(AtomicBool::new(false));
    let mut priority = ScanPriority::new(foreground.clone());
    let browse_token = AtomicBool::new(false);
    let folder = publish_browse(
        &output,
        &root,
        &child,
        0,
        &home,
        ScanControl {
            options: Default::default(),
            token: &browse_token,
            priority: &mut priority,
            identity: (7, 3),
            service: &|| {},
        },
    );
    let completed = (folder.state == ScanState::Complete).then_some((7, 3));
    assert_eq!(folder.state, ScanState::Complete);
    assert_eq!(folder.root, home);
    let row = folder.rows[0].clone();
    assert!(prepare_cleanup(
        completed,
        (7, 3),
        &row.path,
        row.allocated,
        row.identity,
        &home
    )
    .is_ok());
    for identity in [(7, 2), (6, 3)] {
        assert!(prepare_cleanup(
            completed,
            identity,
            &row.path,
            row.allocated,
            row.identity,
            &home
        )
        .is_err());
    }
    assert!(prepare_cleanup(None, (7, 3), &row.path, row.allocated, row.identity, &home).is_err());
    let completed_root = publish_browse(
        &output,
        &root,
        &home,
        0,
        &home,
        ScanControl {
            options: Default::default(),
            token: &browse_token,
            priority: &mut priority,
            identity: (7, 4),
            service: &|| {},
        },
    );
    assert_ne!(completed_root.state, ScanState::Complete);
    let mut disk = DiskSession::with_home(home.clone());
    let _ = receive(&mut disk, ScanState::Complete);
    let mut incomplete = folder;
    incomplete.state = ScanState::Cancelled;
    disk.folder = Some(incomplete);
    disk.request_trash(&row);
    assert!(disk.status.contains("Finish the scan"));
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn controls_v2_fix3_worker_replies_once_per_accepted_command() {
    for cancelled in [false, true] {
        let home = scratch();
        let child = home.join("child");
        fs::create_dir(&child).unwrap();
        fs::write(child.join("file"), [1; 4096]).unwrap();
        fs::write(home.join("cleanup"), [1; 4096]).unwrap();
        let tree = disk_scan::scan(&home, &home, &AtomicBool::new(false), |_| {});
        let row = tree
            .folder(&home, 0, false)
            .rows
            .into_iter()
            .find(|row| !row.directory)
            .unwrap();
        let confirmation =
            Confirmation::new(&row.path, row.allocated, row.identity, &home).unwrap();
        let (sender, receiver) = mpsc::sync_channel(8);
        for generation in [1, 2] {
            sender
                .send(Command::Scan(
                    home.clone(),
                    true,
                    Arc::new(AtomicBool::new(cancelled)),
                    generation,
                    Default::default(),
                    ScanView {
                        path: home.clone(),
                        page: 0,
                    },
                ))
                .unwrap();
        }
        sender
            .send(Command::Browse(
                child.clone(),
                0,
                2,
                1,
                Arc::new(AtomicBool::new(cancelled)),
            ))
            .unwrap();
        sender
            .send(Command::Trash(
                confirmation,
                Arc::new(AtomicBool::new(cancelled)),
                2,
                2,
                child,
                0,
            ))
            .unwrap();
        drop(sender);
        let output = Arc::new(Mutex::new(Mailbox::default()));
        worker_with_trash(
            &receiver,
            output.clone(),
            home.clone(),
            Arc::new(AtomicBool::new(false)),
            |_, _| Err(std::io::Error::other("test keeps the file")),
        );
        let expected = if cancelled {
            ScanState::Cancelled
        } else {
            ScanState::Complete
        };
        assert!(output.lock().unwrap().outcome.iter().all(|(_, _, reply)| {
            if cancelled {
                matches!(reply, ScanReply::Outcome(ScanState::Cancelled))
            } else {
                matches!(reply, ScanReply::Folder(folder) if folder.state == ScanState::Complete)
            }
        }));
        assert_eq!(
            output
                .lock()
                .unwrap()
                .outcome
                .iter()
                .map(|(g, n, reply)| (*g, *n, reply.state().clone()))
                .collect::<VecDeque<_>>(),
            VecDeque::from([
                (1, 0, expected.clone()),
                (2, 0, expected.clone()),
                (2, 1, expected.clone()),
                (2, 2, expected),
            ]),
        );
        assert!(row.path.exists());
        fs::remove_dir_all(home).unwrap();
    }
}

#[test]
fn controls_v2_fix3_missing_tree_ends_browse_and_refresh() {
    let home = scratch();
    fs::write(home.join("file"), [1; 4096]).unwrap();
    let tree = disk_scan::scan(&home, &home, &AtomicBool::new(false), |_| {});
    let row = tree.folder(&home, 0, false).rows[0].clone();
    let confirmation = Confirmation::new(&row.path, row.allocated, row.identity, &home).unwrap();
    let (sender, receiver) = mpsc::sync_channel(8);
    sender
        .send(Command::Scan(
            home.clone(),
            true,
            Arc::new(AtomicBool::new(true)),
            1,
            Default::default(),
            ScanView {
                path: home.clone(),
                page: 0,
            },
        ))
        .unwrap();
    sender
        .send(Command::Browse(
            home.clone(),
            0,
            1,
            1,
            Arc::new(AtomicBool::new(false)),
        ))
        .unwrap();
    sender
        .send(Command::Trash(
            confirmation,
            Arc::new(AtomicBool::new(false)),
            1,
            2,
            home.clone(),
            0,
        ))
        .unwrap();
    drop(sender);
    let output = Arc::new(Mutex::new(Mailbox::default()));
    worker_with_trash(
        &receiver,
        output.clone(),
        home.clone(),
        Arc::new(AtomicBool::new(false)),
        |_, _| Err(std::io::Error::other("test keeps the file")),
    );
    let mailbox = output.lock().unwrap();
    assert_eq!(mailbox.outcome.len(), 3);
    assert!(matches!(
        &mailbox.outcome[1],
        (1, 1, ScanReply::Outcome(ScanState::Failed(_)))
    ));
    assert!(matches!(
        &mailbox.outcome[2],
        (1, 2, ScanReply::Outcome(ScanState::Failed(_)))
    ));
    assert!(row.path.exists());
    fs::remove_dir_all(home).unwrap();
}
#[test]
fn cloud_row_cannot_queue_cleanup_preparation() {
    let home = scratch();
    fs::write(home.join("local-item"), [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let mut folder = receive(&mut disk, ScanState::Complete);
    let mut cloud = folder.rows[0].clone();
    cloud.path = home.join("missing-cloud-item");
    cloud.in_cloud = true;
    let hierarchy = Arc::make_mut(folder.hierarchy.as_mut().unwrap());
    let node = &mut hierarchy.children[0];
    node.name = "missing-cloud-item".into();
    node.raw_name = None;
    node.in_cloud = true;
    folder.rows[0] = cloud;
    disk.folder = Some(folder);
    let (sender, receiver) = mpsc::sync_channel(1);
    disk.sender = sender;

    assert!(disk.key("down"));
    assert!(disk.key("x"));

    assert!(matches!(
        receiver.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
    assert!(disk.mailbox.lock().unwrap().proposal.is_none());
    assert!(disk.confirmation.is_none());
    assert!(disk.status.contains("Cloud"));
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}
#[test]
fn full_queue_preserves_session_on_close_reopen_and_start_over() {
    let home = scratch();
    let mut disk = DiskSession::with_home(home.clone());
    disk.folder = Some(receive(&mut disk, ScanState::Complete));
    let (sender, receiver) = mpsc::sync_channel(1);
    disk.sender = sender;
    disk.browse(home.clone(), 0);
    let identity = (disk.generation(), disk.navigation);
    let folder = disk.folder.clone();
    let token = disk.cancel.clone();
    disk.close();
    assert!(disk.open);
    disk.reopen(Instant::now(), false);
    disk.key("r");
    assert!(Arc::ptr_eq(&token, &disk.cancel));
    assert_eq!(disk.session.as_ref().unwrap().root, home);
    assert_eq!(identity, (disk.generation(), disk.navigation));
    assert_eq!(disk.folder.as_ref().unwrap().items, folder.unwrap().items);
    assert!(disk.status.contains("busy"));
    assert!(matches!(receiver.try_recv(), Ok(Command::Browse(..))));
    let (sender, receiver) = mpsc::sync_channel(1);
    disk.sender = sender;
    disk.key("r");
    assert_ne!(identity.0, disk.generation());
    assert!(matches!(
        receiver.try_recv(),
        Ok(Command::Scan(_, true, _, _, _, _))
    ));
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn expired_reopen_with_full_queue_keeps_state_until_retry() {
    let home = scratch();
    let mut disk = DiskSession::with_home(home.clone());
    let folder = receive(&mut disk, ScanState::Complete);
    disk.close();
    let (sender, receiver) = mpsc::sync_channel(1);
    disk.sender = sender;
    disk.sender.send(Command::Close(Instant::now())).unwrap();
    let generation = disk.generation();
    let token = disk.cancel.clone();
    disk.reopen(Instant::now() + SESSION_RETENTION, false);
    assert!(!disk.open);
    assert_eq!(disk.generation(), generation);
    assert!(Arc::ptr_eq(&token, &disk.cancel));
    assert_eq!(disk.folder.as_ref().unwrap().root, folder.root);
    assert!(disk.status.contains("busy"));
    receiver.recv().unwrap();
    disk.reopen(Instant::now() + SESSION_RETENTION, false);
    assert!(disk.open);
    assert!(matches!(receiver.recv().unwrap(), Command::Reopen(_)));
    disk.key("r");
    assert!(matches!(
        receiver.recv().unwrap(),
        Command::Scan(_, true, _, _, _, _)
    ));
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn reopening_retries_a_cancelled_queued_scan() {
    let home = scratch();
    fs::write(home.join("one"), [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let _ = receive(&mut disk, ScanState::Complete);
    let (started, ready) = mpsc::sync_channel(1);
    let (resume, suspended) = mpsc::sync_channel(1);
    disk.mailbox.lock().unwrap().scan_gate = Some((started, suspended));
    disk.start(home.clone(), true);
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(disk.session.as_ref().unwrap().outcome.is_none());
    let data = home.join("data-volume");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("data"), [1; 4096]).unwrap();
    disk.start(data.clone(), true);
    let queued_token = disk.cancel.clone();
    queued_token.store(true, Ordering::Relaxed);
    disk.close();
    disk.reopen(Instant::now(), false);
    resume.send(()).unwrap();
    let folder = receive(&mut disk, ScanState::Complete);
    assert_eq!(folder.root, data);
    assert_eq!(folder.items, 1);
    assert!(!Arc::ptr_eq(&queued_token, &disk.cancel));
    assert!(!disk.cancel.load(Ordering::Relaxed));
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn start_over_keeps_accepted_root_before_any_reply() {
    let home = scratch();
    let mut disk = DiskSession::with_home(home.clone());
    let _ = receive(&mut disk, ScanState::Complete);
    let (sender, receiver) = mpsc::sync_channel(4);
    disk.sender = sender;
    let data = home.join("data-volume");
    disk.start(data.clone(), true);
    let first = disk.generation();
    assert!(disk.folder.is_none());
    assert!(disk.key("r"));
    assert!(disk.generation() > first);
    assert!(
        matches!(receiver.recv().unwrap(), Command::Scan(root, true, _, _, _, _) if root == data)
    );
    assert!(
        matches!(receiver.recv().unwrap(), Command::Scan(root, true, _, _, _, _) if root == data)
    );
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn later_close_cannot_revive_an_expired_scan() {
    let (sender, receiver) = mpsc::sync_channel(4);
    let now = Instant::now();
    sender.send(Command::Close(now)).unwrap();
    sender.send(Command::Reopen(now)).unwrap();
    sender
        .send(Command::Close(now + SESSION_RETENTION))
        .unwrap();
    let retention = RefCell::new(Retention::default());
    let queue = RefCell::new(VecDeque::new());
    let output = Mutex::new(Mailbox::default());
    let token = AtomicBool::new(false);
    service_retention(&receiver, &queue, &retention, &output, 7, &token, false);
    assert!(matches!(*retention.borrow(), Retention::Expired));
    assert!(token.load(Ordering::Relaxed));
    assert_eq!(output.lock().unwrap().resume, Some(7));
}

#[test]
fn fresh_scan_resets_worker_expiry_before_its_first_callback() {
    let home = scratch();
    fs::write(home.join("one"), [1; 4096]).unwrap();
    let (sender, receiver) = mpsc::sync_channel(4);
    let (started, ready) = mpsc::sync_channel(1);
    let (resume, suspended) = mpsc::sync_channel(1);
    let output = Arc::new(Mutex::new(Mailbox {
        scan_gate: Some((started, suspended)),
        ..Mailbox::default()
    }));
    let mailbox = output.clone();
    let worker_home = home.clone();
    let token = Arc::new(AtomicBool::new(false));
    sender.send(Command::Close(Instant::now())).unwrap();
    sender
        .send(Command::Scan(
            home.clone(),
            true,
            token.clone(),
            7,
            Default::default(),
            ScanView {
                path: home.clone(),
                page: 0,
            },
        ))
        .unwrap();
    let worker = std::thread::spawn(move || {
        worker(
            &receiver,
            output,
            worker_home,
            Arc::new(AtomicBool::new(false)),
        );
    });
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(!token.load(Ordering::Relaxed));
    resume.send(()).unwrap();
    let start = Instant::now();
    loop {
        let mailbox = mailbox.lock().unwrap();
        if mailbox
            .outcome
            .iter()
            .any(|(g, n, reply)| (*g, *n) == (7, 0) && *reply.state() == ScanState::Complete)
        {
            assert_ne!(mailbox.expired, Some(7));
            let ScanReply::Folder(folder) = &mailbox.outcome.back().unwrap().2 else {
                panic!("expected completed folder");
            };
            assert_eq!(folder.items, 1);
            break;
        }
        drop(mailbox);
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!token.load(Ordering::Relaxed));
    drop(sender);
    worker.join().unwrap();
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn start_over_scans_home_when_no_folder_is_available() {
    let home = scratch();
    fs::write(home.join("one"), [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let _ = receive(&mut disk, ScanState::Complete);
    disk.folder = None;
    assert!(disk.key("r"));
    assert_eq!(receive(&mut disk, ScanState::Complete).items, 1);
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}
#[test]
fn cancelled_browse_is_superseded_by_fresh_navigation() {
    let home = scratch();
    fs::create_dir(home.join("child")).unwrap();
    fs::write(home.join("child/file"), [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let _ = receive(&mut disk, ScanState::Complete);
    disk.cancel.store(true, Ordering::Relaxed);
    disk.browse(home.join("child"), 0);
    let first = disk.cancel.clone();
    let child = receive(&mut disk, ScanState::Complete);
    assert_eq!(child.items, 1);
    for _ in 0..16 {
        disk.browse(home.join("child"), 0);
    }
    disk.browse(home.clone(), 0);
    assert!(first.load(Ordering::Relaxed));
    assert!(!disk.cancel.load(Ordering::Relaxed));
    let root = receive(&mut disk, ScanState::Complete);
    assert_eq!(root.path, home);
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}
#[test]
fn full_queue_retains_confirmation_and_last_accepted_identity() {
    let home = scratch();
    let path = home.join("cache");
    fs::write(&path, [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let folder = receive(&mut disk, ScanState::Complete);
    let row = folder.rows[0].clone();
    disk.folder = Some(folder);
    let (sender, receiver) = mpsc::sync_channel(32);
    disk.sender = sender;
    for n in 0..32 {
        disk.browse(home.clone(), n);
    }
    let accepted = (disk.generation(), disk.navigation, disk.proposal_id);
    disk.confirmation = Some(Confirmation::new(&path, row.allocated, row.identity, &home).unwrap());
    disk.start(home.clone(), true);
    assert_eq!(
        (disk.generation(), disk.navigation, disk.proposal_id),
        accepted
    );
    assert!(disk.folder.is_some());
    disk.browse(home.join("unaccepted"), 0);
    assert_eq!(disk.navigation, accepted.1);
    disk.request_trash(&row);
    assert_eq!(disk.proposal_id, accepted.2);
    disk.confirm(disk.proposal_id);
    assert!(disk.confirmation.is_some());
    assert!(!disk.sending);
    assert!(disk.status.contains("busy"));
    for n in 1..=32 {
        assert!(
            matches!(receiver.recv().unwrap(), Command::Browse(_, _, _, navigation, _) if navigation == n)
        );
    }
    disk.confirm(disk.proposal_id);
    assert!(disk.confirmation.is_none());
    assert!(disk.sending);
    assert_eq!(disk.folder.as_ref().unwrap().state, ScanState::Complete);
    assert!(matches!(receiver.recv().unwrap(), Command::Trash(..)));
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}
#[test]
fn close_invalidates_proposals_and_hidden_enter_cannot_cleanup() {
    let home = scratch();
    fs::write(home.join("cache"), [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let folder = receive(&mut disk, ScanState::Complete);
    let row = folder.rows[0].clone();
    disk.folder = Some(folder);
    disk.request_trash(&row);
    let pending = disk.proposal_id;
    disk.close();
    assert!(disk.proposal_id > pending);
    assert!(disk.confirmation.is_none());
    assert!(!disk.key("enter"));
    disk.open = true;
    assert_ne!(disk.proposal_id, pending);
    disk.confirmation =
        Some(Confirmation::new(&row.path, row.allocated, row.identity, &home).unwrap());
    disk.close();
    disk.open = true;
    assert!(disk.confirmation.is_none());
    assert!(!disk.sending);
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}
#[test]
fn row_click_rejects_pending_cleanup_reply() {
    let home = scratch();
    fs::write(home.join("a"), [1; 4096]).unwrap();
    fs::write(home.join("b"), [2; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let folder = receive(&mut disk, ScanState::Complete);
    let row = folder.rows[0].clone();
    let other_index = 1;
    disk.folder = Some(folder);
    disk.request_trash(&row);
    let (generation, proposal_id, result) = receive_proposal(&disk);
    disk.select(other_index);
    assert!(!disk.apply_proposal(generation, proposal_id, result));
    assert_eq!(disk.selected, other_index);
    assert!(disk.confirmation.is_none());
    assert!(!disk.sending);
    assert!(disk.status.is_empty());
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}
#[test]
fn keyboard_selection_rejects_pending_cleanup_reply() {
    let home = scratch();
    fs::write(home.join("a"), [1; 4096]).unwrap();
    fs::write(home.join("b"), [2; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let folder = receive(&mut disk, ScanState::Complete);
    let row = folder.rows[0].clone();
    let other = folder.rows[1].path.clone();
    disk.folder = Some(folder);
    disk.key("down");
    disk.request_trash(&row);
    let (generation, proposal_id, result) = receive_proposal(&disk);
    disk.key("down");
    assert!(!disk.apply_proposal(generation, proposal_id, result));
    assert_eq!(disk.map_row().unwrap().path, other);
    assert!(disk.confirmation.is_none());
    assert!(!disk.sending);
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}
#[test]
fn cleanup_outcomes_refresh_browsed_folder_with_matching_identity() {
    for outcome in ["success", "failure", "unknown"] {
        let home = scratch();
        fs::create_dir_all(home.join("child")).unwrap();
        let path = home.join("child/cache");
        fs::write(&path, [1; 4096]).unwrap();
        let mut disk = DiskSession::with_home(home.clone());
        let _ = receive(&mut disk, ScanState::Complete);
        let (sender, receiver) = mpsc::sync_channel(32);
        disk.sender = sender;
        let output = disk.mailbox.clone();
        let worker_home = home.clone();
        let worker = std::thread::spawn(move || {
            worker_with_trash(
                &receiver,
                output,
                worker_home,
                Arc::new(AtomicBool::new(false)),
                |confirmation, _| {
                    let destination = confirmation.path.with_file_name("moved");
                    if outcome != "failure" {
                        fs::rename(&confirmation.path, &destination)?;
                    }
                    if outcome == "success" {
                        Ok(destination)
                    } else {
                        Err(std::io::Error::other(outcome))
                    }
                },
            )
        });
        disk.start(home.clone(), true);
        let _ = receive(&mut disk, ScanState::Complete);
        disk.browse(home.join("child"), 0);
        let folder = receive(&mut disk, ScanState::Complete);
        let row = folder.rows[0].clone();
        disk.folder = Some(folder);
        disk.confirmation =
            Some(Confirmation::new(&row.path, row.allocated, row.identity, &home).unwrap());
        disk.confirm(disk.proposal_id);
        let (status, folder) = receive_cleanup_refresh(&disk);
        assert!(!status.contains("Rescanning"), "{status}");
        assert_eq!(folder.path, home.join("child"));
        assert_eq!(
            folder.rows[0].path.file_name().unwrap(),
            if outcome == "failure" {
                "cache"
            } else {
                "moved"
            }
        );
        drop(disk);
        worker.join().unwrap();
        fs::remove_dir_all(home).unwrap();
    }
}
#[test]
fn mailbox_notifications_are_bounded_and_idle_has_no_wake() {
    use futures::{FutureExt, StreamExt};
    let (wake, mut events) = futures::channel::mpsc::channel(1);
    let mut mailbox = Mailbox {
        wake: Some(wake),
        ..Mailbox::default()
    };
    assert!(events.next().now_or_never().is_none());
    for _ in 0..1000 {
        mailbox.notify();
    }
    let mut count = 0;
    while events.next().now_or_never().is_some() {
        count += 1;
    }
    assert!(count > 0 && count <= 2);
    assert!(events.next().now_or_never().is_none());
    mailbox.notify();
    assert_eq!(events.next().now_or_never(), Some(Some(())));
}
#[test]
fn close_and_reopen_keep_completed_tree_and_start_over_refreshes() {
    let home = scratch();
    fs::write(home.join("one"), [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    disk.folder = Some(receive(&mut disk, ScanState::Complete));
    let generation = disk.generation();
    disk.close();
    fs::write(home.join("two"), [2; 4096]).unwrap();
    disk.reopen(Instant::now(), false);
    assert_eq!(disk.generation(), generation);
    assert_eq!(disk.folder.as_ref().unwrap().items, 1);
    assert_eq!(disk.folder.as_ref().unwrap().state, ScanState::Complete);
    assert!(!disk.cancel.load(Ordering::Relaxed));
    assert!(disk.key("r"));
    let refreshed = receive(&mut disk, ScanState::Complete);
    assert_eq!(refreshed.items, 2);
    assert!(!refreshed.cached);
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn close_keeps_completed_tree_without_queuing_a_scan() {
    let home = scratch();
    fs::write(home.join("one"), [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let folder = receive(&mut disk, ScanState::Complete);
    let (sender, receiver) = mpsc::sync_channel(4);
    disk.sender = sender;

    disk.close();
    disk.reopen(Instant::now(), false);

    assert_eq!(disk.folder.as_ref().unwrap().root, folder.root);
    assert_eq!(disk.folder.as_ref().unwrap().state, ScanState::Complete);
    assert!(matches!(receiver.recv().unwrap(), Command::Close(_)));
    assert!(matches!(receiver.recv().unwrap(), Command::Reopen(_)));
    assert!(receiver.try_recv().is_err());
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn completed_tree_expires_before_reopen_and_scans_fresh_data() {
    let home = scratch();
    fs::write(home.join("one"), [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let original = receive(&mut disk, ScanState::Complete);
    disk.close();
    fs::write(home.join("two"), [2; 4096]).unwrap();

    disk.reopen(Instant::now() + SESSION_RETENTION, false);
    let fresh = receive(&mut disk, ScanState::Complete);

    assert_eq!(original.items, 1);
    assert_eq!(fresh.items, 2);
    assert!(!fresh.cached);
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn close_cancels_a_pending_scan_immediately() {
    let home = scratch();
    fs::write(home.join("one"), [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let _ = receive(&mut disk, ScanState::Complete);
    let (started, ready) = mpsc::sync_channel(1);
    let (resume, suspended) = mpsc::sync_channel(1);
    disk.mailbox.lock().unwrap().scan_gate = Some((started, suspended));
    disk.start(home.clone(), true);
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    let generation = disk.generation();
    let token = disk.cancel.clone();
    disk.close();
    let cancelled_at_close = token.load(Ordering::Relaxed);
    resume.send(()).unwrap();
    let start = Instant::now();
    let outcome = loop {
        if let Some((reply_generation, _, outcome)) =
            disk.mailbox.lock().unwrap().outcome.pop_front()
        {
            if reply_generation == generation {
                break outcome;
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "worker timed out"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    drop(disk);
    fs::remove_dir_all(home).unwrap();
    assert!(
        cancelled_at_close,
        "close must signal the running scan at once"
    );
    assert_eq!(*outcome.state(), ScanState::Cancelled);
}

#[test]
fn fix1_close_cancels_browse_and_trash_refresh() {
    close_cancels_followup_scan(false);
}
#[test]
fn fix1_close_cancels_trash_refresh() {
    close_cancels_followup_scan(true);
}
fn close_cancels_followup_scan(trash: bool) {
    let home = scratch();
    fs::create_dir(home.join("child")).unwrap();
    fs::write(home.join("child/item"), [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let _ = receive(&mut disk, ScanState::Complete);
    disk.browse(home.join("child"), 0);
    let folder = receive(&mut disk, ScanState::Complete);
    let (sender, receiver) = mpsc::sync_channel(4);
    disk.sender = sender;
    if trash {
        let row = &folder.rows[0];
        disk.confirmation =
            Some(Confirmation::new(&row.path, row.allocated, row.identity, &home).unwrap());
        disk.confirm(disk.proposal_id);
        assert!(matches!(receiver.recv().unwrap(), Command::Trash(..)));
    } else {
        disk.browse(home.join("child"), 0);
        assert!(matches!(receiver.recv().unwrap(), Command::Browse(..)));
    }
    let token = disk.cancel.clone();
    disk.close();
    let cancelled = token.load(Ordering::Relaxed);
    drop(disk);
    fs::remove_dir_all(home).unwrap();
    assert!(cancelled, "close must cancel the scan, trash={trash}");
}

#[test]
fn fix1_reopen_delivers_restart_with_one_free_queue_slot() {
    let home = scratch();
    let mut disk = DiskSession::with_home(home.clone());
    let _ = receive(&mut disk, ScanState::Complete);
    let (sender, receiver) = mpsc::sync_channel(1);
    disk.sender = sender;
    disk.start_over();
    receiver.recv().unwrap();
    disk.close();
    receiver.recv().unwrap();
    let generation = disk.generation();
    disk.sender.send(Command::Close(Instant::now())).unwrap();
    disk.reopen(Instant::now(), false);
    assert!(!disk.open, "a full queue must leave the restart retryable");
    assert_eq!(disk.generation(), generation);
    assert!(disk.cancel.load(Ordering::Relaxed));
    receiver.recv().unwrap();
    disk.reopen(Instant::now(), false);
    let commands: Vec<_> = receiver.try_iter().collect();
    let scans = commands
        .iter()
        .filter(|c| matches!(c, Command::Scan(..)))
        .count();
    assert_eq!(scans, 1, "the only queue slot must deliver the restart");
    assert!(disk.open);
    assert_eq!(disk.generation(), generation + 1);
    assert!(!disk.cancel.load(Ordering::Relaxed));
    assert_eq!(disk.status, "Scanning…");
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn fix1_restarted_browse_restores_folder_and_options() {
    let home = scratch();
    let child = home.join("child");
    fs::create_dir(&child).unwrap();
    fs::write(child.join("visible"), [1; 4096]).unwrap();
    fs::write(child.join(".hidden"), [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let _ = receive(&mut disk, ScanState::Complete);
    disk.options.include_hidden = false;
    disk.start_over();
    let retained = receive(&mut disk, ScanState::Complete);
    let original_sender = disk.sender.clone();
    let (sender, receiver) = mpsc::sync_channel(4);
    disk.sender = sender;
    disk.browse(child.clone(), 0);
    receiver.recv().unwrap();
    disk.close();
    receiver.recv().unwrap();
    assert!(Arc::ptr_eq(
        retained.hierarchy.as_ref().unwrap(),
        disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap(),
    ));
    disk.sender = original_sender;
    disk.reopen(Instant::now(), false);
    let folder = receive(&mut disk, ScanState::Complete);
    assert_eq!(folder.root, home);
    assert_eq!(folder.path, child);
    assert!(folder.hierarchy.is_some());
    assert_eq!(folder.rows.len(), 1);
    assert_eq!(folder.rows[0].path, child.join("visible"));
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn fix1_close_during_trash_stops_refresh_and_restarts_without_repeating_move() {
    let home = scratch();
    let child = home.join("child");
    fs::create_dir(&child).unwrap();
    fs::write(child.join("item"), [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let _ = receive(&mut disk, ScanState::Complete);
    let (sender, receiver) = mpsc::sync_channel(32);
    disk.sender = sender;
    let output = disk.mailbox.clone();
    let worker_home = home.clone();
    let (started, ready) = mpsc::sync_channel(1);
    let (release, held) = mpsc::sync_channel(1);
    let moves = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let moved = moves.clone();
    let worker = std::thread::spawn(move || {
        worker_with_trash(
            &receiver,
            output,
            worker_home,
            Arc::new(AtomicBool::new(false)),
            |confirmation, _| {
                moved.fetch_add(1, Ordering::Relaxed);
                started.send(()).unwrap();
                held.recv().unwrap();
                let destination = confirmation.path.with_file_name("moved");
                fs::rename(&confirmation.path, &destination)?;
                Ok(destination)
            },
        );
    });
    disk.start_over();
    let _ = receive(&mut disk, ScanState::Complete);
    disk.browse(child.clone(), 0);
    let retained = receive(&mut disk, ScanState::Complete);
    let row = &retained.rows[0];
    disk.confirmation =
        Some(Confirmation::new(&row.path, row.allocated, row.identity, &home).unwrap());
    disk.confirm(disk.proposal_id);
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    let token = disk.cancel.clone();
    disk.close();
    let cancelled_at_close = token.load(Ordering::Relaxed);
    release.send(()).unwrap();
    let (_, cancelled) = receive_cleanup_reply(&disk);
    assert!(cancelled_at_close);
    assert_eq!(*cancelled.state(), ScanState::Cancelled);
    disk.mailbox
        .lock()
        .unwrap()
        .outcome
        .push_back((disk.generation(), disk.navigation, cancelled));
    disk.consume_mailbox();
    assert!(Arc::ptr_eq(
        retained.hierarchy.as_ref().unwrap(),
        disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap()
    ));
    disk.reopen(Instant::now(), false);
    let folder = receive(&mut disk, ScanState::Complete);
    assert_eq!(folder.root, home);
    assert_eq!(folder.path, child);
    assert_eq!(folder.rows[0].path, child.join("moved"));
    assert_eq!(moves.load(Ordering::Relaxed), 1);
    drop(disk);
    worker.join().unwrap();
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn reopening_restarts_a_closed_scan_with_its_root_and_options() {
    let home = scratch();
    let mut disk = DiskSession::with_home(home.clone());
    let _ = receive(&mut disk, ScanState::Complete);
    disk.options.apparent_size = true;
    disk.options.include_hidden = false;
    let (sender, receiver) = mpsc::sync_channel(4);
    disk.sender = sender;

    let root = home.join("scan-root");
    disk.start(root.clone(), true);
    let (first_root, first_force, first_token, first_options) = match receiver.recv().unwrap() {
        Command::Scan(root, force, token, _, options, _) => (root, force, token, options),
        _ => panic!("expected the initial scan command"),
    };
    disk.close();
    let cancelled_at_close = first_token.load(Ordering::Relaxed);
    disk.reopen(Instant::now(), false);

    let mut restarted = Vec::new();
    while let Ok(command) = receiver.try_recv() {
        if let Command::Scan(root, force, _, _, options, _) = command {
            restarted.push((root, force, options));
        }
    }
    let status = disk.status.clone();
    drop(disk);
    fs::remove_dir_all(home).unwrap();

    assert!(
        cancelled_at_close,
        "close must signal the running scan at once"
    );
    assert_eq!(restarted.len(), 1, "reopen must queue exactly one scan");
    let (restarted_root, restarted_force, restarted_options) = restarted.pop().unwrap();
    assert_eq!(first_root, root);
    assert!(first_force);
    assert_eq!(restarted_root, first_root);
    assert_eq!(restarted_force, first_force);
    assert_eq!(restarted_options.apparent_size, first_options.apparent_size);
    assert_eq!(restarted_options.follow_links, first_options.follow_links);
    assert_eq!(
        restarted_options.include_hidden,
        first_options.include_hidden
    );
    assert_eq!(
        restarted_options.one_filesystem,
        first_options.one_filesystem
    );
    assert_eq!(restarted_options.max_depth, first_options.max_depth);
    assert_eq!(
        restarted_options.dedup_hardlinks,
        first_options.dedup_hardlinks
    );
    assert_eq!(restarted_options.metric, first_options.metric);
    assert_eq!(
        restarted_options.threads.max_threads,
        first_options.threads.max_threads
    );
    assert_eq!(
        restarted_options.threads.adaptive,
        first_options.threads.adaptive
    );
    assert_eq!(
        restarted_options.threads.retained_throughput.to_bits(),
        first_options.threads.retained_throughput.to_bits()
    );
    assert_eq!(
        restarted_options.threads.system_cpu_limit.map(f64::to_bits),
        first_options.threads.system_cpu_limit.map(f64::to_bits)
    );
    assert_eq!(
        restarted_options.max_retained_bytes,
        first_options.max_retained_bytes
    );
    assert_eq!(status, "Scanning…");
}

#[test]
fn closed_scan_cancels_and_reopen_starts_fresh_scan() {
    let home = scratch();
    fs::write(home.join("one"), [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let _ = receive(&mut disk, ScanState::Complete);
    let (started, ready) = mpsc::sync_channel(1);
    let (resume, suspended) = mpsc::sync_channel(1);
    disk.mailbox.lock().unwrap().scan_gate = Some((started, suspended));
    disk.start(home.clone(), true);
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    let token = disk.cancel.clone();
    disk.close();
    let cancelled_at_close = token.load(Ordering::Relaxed);
    resume.send(()).unwrap();
    let cancelled = receive(&mut disk, ScanState::Cancelled);
    assert_eq!(cancelled.state, ScanState::Cancelled);
    fs::write(home.join("two"), [2; 4096]).unwrap();
    disk.reopen(Instant::now(), false);
    assert_eq!(disk.status, "Scanning…");
    let fresh = receive(&mut disk, ScanState::Complete);
    assert!(cancelled_at_close);
    assert_eq!(fresh.items, 2);
    assert!(!fresh.cached);
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn expired_running_scan_is_cancelled_and_cache_is_released() {
    let home = scratch();
    for n in 0..256 {
        fs::create_dir(home.join(format!("dir-{n}"))).unwrap();
    }
    let mut disk = DiskSession::with_home(home.clone());
    let _ = receive(&mut disk, ScanState::Complete);
    let (started, ready) = mpsc::sync_channel(1);
    let (resume, suspended) = mpsc::sync_channel(1);
    disk.mailbox.lock().unwrap().scan_gate = Some((started, suspended));
    disk.start(home.clone(), true);
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    let token = disk.cancel.clone();
    disk.close();
    disk.sender.send(Command::Close(Instant::now())).unwrap();
    resume.send(()).unwrap();
    let start = Instant::now();
    while disk.mailbox.lock().unwrap().expired != Some(disk.generation()) {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(token.load(Ordering::Relaxed));
    disk.consume_mailbox();
    assert!(disk.folder.is_none());
    disk.reopen(Instant::now(), false);
    let fresh = receive(&mut disk, ScanState::Complete);
    assert!(!fresh.cached);
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn worker_expires_closed_cache_without_reopening() {
    let home = scratch();
    fs::write(home.join("one"), [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    disk.folder = Some(receive(&mut disk, ScanState::Complete));
    disk.close();
    disk.sender.send(Command::Close(Instant::now())).unwrap();

    let start = Instant::now();
    loop {
        let mailbox = disk.mailbox.lock().unwrap();
        if mailbox.expired == Some(disk.generation()) {
            assert!(mailbox.folder.is_none());
            break;
        }
        drop(mailbox);
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
    fs::write(home.join("two"), [2; 4096]).unwrap();
    disk.reopen(Instant::now(), false);
    let fresh = receive(&mut disk, ScanState::Complete);
    assert_eq!(fresh.items, 2);
    assert!(!fresh.cached);
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn completed_scan_is_cached_until_explicit_rescan() {
    let home = scratch();
    fs::write(home.join("one"), [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let first = receive(&mut disk, ScanState::Complete);
    assert_eq!(first.items, 1);
    assert!(!first.cached);
    fs::write(home.join("two"), [2; 4096]).unwrap();
    disk.start(home.clone(), false);
    let cached = receive(&mut disk, ScanState::Complete);
    assert_eq!(cached.items, 1);
    assert!(cached.cached);
    disk.start(home.clone(), true);
    let refreshed = receive(&mut disk, ScanState::Complete);
    assert_eq!(refreshed.items, 2);
    assert!(!refreshed.cached);
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}
#[test]
fn confirmation_requires_separate_event_and_only_matching_proposal_consumes_once() {
    let home = scratch();
    let path = home.join("cache");
    fs::write(&path, [1; 4096]).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let folder = receive(&mut disk, ScanState::Complete);
    let row = folder.rows[0].clone();
    disk.folder = Some(folder);
    disk.confirm(0);
    assert!(!disk.sending);
    disk.request_trash(&row);
    let start = Instant::now();
    let proposal = loop {
        if let Some((_, _, result)) = disk.mailbox.lock().unwrap().proposal.take() {
            break result.unwrap();
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    };
    disk.confirmation = Some(proposal);
    disk.confirm(disk.proposal_id + 1);
    assert!(disk.confirmation.is_some());
    // Use a disconnected sender so this test never moves any data.
    let (sender, receiver) = mpsc::sync_channel(32);
    drop(receiver);
    disk.sender = sender;
    disk.confirm(disk.proposal_id);
    assert!(disk.confirmation.is_some());
    assert!(!disk.sending);
    disk.sending = false;
    disk.confirm(disk.proposal_id);
    assert!(!disk.sending);
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}
#[test]
fn stale_navigation_and_generation_replies_are_identifiable() {
    let home = scratch();
    fs::create_dir(home.join("child")).unwrap();
    let mut disk = DiskSession::with_home(home.clone());
    let _ = receive(&mut disk, ScanState::Complete);
    let generation = disk.generation();
    disk.browse(home.join("child"), 0);
    let folder = receive(&mut disk, ScanState::Complete);
    assert_eq!(folder.path, home.join("child"));
    assert_eq!(disk.navigation, 1);
    disk.start(home.clone(), true);
    assert!(disk.generation() > generation);
    assert_eq!(disk.navigation, 0);
    let _ = receive(&mut disk, ScanState::Complete);
    drop(disk);
    fs::remove_dir_all(home).unwrap();
}

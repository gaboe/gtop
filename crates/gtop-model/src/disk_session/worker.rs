//! The scan worker thread.

use super::*;

pub(super) fn worker(
    receiver: mpsc::Receiver<Command>,
    output: Arc<Mutex<Mailbox>>,
    home: PathBuf,
    foreground: Arc<AtomicBool>,
) {
    worker_with_trash(receiver, output, home, foreground, |confirmation, home| {
        confirmation.trash(home)
    });
}
pub(super) fn worker_with_trash(
    receiver: mpsc::Receiver<Command>,
    output: Arc<Mutex<Mailbox>>,
    home: PathBuf,
    foreground: Arc<AtomicBool>,
    mut trash: impl FnMut(Confirmation, &Path) -> std::io::Result<PathBuf>,
) {
    let mut priority = ScanPriority::new(foreground);
    let mut cache: HashMap<PathBuf, Tree> = HashMap::new();
    let mut active: Option<Tree> = None;
    let mut scan_options = gtop_disk::scan::ScanOptions::default();
    let mut generation = 0;
    let mut completed = None;
    let retention = RefCell::new(Retention::default());
    let queue = RefCell::new(VecDeque::new());
    loop {
        service_retention(
            &receiver,
            &queue,
            &retention,
            &output,
            generation,
            &AtomicBool::new(false),
            active.is_none(),
        );
        let expired = retention.borrow_mut().expire(Instant::now());
        if expired {
            active = None;
            cache.clear();
            completed = None;
            let mut mailbox = output.lock().unwrap();
            mailbox.folder = None;
            mailbox.outcome.retain(|(g, _, _)| *g != generation);
            mailbox.proposal = None;
            mailbox.expired = Some(generation);
            mailbox.notify();
        }
        let command = if let Some(command) = queue.borrow_mut().pop_front() {
            command
        } else {
            let deadline = retention.borrow().deadline();
            let result = match deadline {
                Some(deadline) => {
                    receiver.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                }
                None => receiver
                    .recv()
                    .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
            };
            match result {
                Ok(command) => command,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        };
        match command {
            Command::Close(deadline) => {
                retention.borrow_mut().close(deadline);
            }
            Command::Reopen(now) => {
                let mut retained = retention.borrow_mut();
                let expired = retained.expire(now);
                if !expired {
                    *retained = Retention::Open;
                }
                if expired || active.is_none() {
                    let mut mailbox = output.lock().unwrap();
                    mailbox.resume = Some(generation);
                    mailbox.notify();
                }
            }
            Command::Scan(root, force, token, scan_generation, options, view) => {
                if scan_options.include_hidden != options.include_hidden
                    || scan_options.apparent_size != options.apparent_size
                {
                    cache.clear();
                    active = None;
                }
                scan_options = options.clone();
                let expired = retention.borrow_mut().expire(Instant::now());
                if expired {
                    active = None;
                    cache.clear();
                }
                *retention.borrow_mut() = Retention::default();
                generation = scan_generation;
                if token.load(Ordering::Relaxed) {
                    active = None;
                    completed = None;
                    finish_command(
                        &output,
                        generation,
                        0,
                        ScanReply::Outcome(ScanState::Cancelled),
                    );
                    continue;
                }
                if let Some(tree) = active.take().filter(|t| t.state == ScanState::Complete) {
                    cache.insert(tree.root.clone(), tree);
                }
                let browsing = view.path;
                let page = view.page;
                let navigation = 0;
                if !force {
                    if let Some(tree) = cache.remove(&root).filter(|t| {
                        std::fs::symlink_metadata(&root).is_ok_and(|m| {
                            use std::os::unix::fs::MetadataExt;
                            t.nodes[0].identity
                                == (disk_scan::FileId {
                                    device: m.dev(),
                                    inode: m.ino(),
                                })
                        })
                    }) {
                        output.lock().unwrap().scan_bytes =
                            Some((generation, tree.observed_bytes()));
                        let outcome = if browsing == tree.root {
                            tree.folder(&browsing, page, true)
                        } else {
                            publish_browse(
                                &output,
                                &tree,
                                &browsing,
                                page,
                                &home,
                                ScanControl {
                                    options: options.clone(),
                                    token: &token,
                                    priority: &mut priority,
                                    identity: (generation, navigation),
                                    service: &|| {
                                        service_retention(
                                            &receiver, &queue, &retention, &output, generation,
                                            &token, false,
                                        )
                                    },
                                },
                            )
                        };
                        completed = (outcome.state == ScanState::Complete
                            && !token.load(Ordering::Relaxed))
                        .then_some((generation, navigation));
                        finish_command(&output, generation, navigation, ScanReply::Folder(outcome));
                        active = Some(tree);
                        continue;
                    }
                }
                cache.remove(&root);
                while cache.len() > 1 {
                    let key = cache.keys().next().unwrap().clone();
                    cache.remove(&key);
                }
                priority.update();
                let tree = disk_scan::scan_with_options(
                    &root,
                    &home,
                    &token,
                    |tree| {
                        service_retention(
                            &receiver, &queue, &retention, &output, generation, &token, false,
                        );
                        if browsing == tree.root || tree.state != ScanState::Complete {
                            publish(
                                &output, tree, &browsing, page, false, generation, navigation,
                            );
                        }
                    },
                    || {
                        service_retention(
                            &receiver, &queue, &retention, &output, generation, &token, false,
                        );
                        priority.update()
                    },
                    options.clone(),
                );
                priority.restore();
                let outcome = publish_browse(
                    &output,
                    &tree,
                    &browsing,
                    page,
                    &home,
                    ScanControl {
                        options: options.clone(),
                        token: &token,
                        priority: &mut priority,
                        identity: (generation, navigation),
                        service: &|| {
                            service_retention(
                                &receiver, &queue, &retention, &output, generation, &token, false,
                            )
                        },
                    },
                );
                completed = (outcome.state == ScanState::Complete
                    && !token.load(Ordering::Relaxed))
                .then_some((generation, navigation));
                active = Some(tree);
                finish_command(&output, generation, navigation, ScanReply::Folder(outcome));
            }
            Command::Browse(path, p, g, n, token) => {
                if g != generation {
                    continue;
                }
                let outcome = if token.load(Ordering::Relaxed) {
                    ScanReply::Outcome(ScanState::Cancelled)
                } else if let Some(tree) = &active {
                    ScanReply::Folder(publish_browse(
                        &output,
                        tree,
                        &path,
                        p,
                        &home,
                        ScanControl {
                            options: scan_options.clone(),
                            token: &token,
                            priority: &mut priority,
                            identity: (generation, n),
                            service: &|| {
                                service_retention(
                                    &receiver, &queue, &retention, &output, generation, &token,
                                    false,
                                )
                            },
                        },
                    ))
                } else {
                    ScanReply::Outcome(ScanState::Failed(
                        "Scan data is unavailable. Rescan the folder.".into(),
                    ))
                };
                completed = (*outcome.state() == ScanState::Complete
                    && !token.load(Ordering::Relaxed))
                .then_some((generation, n));
                finish_command(&output, generation, n, outcome);
            }
            Command::Prepare(path, size, identity, g, n, proposal) => {
                let result = prepare_cleanup(completed, (g, n), &path, size, identity, &home);
                let mut mailbox = output.lock().unwrap();
                mailbox.proposal = Some((g, proposal, result));
                mailbox.notify();
            }
            Command::Trash(confirmation, token, g, n, path, p) => {
                let result = trash(confirmation, &home);
                let mut mailbox = output.lock().unwrap();
                let final_status = match result {
                    Ok(destination) => format!("Moved to {}.", destination.display()),
                    Err(e) => format!("Move to Trash failed: {e}"),
                };
                mailbox.status = Some(format!("{final_status} Rescanning to refresh sizes."));
                mailbox.notify();
                drop(mailbox);
                cache.clear();
                if g == generation {
                    let outcome = if token.load(Ordering::Relaxed) {
                        ScanReply::Outcome(ScanState::Cancelled)
                    } else if let Some(tree) = active.take() {
                        let root = tree.root.clone();
                        let browsing = path;
                        let page = p;
                        let navigation = n;
                        priority.update();
                        let refreshed = disk_scan::scan_with_options(
                            &root,
                            &home,
                            &token,
                            |tree| {
                                service_retention(
                                    &receiver, &queue, &retention, &output, generation, &token,
                                    false,
                                );
                                if browsing == tree.root || tree.state != ScanState::Complete {
                                    publish(
                                        &output, tree, &browsing, page, false, generation,
                                        navigation,
                                    );
                                }
                            },
                            || {
                                service_retention(
                                    &receiver, &queue, &retention, &output, generation, &token,
                                    false,
                                );
                                priority.update()
                            },
                            scan_options.clone(),
                        );
                        priority.restore();
                        let outcome = publish_browse(
                            &output,
                            &refreshed,
                            &browsing,
                            page,
                            &home,
                            ScanControl {
                                options: scan_options.clone(),
                                token: &token,
                                priority: &mut priority,
                                identity: (generation, navigation),
                                service: &|| {
                                    service_retention(
                                        &receiver, &queue, &retention, &output, generation, &token,
                                        false,
                                    )
                                },
                            },
                        );
                        active = Some(refreshed);
                        ScanReply::Folder(outcome)
                    } else {
                        ScanReply::Outcome(ScanState::Failed(
                            "Scan data is unavailable. Rescan the folder.".into(),
                        ))
                    };
                    completed = (*outcome.state() == ScanState::Complete
                        && !token.load(Ordering::Relaxed))
                    .then_some((generation, n));
                    finish_command(&output, generation, n, outcome);
                    let mut mailbox = output.lock().unwrap();
                    mailbox.status = Some(final_status);
                    mailbox.notify();
                }
            }
        }
    }
}

//! Replies the scan worker sends and the cleanup helpers.

use super::*;

pub(super) fn publish(
    output: &Mutex<Mailbox>,
    tree: &Tree,
    path: &Path,
    page: usize,
    cached: bool,
    generation: u64,
    navigation: u64,
) {
    if tree.state != ScanState::Scanning {
        return;
    }
    let folder = tree.folder(path, page, cached);
    {
        let mut mailbox = output.lock().unwrap();
        mailbox.scan_bytes = Some((generation, tree.observed_bytes()));
        mailbox.folder = Some((generation, navigation, folder));
        mailbox.notify();
    }
    #[cfg(any(test, feature = "test-hooks"))]
    if tree.state == ScanState::Scanning {
        let gate = output.lock().unwrap().scan_gate.take();
        if let Some((started, resume)) = gate {
            started.send(()).unwrap();
            resume.recv().unwrap();
        }
    }
}
pub(super) fn finish_command(
    output: &Mutex<Mailbox>,
    generation: u64,
    navigation: u64,
    reply: ScanReply,
) {
    let mut mailbox = output.lock().unwrap();
    mailbox.outcome.push_back((generation, navigation, reply));
    mailbox.notify();
}

pub(super) fn publish_browse(
    output: &Mutex<Mailbox>,
    tree: &Tree,
    path: &Path,
    page: usize,
    home: &Path,
    control: ScanControl<'_>,
) -> Folder {
    output.lock().unwrap().scan_bytes = Some((control.identity.0, tree.observed_bytes()));
    let ScanControl {
        token,
        priority,
        identity,
        service,
        options,
    } = control;
    let (generation, navigation) = identity;
    if path == tree.root || !path.starts_with(&tree.root) {
        return tree.folder(&tree.root, page, false);
    }
    priority.update();
    let subtree = disk_scan::scan_beneath_with_options(
        &tree.root,
        path,
        home,
        token,
        |subtree| {
            service();
            if subtree.state != ScanState::Scanning {
                return;
            }
            let mut folder = subtree.folder(path, page, false);
            folder.root = tree.root.clone();
            let mut mailbox = output.lock().unwrap();
            mailbox.folder = Some((generation, navigation, folder));
            mailbox.notify();
        },
        || {
            service();
            priority.update()
        },
        options,
    );
    priority.restore();
    let mut folder = subtree.folder(path, page, false);
    folder.root = tree.root.clone();
    folder
}
pub struct ScanControl<'a> {
    pub(super) options: gtop_disk::scan::ScanOptions,
    pub(super) token: &'a AtomicBool,
    pub(super) priority: &'a mut ScanPriority,
    pub(super) identity: (u64, u64),
    pub(super) service: &'a dyn Fn(),
}
pub struct ScanPriority {
    pub(super) foreground: Arc<AtomicBool>,
    pub(super) applied_foreground: bool,
}
impl ScanPriority {
    pub(super) fn new(foreground: Arc<AtomicBool>) -> Self {
        disk_scan::background_priority();
        Self {
            foreground,
            applied_foreground: false,
        }
    }
    pub(super) fn update(&mut self) -> disk_scan::ScanUrgency {
        let foreground = self.foreground.load(Ordering::Acquire);
        self.set(foreground);
        if foreground {
            disk_scan::ScanUrgency::Foreground
        } else {
            disk_scan::ScanUrgency::Background
        }
    }
    pub(super) fn restore(&mut self) {
        self.set(false);
    }
    pub(super) fn set(&mut self, foreground: bool) {
        if self.applied_foreground == foreground {
            return;
        }
        if foreground {
            disk_scan::foreground_priority();
        } else {
            disk_scan::background_priority();
        }
        self.applied_foreground = foreground;
    }
}
pub(super) fn prepare_cleanup(
    completed: Option<(u64, u64)>,
    requested: (u64, u64),
    path: &Path,
    size: u64,
    identity: disk_scan::FileId,
    home: &Path,
) -> Result<Confirmation, String> {
    if completed != Some(requested) {
        return Err("Scan changed. Rescan before cleanup.".into());
    }
    Confirmation::new(path, size, identity, home).map_err(|e| e.to_string())
}

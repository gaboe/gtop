//! DiskSession methods: scanning, navigation, cleanup and the command mailbox.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::PoisonError;

use super::*;

/// What the explorer says after a panic ended a command of the worker.
pub(super) const WORKER_FAILED: &str = "The disk worker failed. Scan again.";

impl DiskSession {
    pub fn new(visible: bool) -> Self {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into()));
        Self::with_home_and_visibility(home, visible)
    }
    #[cfg(test)]
    pub fn with_home(home: PathBuf) -> Self {
        Self::with_home_and_visibility(home, false)
    }
    /// Holds the next scan at its first partial tree: the receiver hears when it waits,
    /// and the sender lets it go on. For the tests of a running scan.
    #[cfg(any(test, feature = "test-data"))]
    pub fn hold_next_scan(&self) -> (mpsc::Receiver<()>, mpsc::SyncSender<()>) {
        let (started, waits) = mpsc::sync_channel(1);
        let (resume, suspended) = mpsc::sync_channel(1);
        self.mailbox.lock().unwrap().scan_gate = Some((started, suspended));
        (waits, resume)
    }
    pub fn with_home_and_visibility(home: PathBuf, visible: bool) -> Self {
        let (sender, receiver) = mpsc::sync_channel(32);
        let (wake, events) = futures::channel::mpsc::channel(1);
        let mailbox = Arc::new(Mutex::new(Mailbox {
            wake: Some(wake),
            ..Mailbox::default()
        }));
        let output = mailbox.clone();
        let worker_home = home.clone();
        let foreground = Arc::new(AtomicBool::new(visible));
        let worker_foreground = foreground.clone();
        std::thread::Builder::new()
            .name("disk-scan".into())
            .spawn(move || {
                // A panic ends one command: the worker starts again with an empty state
                // and takes the next one.
                while catch_unwind(AssertUnwindSafe(|| {
                    worker(
                        &receiver,
                        output.clone(),
                        worker_home.clone(),
                        worker_foreground.clone(),
                    );
                }))
                .is_err()
                {
                    let mut mailbox = output.lock().unwrap_or_else(PoisonError::into_inner);
                    output.clear_poison();
                    mailbox.failed = true;
                    mailbox.notify();
                }
            })
            .expect("start disk worker");
        let mut disk = Self {
            inspector_resize: Default::default(),
            volume: None,
            volume_query: Arc::new(gtop_disk::inspector::VolumeReadout::query),
            scan_bytes: None,
            options: Default::default(),
            map: Default::default(),
            open: true,
            session: None,
            navigation: 0,
            home: home.clone(),
            sender,
            mailbox,
            events: Some(events),
            cancel: Arc::new(AtomicBool::new(false)),
            foreground,
            folder: None,
            selected: 0,
            confirmation: None,
            proposal_id: 0,
            #[cfg(any(test, feature = "test-data"))]
            trash_answers: 0,
            sending: false,
            row_children: Default::default(),
            status: String::new(),
            status_kind: StatusKind::Message,
            scroll_request: None,
        };
        disk.start(home, false);
        disk
    }
    pub fn set_visible(&self, visible: bool) {
        self.foreground
            .store(visible && self.open, Ordering::Release);
    }
    pub fn close(&mut self) {
        if !self.open {
            return;
        }
        if !self.accepted(Command::Close(Instant::now() + SESSION_RETENTION)) {
            return;
        }
        self.open = false;
        if let Some(session) = self
            .session
            .as_mut()
            .filter(|session| session.activity == ScanActivity::Running)
        {
            session.activity = ScanActivity::Interrupted;
            self.cancel.store(true, Ordering::Relaxed);
        }
        self.inspector_resize.finish();
        self.set_visible(false);
        self.invalidate_proposal();
    }
    pub fn reopen(&mut self, now: Instant, visible: bool) {
        let interrupted = self.session.as_ref().and_then(|session| {
            (session.activity == ScanActivity::Interrupted).then(|| {
                (
                    session.root.clone(),
                    session.force,
                    session.options.clone(),
                    session.view.clone(),
                )
            })
        });
        if let Some((root, force, options, view)) = interrupted {
            let generation = self.generation();
            self.start_view(root, force, options, view);
            if self.generation() == generation {
                return;
            }
        } else if !self.accepted(Command::Reopen(now)) {
            return;
        }
        self.open = true;
        self.inspector_resize.finish();
        self.set_visible(visible);
        if self.folder.is_none()
            && !self
                .session
                .as_ref()
                .is_some_and(|session| session.outcome.is_none())
        {
            self.start_over();
        }
    }
    pub fn generation(&self) -> u64 {
        self.session
            .as_ref()
            .map_or(0, |session| session.generation)
    }
    pub fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
        self.status_kind = StatusKind::Message;
    }
    pub fn set_scan_status(&mut self, generation: u64, status: impl Into<String>) {
        self.status = status.into();
        self.status_kind = StatusKind::Scan(generation);
    }
    pub fn clear_status(&mut self) {
        self.status.clear();
        self.status_kind = StatusKind::Message;
    }
    pub fn apply_outcome(&mut self, generation: u64, navigation: u64, outcome: ScanState) {
        if navigation != self.navigation {
            return;
        }
        let root =
            if let Some(session) = self.session.as_mut().filter(|s| s.generation == generation) {
                session.outcome = Some(outcome.clone());
                if outcome != ScanState::Scanning && session.activity == ScanActivity::Running {
                    session.activity = ScanActivity::Finished;
                }
                Some(session.root.clone())
            } else {
                None
            };
        if let Some(root) = root {
            if self.map.previous_result {
                let message = match &outcome {
                    ScanState::Failed(error) => {
                        Some(format!("Previous result. Replacement failed: {error}"))
                    }
                    ScanState::Cancelled => Some("Previous result. Replacement cancelled.".into()),
                    _ => None,
                };
                if let Some(message) = message {
                    self.set_status(message);
                    if let Some(folder) = &mut self.folder {
                        folder.state = outcome.clone();
                    }
                }
            }
            if self.status_kind == StatusKind::Scan(generation) {
                match &outcome {
                    ScanState::Complete => self.clear_status(),
                    ScanState::Cancelled => self.set_status("Scan cancelled."),
                    ScanState::Failed(error) => {
                        self.set_status(format!("Scan failed: {error}"));
                    }
                    ScanState::Scanning => {}
                }
            }
            self.refresh_volume(&root);
        }
    }
    pub fn refresh_volume(&mut self, root: &Path) {
        self.volume = Some((self.volume_query)(root));
    }
    pub fn apply_expiry(&mut self, generation: u64) {
        if generation != self.generation() {
            return;
        }
        self.folder = None;
        self.volume = None;
        self.scan_bytes = None;
        self.map = Default::default();
        self.invalidate_proposal();
        if self.open {
            self.start_over();
        }
    }
    pub fn consume_mailbox(&mut self) -> bool {
        let mut mailbox = self.mailbox.lock().unwrap_or_else(PoisonError::into_inner);
        let failed = std::mem::take(&mut mailbox.failed);
        let expired = mailbox.expired.take();
        let mut folder = mailbox.folder.take();
        let status = mailbox.status.take();
        let proposal = mailbox.proposal.take();
        let outcomes = std::mem::take(&mut mailbox.outcome);
        let scan_bytes = mailbox.scan_bytes.take();
        let resume = mailbox.resume.take();
        drop(mailbox);
        if let Some((_, bytes)) = scan_bytes.filter(|(g, _)| *g == self.generation()) {
            self.scan_bytes = Some(bytes);
        }
        for (generation, navigation, outcome) in outcomes {
            self.apply_outcome(generation, navigation, outcome.state().clone());
            if generation == self.generation() && navigation == self.navigation {
                if let ScanReply::Folder(result) = outcome {
                    folder = Some((generation, navigation, result));
                }
            }
        }
        if expired == Some(self.generation()) {
            self.apply_expiry(self.generation());
            folder = None;
        } else if self.open && resume == Some(self.generation()) {
            self.start_over();
        }
        if let Some((g, id, result)) = proposal {
            self.apply_proposal(g, id, result);
        }
        if let Some(status) = status {
            if self.sending {
                if let Some(session) = &self.session {
                    let root = session.root.clone();
                    self.refresh_volume(&root);
                }
            }
            self.set_status(status);
            self.sending = false;
        }
        if failed {
            folder = None;
            self.worker_failed();
        }
        if let Some((_, _, folder)) =
            folder.filter(|(g, n, _)| *g == self.generation() && *n == self.navigation)
        {
            if !self.open
                && self
                    .session
                    .as_ref()
                    .is_some_and(|session| session.activity == ScanActivity::Interrupted)
                && self
                    .folder
                    .as_ref()
                    .is_some_and(|old| old.state == ScanState::Complete)
            {
                return false;
            }
            if folder.hierarchy.is_none()
                && self
                    .folder
                    .as_ref()
                    .is_some_and(|old| old.hierarchy.is_some())
                && self.map.previous_result
            {
                if !matches!(folder.state, ScanState::Scanning) {
                    self.set_status(match &folder.state {
                        ScanState::Failed(error) => {
                            format!("Previous result. Replacement failed: {error}")
                        }
                        _ => "Previous result. Replacement cancelled.".into(),
                    });
                    self.folder.as_mut().unwrap().state = folder.state;
                }
                return true;
            }
            if folder.hierarchy.is_some() && self.map.previous_result {
                self.clear_status();
                self.map.previous_result = false;
            }
            let same_hierarchy = self.folder.as_ref().is_some_and(|previous| {
                match (&previous.hierarchy, &folder.hierarchy) {
                    (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                    (None, None) => true,
                    _ => false,
                }
            });
            if !same_hierarchy || self.map.pending_selection.is_some() {
                self.restore_map_selection(&folder);
            }
            self.selected = self.selected.min(folder.rows.len().saturating_sub(1));
            self.remember_map_root(&folder);
            self.folder = Some(folder);
            return true;
        }
        false
    }
    /// The worker lost the command it ran and its tree: nothing scans or moves now, and
    /// the folder on screen has nothing behind it to browse.
    fn worker_failed(&mut self) {
        let failed = ScanState::Failed(WORKER_FAILED.into());
        self.folder = None;
        self.map = Default::default();
        self.invalidate_proposal();
        self.apply_outcome(self.generation(), self.navigation, failed);
        self.set_status(WORKER_FAILED);
        self.sending = false;
    }
    pub fn invalidate_proposal(&mut self) {
        if self.status == "Checking cleanup path…" {
            self.clear_status();
        }
        self.confirmation = None;
        self.proposal_id += 1;
    }
    pub fn select(&mut self, index: usize) {
        self.invalidate_proposal();
        self.selected = index;
    }
    pub fn apply_proposal(
        &mut self,
        generation: u64,
        proposal_id: u64,
        result: Result<Confirmation, String>,
    ) -> bool {
        if generation != self.generation() || proposal_id != self.proposal_id || !self.open {
            return false;
        }
        match result {
            Ok(proposal) => {
                self.confirmation = Some(proposal);
                self.clear_status();
            }
            Err(error) => self.set_status(error),
        }
        true
    }
    pub fn accepted(&mut self, command: Command) -> bool {
        match self.sender.try_send(command) {
            Ok(()) => true,
            Err(mpsc::TrySendError::Full(_)) => {
                self.set_status("Disk worker busy. Try again.");
                false
            }
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.set_status("Disk worker unavailable. Reopen the application.");
                false
            }
        }
    }
    pub fn start(&mut self, root: PathBuf, force: bool) {
        self.start_with_options(root, force, self.options.clone());
    }
    pub fn start_with_options(
        &mut self,
        root: PathBuf,
        force: bool,
        options: gtop_disk::scan::ScanOptions,
    ) {
        let view = ScanView {
            path: root.clone(),
            page: 0,
        };
        self.start_view(root, force, options, view);
    }
    pub fn start_view(
        &mut self,
        root: PathBuf,
        force: bool,
        options: gtop_disk::scan::ScanOptions,
        view: ScanView,
    ) {
        let cancel = Arc::new(AtomicBool::new(false));
        let generation = self.generation() + 1;
        if !self.accepted(Command::Scan(
            root.clone(),
            force,
            cancel.clone(),
            generation,
            options.clone(),
            view.clone(),
        )) {
            return;
        }
        let replacement = self
            .session
            .as_ref()
            .is_some_and(|session| session.root == root);
        let previous_selection = if replacement {
            self.map_row()
                .or_else(|| self.map.pending_selection.clone())
        } else {
            None
        };
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = cancel;
        self.refresh_volume(&root);
        self.scan_bytes = None;
        self.map_visit(view.path.clone());
        self.session = Some(ScanSession {
            root,
            generation,
            force,
            options,
            outcome: None,
            view,
            activity: ScanActivity::Running,
        });
        self.invalidate_proposal();
        self.navigation = 0;
        self.map.reset_navigation();
        self.map.previous_result = false;
        self.selected = 0;
        self.map.pending_selection = previous_selection;
        self.folder = None;
        self.set_scan_status(generation, "Scanning…");
    }
    pub fn start_over(&mut self) {
        let root = self
            .session
            .as_ref()
            .map(|session| session.root.clone())
            .unwrap_or_else(|| self.home.clone());
        self.start(root, true);
    }
    pub fn browse(&mut self, path: PathBuf, page: usize) {
        let navigation = self.navigation + 1;
        let token = Arc::new(AtomicBool::new(false));
        if !self.accepted(Command::Browse(
            path.clone(),
            page,
            self.generation(),
            navigation,
            token.clone(),
        )) {
            return;
        }
        self.invalidate_proposal();
        self.map.reset_navigation();
        self.map_visit(path.clone());
        if let Some(session) = &mut self.session {
            session.view = ScanView { path, page };
            session.activity = ScanActivity::Running;
            session.outcome = None;
        }
        self.selected = 0;
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = token;
        self.navigation = navigation;
        self.scroll_request = Some(ScrollIntent::Top);
    }
    pub fn change_page(&mut self, forward: bool) {
        if let Some(folder) = &self.folder {
            let page = if forward {
                (folder.page + 1).min(folder.pages.saturating_sub(1))
            } else {
                folder.page.saturating_sub(1)
            };
            if page != folder.page {
                self.browse(folder.path.clone(), page);
            }
        }
    }
    pub fn enter(&mut self, path: PathBuf) {
        self.browse(path, 0);
    }
    pub fn up(&mut self) {
        if let Some(folder) = self.folder.as_ref() {
            if folder.path != folder.root {
                if let Some(parent) = folder.path.parent() {
                    self.enter(parent.into());
                }
            }
        }
    }
    pub fn request_trash(&mut self, row: &disk_scan::Row) {
        if row.in_cloud {
            self.set_status("Cloud items cannot be prepared for cleanup");
            return;
        }
        if self.sending {
            return;
        }
        if !self
            .folder
            .as_ref()
            .is_some_and(|f| f.state == ScanState::Complete)
        {
            self.set_status("Finish the scan before cleanup");
            return;
        }
        let proposal = self.proposal_id + 1;
        if !self.accepted(Command::Prepare(
            row.path.clone(),
            row.allocated,
            row.identity,
            self.generation(),
            self.navigation,
            proposal,
        )) {
            return;
        }
        self.proposal_id = proposal;
        self.confirmation = None;
        self.release_map_keyboard();
        self.set_status("Checking cleanup path…");
    }

    pub fn confirm(&mut self, rendered_proposal: u64) {
        #[cfg(any(test, feature = "test-data"))]
        if rendered_proposal == self.proposal_id && self.confirmation.is_some() {
            self.trash_answers += 1;
        }
        if rendered_proposal != self.proposal_id || !self.open || self.sending {
            return;
        }
        if let Some(confirmation) = self.confirmation.take() {
            let token = Arc::new(AtomicBool::new(false));
            match self.sender.try_send(Command::Trash(
                confirmation,
                token.clone(),
                self.generation(),
                self.navigation + 1,
                self.folder.as_ref().unwrap().path.clone(),
                self.folder.as_ref().unwrap().page,
            )) {
                Ok(()) => {
                    self.navigation += 1;
                    self.sending = true;
                    self.cancel = token;
                    if let Some(session) = &mut self.session {
                        session.activity = ScanActivity::Running;
                        session.outcome = None;
                    }
                    self.set_status("Moving item to Trash…");
                }
                Err(error) => {
                    self.set_status(match &error {
                        mpsc::TrySendError::Full(_) => "Disk worker busy. Try again.",
                        mpsc::TrySendError::Disconnected(_) => {
                            "Disk worker unavailable. Reopen the application."
                        }
                    });
                    let (mpsc::TrySendError::Full(Command::Trash(confirmation, ..))
                    | mpsc::TrySendError::Disconnected(Command::Trash(confirmation, ..))) = error
                    else {
                        unreachable!()
                    };
                    self.confirmation = Some(confirmation);
                }
            }
        }
    }
    pub fn key(&mut self, key: &str) -> bool {
        if !self.open {
            return false;
        }
        if key == "d" && !self.map_filtering() {
            self.close();
            return true;
        }
        let owner = self.keyboard_owner(key);
        if owner == KeyboardOwner::Confirmation {
            match key {
                "y" | "enter" => self.confirm(self.proposal_id),
                "n" | "escape" => self.confirmation = None,
                _ => {}
            }
            return true;
        }
        if self.map_controls_key(owner, key) {
            return true;
        }
        if key == "d" {
            self.close();
            return true;
        }
        if self.map_key(key) {
            return true;
        }
        match key {
            "escape" => {
                self.close();
            }
            "backspace" | "left" => self.up(),
            "down" | "j" => {
                let selected = (self.selected + 1).min(
                    self.folder
                        .as_ref()
                        .map_or(0, |f| f.rows.len().saturating_sub(1)),
                );
                if selected != self.selected {
                    self.select(selected);
                }
            }
            "up" | "k" => {
                let selected = self.selected.saturating_sub(1);
                if selected != self.selected {
                    self.select(selected);
                }
            }
            "enter" | "right" => {
                if let Some(row) = self
                    .folder
                    .as_ref()
                    .and_then(|f| f.rows.get(self.selected))
                    .filter(|n| n.directory && !n.skipped_volume && !n.in_cloud)
                {
                    self.enter(row.path.clone());
                }
            }
            "x" => {
                if let Some(row) = self
                    .folder
                    .as_ref()
                    .and_then(|f| f.rows.get(self.selected))
                    .cloned()
                {
                    self.request_trash(&row);
                }
            }
            "c" => self.cancel.store(true, Ordering::Relaxed),
            "r" => {
                self.start_over();
            }
            "pagedown" | "pageup" => self.change_page(key == "pagedown"),
            _ => return false,
        }
        if let Some(row) = self.folder.as_ref().and_then(|f| f.rows.get(self.selected)) {
            if let Some((_, child)) = self
                .row_children
                .borrow()
                .iter()
                .find(|(path, _)| *path == row.path)
            {
                self.scroll_request = Some(ScrollIntent::Nearest(*child));
            }
        }
        true
    }
}

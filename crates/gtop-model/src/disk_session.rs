//! The disk explorer session: scan worker, cache, navigation and cleanup
//! requests. It holds no view handle.

use crate::{
    disk_map,
    disk_scan::{self, Confirmation, Folder, ScanState, Tree},
    inspector_model,
    refresh::SESSION_RETENTION,
};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::Instant,
};

mod publish;
mod session;
pub use publish::*;
mod worker;
use worker::*;
#[cfg(test)]
mod map_tests;
#[cfg(test)]
mod tests;

/// The scroll a list asks for after a selection change. The view applies it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollIntent {
    Top,
    Nearest(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyboardOwner {
    Confirmation,
    Disclosure,
    Siblings,
    Filter,
    Findings,
    Map,
}

#[derive(Default)]
pub enum Retention {
    #[default]
    Open,
    Closed(Instant),
    Expired,
}
impl Retention {
    pub fn expire(&mut self, now: Instant) -> bool {
        if matches!(self, Self::Closed(deadline) if now >= *deadline) {
            *self = Self::Expired;
        }
        matches!(self, Self::Expired)
    }
    pub fn close(&mut self, deadline: Instant) {
        if !matches!(self, Self::Expired) {
            *self = Self::Closed(deadline);
        }
    }
    pub fn deadline(&self) -> Option<Instant> {
        match self {
            Self::Closed(deadline) => Some(*deadline),
            _ => None,
        }
    }
}

fn cancel_expired_scan(retention: &RefCell<Retention>, token: &AtomicBool) {
    if retention.borrow_mut().expire(Instant::now()) {
        token.store(true, Ordering::Relaxed);
    }
}

fn service_retention(
    receiver: &mpsc::Receiver<Command>,
    queue: &RefCell<VecDeque<Command>>,
    retention: &RefCell<Retention>,
    output: &Mutex<Mailbox>,
    generation: u64,
    token: &AtomicBool,
    empty: bool,
) {
    let mut queue = queue.borrow_mut();
    while let Ok(command) = receiver.try_recv() {
        queue.push_back(command);
    }
    while let Some(command) = queue.front() {
        match command {
            Command::Close(deadline) => retention.borrow_mut().close(*deadline),
            Command::Reopen(now) => {
                let mut retention = retention.borrow_mut();
                let expired = retention.expire(*now);
                if !expired {
                    *retention = Retention::Open;
                }
                if expired || empty {
                    let mut mailbox = output.lock().unwrap();
                    mailbox.resume = Some(generation);
                    mailbox.notify();
                }
            }
            _ => break,
        }
        queue.pop_front();
    }
    cancel_expired_scan(retention, token);
}

pub enum Command {
    Scan(
        PathBuf,
        bool,
        Arc<AtomicBool>,
        u64,
        gtop_disk::scan::ScanOptions,
        ScanView,
    ),
    Close(Instant),
    Reopen(Instant),
    Browse(PathBuf, usize, u64, u64, Arc<AtomicBool>),
    Trash(Confirmation, Arc<AtomicBool>, u64, u64, PathBuf, usize),
    Prepare(PathBuf, u64, disk_scan::FileId, u64, u64, u64),
}
#[derive(Default)]
pub struct Mailbox {
    pub proposal: Option<(u64, u64, Result<Confirmation, String>)>,
    pub expired: Option<u64>,
    #[cfg(any(test, feature = "test-data"))]
    pub scan_gate: Option<(mpsc::SyncSender<()>, mpsc::Receiver<()>)>,
    pub outcome: VecDeque<(u64, u64, ScanReply)>,
    pub scan_bytes: Option<(u64, u64)>,
    pub resume: Option<u64>,
    pub folder: Option<(u64, u64, Folder)>,
    pub status: Option<String>,
    /// A panic ended the command that the worker ran.
    pub failed: bool,
    pub wake: Option<futures::channel::mpsc::Sender<()>>,
}
#[derive(Debug)]
pub enum ScanReply {
    Folder(Folder),
    Outcome(ScanState),
}
impl ScanReply {
    pub fn state(&self) -> &ScanState {
        match self {
            Self::Folder(folder) => &folder.state,
            Self::Outcome(state) => state,
        }
    }
}
impl Mailbox {
    pub fn notify(&mut self) {
        if let Some(wake) = &mut self.wake {
            let _ = wake.try_send(());
        }
    }
}
#[derive(Clone)]
pub struct ScanView {
    pub path: PathBuf,
    pub page: usize,
}
#[derive(PartialEq, Eq)]
pub enum ScanActivity {
    Running,
    Finished,
    Interrupted,
}
pub struct ScanSession {
    pub root: PathBuf,
    pub generation: u64,
    pub force: bool,
    pub options: gtop_disk::scan::ScanOptions,
    pub outcome: Option<ScanState>,
    pub view: ScanView,
    pub activity: ScanActivity,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum StatusKind {
    #[default]
    Message,
    Scan(u64),
}

pub struct DiskSession {
    pub inspector_resize: inspector_model::InspectorResize,
    pub volume: Option<gtop_disk::inspector::VolumeReadout>,
    pub volume_query: Arc<dyn Fn(&Path) -> gtop_disk::inspector::VolumeReadout + Send + Sync>,
    pub scan_bytes: Option<u64>,
    pub options: gtop_disk::scan::ScanOptions,
    pub map: disk_map::MapModel,
    pub open: bool,
    pub session: Option<ScanSession>,
    pub navigation: u64,
    pub home: PathBuf,
    pub sender: mpsc::SyncSender<Command>,
    pub mailbox: Arc<Mutex<Mailbox>>,
    pub events: Option<futures::channel::mpsc::Receiver<()>>,
    pub cancel: Arc<AtomicBool>,
    pub foreground: Arc<AtomicBool>,
    pub folder: Option<Folder>,
    pub selected: usize,
    pub confirmation: Option<Confirmation>,
    pub proposal_id: u64,
    /// The yes answers that found their question still waiting, for the tests.
    #[cfg(any(test, feature = "test-data"))]
    pub trash_answers: u32,
    pub sending: bool,
    pub row_children: std::cell::RefCell<Vec<(PathBuf, usize)>>,
    pub status: String,
    pub status_kind: StatusKind,
    pub scroll_request: Option<ScrollIntent>,
}
impl Drop for DiskSession {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

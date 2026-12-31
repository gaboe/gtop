//! The disk explorer.
//!
//! All state lives in `gtop_model::disk_session::DiskSession` (scan worker, cache,
//! navigation, cleanup requests) and its `MapModel`. An [`Explorer`] holds that
//! session behind a `RefCell` and two signals: `rev` changes with every change but
//! a hover, `hover` with the hovered tile. The reads of [`projection`] and the Rust
//! views of [`parts`] follow them, and every change goes through `Explorer::act`,
//! which runs it, then handles what the model asked for: the folder picker and the
//! scroll of a list.
//!
//! The explorer covers the whole window while it is open (an `overlay`).
//! The move-to-Trash confirmation is a strip in the inspector, above the status
//! (`ui/DiskInspector.tsx`).
//!
//! The screen is `ui/Disk.tsx`; [`pane`] puts it over the window. The key map sends
//! its keys to [`Explorer::key`], and `d` opens the explorer.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use futures::StreamExt;
use gtop_disk::{classify::Category, exploration::Mode, treemap::TileKind};
use gtop_model::{
    disk_controls::{Command, Disclosure, menu_rows},
    disk_map::{finding_locations, node_path},
    disk_scan::{Folder, ScanState},
    disk_session::{DiskSession, ScanActivity, ScrollIntent},
    model::bytes,
    palette::{Tokens, kind_style},
};
use nsh_base::{HandleEdge, resize_handle};
use nsh_core::{Bounds, Points, WheelDelta, prelude::*};

use crate::{app::AppModel, theme::JETBRAINS_MONO, treemap, vfd};

mod frame;
use frame::*;
pub mod parts;
pub mod projection;
mod toolbar;
use toolbar::*;
mod inspector;
use inspector::*;
mod folders;
use folders::*;

/// Height of the list rows of the entries, findings and sibling menus.
const ENTRY_HEIGHT: f32 = 26.0;
const FINDING_HEIGHT: f32 = 76.0;
const SIBLING_HEIGHT: f32 = 28.0;
/// The longest time between the two presses of a double press on the resize edge.
const DOUBLE_PRESS: Duration = Duration::from_millis(500);
/// How far a wheel line scrolls the map, in points (GPUI: `pixel_delta(20)`).
const LINE_POINTS: f32 = 20.0;

/// What the treemap painter drew last, for the headless tests.
#[derive(Default)]
pub struct PaintProbe {
    /// Times the canvas was drawn.
    pub paints: AtomicUsize,
    /// Tile fills of the last drawing.
    pub tiles: AtomicUsize,
    /// Hatched tiles of the last drawing.
    pub hatched: AtomicUsize,
    /// Named tiles of the last drawing.
    pub labelled: AtomicUsize,
    /// The canvas size of the last drawing.
    pub canvas: Mutex<(f32, f32)>,
}

/// The lists the model asks to scroll.
#[derive(Default)]
struct Lists {
    entries: Cell<Option<ElementRef>>,
    findings: Cell<Option<ElementRef>>,
    siblings: Cell<Option<ElementRef>>,
    rows: Cell<Option<ElementRef>>,
    /// The filter's text field: it owns the typed text while it has the keyboard.
    filter: Cell<Option<ElementRef>>,
}

/// What the model asked for during one change, collected under the borrow and
/// done after it.
#[derive(Default)]
struct Work {
    filtering: bool,
    open: bool,
    choose: bool,
    scrolls: Vec<(Which, ScrollIntent)>,
}

#[derive(Clone, Copy)]
enum Which {
    Rows,
    Siblings,
    Entries,
    Findings,
}

struct Shared {
    home: PathBuf,
    session: RefCell<Option<DiskSession>>,
    rev: Signal<u64>,
    hover: Signal<u64>,
    open: Signal<bool>,
    /// The width of the overlay, as its last layout gave it.
    window: Signal<f32>,
    /// Whether the model had the filter on the keyboard after the last change.
    was_filtering: Cell<bool>,
    lists: Lists,
    /// The proposal whose strip TSX drew last: a key answers no other.
    drawn: Cell<u64>,
    /// The keys of the paths the reads showed, see [`Explorer::key_of`].
    keys: RefCell<std::collections::HashMap<PathBuf, String>>,
    probe: Arc<PaintProbe>,
}

/// The handle of the disk explorer. Cloning copies the handle.
#[derive(Clone)]
pub struct Explorer(Rc<Shared>);

#[derive(Default)]
struct Slot(Option<Explorer>);

/// Runs a task that lives as long as the app. A task belongs to the owner that
/// spawns it, and the buttons that start these are rebuilt with every change of
/// the explorer, so a task spawned from one would end with it.
fn spawn_for_the_app(task: impl std::future::Future<Output = ()> + 'static) {
    Owner::detached().run(|| spawn(task));
}

/// The app's explorer, made on first use over `$HOME`.
pub fn explorer() -> Explorer {
    let slot = global::<Slot>();
    if let Some(explorer) = slot.with_untracked(|slot| slot.0.clone()) {
        return explorer;
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into()));
    let explorer = Owner::detached().run(|| Explorer::new(home, Arc::default()));
    slot.set(Slot(Some(explorer.clone())));
    explorer
}

/// Makes `explorer` the app's explorer, in place of the one [`explorer`] makes over
/// `$HOME`: the tests give one over a temporary tree.
pub fn install(explorer: Explorer) {
    global::<Slot>().set(Slot(Some(explorer)));
}

impl Explorer {
    /// An explorer that scans `home` first. It starts nothing until [`Self::open`].
    /// Made inside the runtime (it makes signals), under an owner that lives as
    /// long as the app.
    pub fn new(home: PathBuf, probe: Arc<PaintProbe>) -> Self {
        Self(Rc::new(Shared {
            home,
            session: RefCell::new(None),
            rev: signal(0),
            hover: signal(0),
            open: signal(false),
            window: signal(1480.0),
            was_filtering: Cell::new(false),
            lists: Lists::default(),
            drawn: Cell::new(0),
            keys: Default::default(),
            probe,
        }))
    }

    /// Changes the session as the views do ([`Self::act`]): for the tests.
    #[doc(hidden)]
    pub fn with_session<R>(&self, change: impl FnOnce(&mut DiskSession) -> R) -> Option<R> {
        self.act(change)
    }

    /// The filter's text field, once it is drawn: for the tests, which place its caret.
    #[doc(hidden)]
    pub fn filter_field(&self) -> Option<ElementRef> {
        self.0.lists.filter.get()
    }

    /// What the painter drew.
    pub fn probe(&self) -> Arc<PaintProbe> {
        self.0.probe.clone()
    }

    /// Whether the explorer is open (reading it subscribes).
    pub fn is_open(&self) -> bool {
        self.0.open.get()
    }

    /// Whether a move to Trash waits for its answer (reading it subscribes).
    pub fn confirming(&self) -> bool {
        self.0.rev.get();
        self.read(|disk| disk.confirmation.is_some())
            .unwrap_or(false)
    }

    /// TSX drew the strip of the proposal `proposal`.
    fn question_drawn(&self, proposal: u64) {
        self.0.drawn.set(proposal);
    }

    /// Whether the proposal that waits is on screen, so a key may answer it.
    pub(crate) fn question_is_drawn(&self) -> bool {
        let session = self.0.session.borrow();
        session
            .as_ref()
            .is_some_and(|disk| disk.proposal_id == self.0.drawn.get())
    }

    /// Opens the explorer: the first time over a fresh scan of the home folder,
    /// later by reopening the retained session (`SESSION_RETENTION`).
    pub fn open(&self) {
        let events = {
            let mut slot = self.0.session.borrow_mut();
            match slot.as_mut() {
                Some(disk) => {
                    disk.reopen(Instant::now(), true);
                    None
                }
                None => {
                    let mut disk = DiskSession::with_home_and_visibility(self.0.home.clone(), true);
                    let events = disk.events.take();
                    *slot = Some(disk);
                    events
                }
            }
        };
        if let Some(mut events) = events {
            let me = self.clone();
            spawn_for_the_app(async move {
                while events.next().await.is_some() {
                    me.act(|disk| {
                        disk.consume_mailbox();
                    });
                }
            });
        }
        self.act(|_| ());
    }

    /// Closes the explorer; the session stays for `SESSION_RETENTION`.
    pub fn close(&self) {
        if self.0.open.get_untracked() {
            self.act(DiskSession::close);
        }
    }

    /// Hands a key (GPUI spelling: `"enter"`, `"escape"`, `"shift-tab"`, a character)
    /// to the explorer. True when it used the key.
    pub fn key(&self, key: &str) -> bool {
        self.act(|disk| disk.key(key)).unwrap_or(false)
    }

    /// The filter field's text changed.
    fn set_filter(&self, text: &str) {
        self.act(|disk| disk.set_map_filter(text));
    }

    /// The filter field has the keyboard: the model sends its keys there (a press on
    /// the field did it, the slash key already has).
    fn start_filtering(&self) {
        let filtering = self
            .0
            .session
            .borrow()
            .as_ref()
            .is_some_and(DiskSession::map_filtering);
        if !filtering {
            self.command(Command::Key("/"));
        }
    }

    /// The filter field lost the keyboard.
    fn stop_filtering(&self) {
        let filtering = self
            .0
            .session
            .borrow()
            .as_ref()
            .is_some_and(DiskSession::map_filtering);
        if filtering {
            self.act(DiskSession::leave_map_filter);
        }
    }

    /// Runs one change of the session, then does what the model asked for.
    /// Everything that changes the session goes through here.
    fn act<R>(&self, change: impl FnOnce(&mut DiskSession) -> R) -> Option<R> {
        let (result, work) = {
            let mut slot = self.0.session.borrow_mut();
            let disk = slot.as_mut()?;
            let result = change(disk);
            let mut work = Work {
                filtering: disk.map_filtering(),
                open: disk.open,
                choose: disk.take_choose_folder(),
                ..Work::default()
            };
            if let Some(intent) = disk.scroll_request.take() {
                work.scrolls.push((Which::Rows, intent));
            }
            if let Some(intent) = disk.map.sibling_scroll.take() {
                work.scrolls.push((Which::Siblings, intent));
            }
            if let Some(intent) = disk.map.entry_scroll.take() {
                work.scrolls.push((Which::Entries, intent));
            }
            if let Some(intent) = disk.map.finding_scroll.take() {
                work.scrolls.push((Which::Findings, intent));
            }
            (result, work)
        };
        self.after(work);
        Some(result)
    }

    fn after(&self, work: Work) {
        self.0.open.set(work.open);
        self.0.rev.update(|rev| *rev += 1);
        // The slash key puts the keyboard in the filter field; the end of the
        // filtering (Enter, Escape, another mode) takes it back out.
        if let Some(field) = self.0.lists.filter.get()
            && self.0.was_filtering.replace(work.filtering) != work.filtering
        {
            if work.filtering {
                field.focus();
            } else {
                field.blur();
            }
        }
        for (which, intent) in work.scrolls {
            let list = match which {
                Which::Rows => &self.0.lists.rows,
                Which::Siblings => &self.0.lists.siblings,
                Which::Entries => &self.0.lists.entries,
                Which::Findings => &self.0.lists.findings,
            };
            if let Some(list) = list.get() {
                match intent {
                    ScrollIntent::Top => list.scroll_to_offset(Points::ZERO, false),
                    ScrollIntent::Nearest(index) => {
                        list.scroll_to_index(index as u32, Percentage(0.0), Points::ZERO, false);
                    }
                }
            }
        }
        if work.choose {
            self.choose_folder();
        }
    }

    /// The system's folder picker; the chosen folder is scanned.
    fn choose_folder(&self) {
        let answer = file_dialog()
            .title("Scan folder")
            .button_label("Scan folder")
            .open_folder();
        let me = self.clone();
        spawn_for_the_app(async move {
            if let Ok(Some(path)) = answer.await {
                me.act(|disk| disk.start(path, false));
            }
        });
    }

    /// Reads the session; subscribes to every change but a hover. `None` before
    /// the first open.
    fn read<R>(&self, read: impl FnOnce(&DiskSession) -> R) -> Option<R> {
        self.0.rev.get();
        self.0.session.borrow().as_ref().map(read)
    }

    /// Moves the hover to `tile` and tells the canvas.
    fn hover_to(&self, tile: Option<TileKind>) {
        let changed = {
            let mut slot = self.0.session.borrow_mut();
            match slot.as_mut() {
                Some(disk) if disk.map.hovered != tile => {
                    disk.map.hovered = tile;
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.0.hover.update(|hover| *hover += 1);
        }
    }

    /// A press anywhere ends the keyboard walk through the findings. Nothing
    /// changes, so no view is made again, when no walk is on.
    fn leave_findings(&self) {
        let walking = self
            .0
            .session
            .borrow()
            .as_ref()
            .is_some_and(|disk| disk.map.finding_cursor.is_some());
        if walking {
            self.act(|disk| disk.map.leave_findings_navigation());
        }
    }

    fn command(&self, command: Command) {
        self.act(|disk| disk.run_controls_command(command));
    }
}

/// Opens the app's explorer as the GPUI app's `open_disk` does: the details panel
/// (nothing selected), the history moment and the palette panel give way to it.
pub fn open_disk(model: &AppModel) {
    batch(|| {
        model.selected.set(None);
        model.moment.set(None);
        model.palette_open.set(false);
    });
    explorer().open();
}

/// The explorer over the whole window while it is open, with `children` in it;
/// nothing while it is closed.
pub fn pane(model: &AppModel, children: Prop<Children>) -> impl IntoElement {
    let explorer = explorer();
    let open = explorer.0.open;
    let model = model.clone();
    when(
        move || open.get(),
        move || workspace(model.clone(), explorer.clone(), children),
    )
}

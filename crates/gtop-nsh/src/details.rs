//! S7: the details panel of the selected process.
//!
//! The panel shows the process that [`AppModel::selected`] names: header, the last 90 s of
//! its CPU, what the history knows of it, readouts, executable, arguments,
//! command and environment, with Close and Kill under them. A process that left
//! the list stays on screen with an EXITED marker, from the last sample that had it.
//!
//! One text selection runs across the four text sections (plan E10): the
//! scrolling body is one selectable view (`selectable`), every text in it is
//! `select_none` except the four values, which are `select_text`. nsh-core's
//! selection model (selection.rs) selects from one text to another in document
//! order, so a drag or Select All takes the values and leaves the labels out.
//!
//! The panel is made again when the selected process changes ([`dynamic`] on its
//! key); a sample changes only the parts that read the sample. State that
//! outlives a panel (the width, the environment of the process, a kill in
//! flight) lives in [`Details`].

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    rc::Rc,
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use gtop_core::AppState;
use gtop_model::{
    analysis::{ProcessAnalysis, ProcessHistory, current_cpu, now_sentence, sample_sentence},
    details_model::{
        KillState, command_is_duplicate, detail_arguments, is_flag_argument, kill_completed,
        path_parts, shell_arguments,
    },
    details_width::{DetailWidth, PanelResize},
    format::{self, timestamp, tracked},
    model::{ProcessKey, bytes, duration, format_cpu_share, logical_cpu_count},
    palette::{CpuScale, Tokens, mix},
};
use nsh_base::{HandleEdge, resize_handle};
use nsh_core::{
    Bounds, Color, Points, Size,
    element::{CanvasView, ElementRef, Text, TextSelectionEvent, scroll},
    prelude::*,
};

use crate::{
    app::AppModel,
    confirm,
    glow::{self, Glow},
    refresh::{IDLE_STATUS, Source},
    theme::{ARCHIVO_DISPLAY, ARCHIVO_LABELS, JETBRAINS_MONO},
    vfd,
};

mod paint;
pub use paint::*;
mod widgets;
use widgets::*;
mod panel;
use panel::*;
mod sections;
use sections::*;
#[cfg(test)]
mod tests;

/// Bars of the CPU history, 1.5 s each: the last 90 s.
pub const BAR_COUNT: usize = 60;
/// Height of the CPU history, in points.
pub const BAR_HEIGHT: f32 = 64.0;
/// Height of the history of the process in the analysis, in points.
const ANALYSIS_HEIGHT: f32 = 40.0;
/// Height of each disk history in the analysis, in points.
const DISK_HEIGHT: f32 = 24.0;
/// Width of the grab band on the panel's left edge, in points.
const EDGE_WIDTH: f32 = 7.0;
/// The load shown for a bar above 400 percent.
const HOT_CPU: f32 = 400.0;
/// The most height the environment section takes, in points.
const ENVIRONMENT_HEIGHT: f32 = 240.0;
/// What the fixture source answers when the environment is asked for.
pub const FIXTURE_ENVIRONMENT: [&str; 3] =
    ["PATH=/usr/bin:/bin", "HOME=/Users/fixture", "TERM=xterm"];

/// What the system source answers before the refresh loop has made its state.
const NOT_READY: &str = "The system source is not ready yet";

/// How many times a confirmed kill polls its process every 50 ms while the sampler
/// is paused; after that, once a second.
const FAST_POLLS: u32 = 30;

/// Where the panel's kill and environment requests go.
#[derive(Clone)]
pub enum ProcessControl {
    /// The machine, through `gtop_core::AppState`.
    System,
    /// A recorder for headless tests: a kill is written down and nothing else
    /// happens, the environment is [`FIXTURE_ENVIRONMENT`].
    Fixture(Arc<Mutex<Vec<ProcessKey>>>),
}

/// How long a process the fixture source kills next stays in the list: none by
/// default; a test sets it to follow a slow exit. A kill takes the value it finds.
pub fn fixture_exit_delay() -> &'static Mutex<Duration> {
    static DELAY: OnceLock<Mutex<Duration>> = OnceLock::new();
    DELAY.get_or_init(Mutex::default)
}

/// The fixture's kills: when each was recorded, and how long its process stays.
fn fixture_killed() -> &'static Mutex<HashMap<ProcessKey, (Instant, Duration)>> {
    static KILLED: OnceLock<Mutex<HashMap<ProcessKey, (Instant, Duration)>>> = OnceLock::new();
    KILLED.get_or_init(Mutex::default)
}

/// How many times the fixture was asked whether a killed process is gone.
pub fn fixture_stop_polls() -> &'static AtomicUsize {
    static POLLS: AtomicUsize = AtomicUsize::new(0);
    &POLLS
}

/// Whether the fixture's process `key` was killed and has left by now: a test
/// source leaves it out of its snapshots then.
pub fn fixture_exited(key: ProcessKey) -> bool {
    fixture_killed()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .is_some_and(|(at, delay)| at.elapsed() >= *delay)
}

/// Forgets every kill the fixture recorded, its delay and its poll count.
pub fn fixture_reset() {
    fixture_kills()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    fixture_killed()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    *fixture_exit_delay()
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Duration::ZERO;
    fixture_stop_polls().store(0, Ordering::SeqCst);
}

/// The kills the fixture source recorded in this process.
pub fn fixture_kills() -> Arc<Mutex<Vec<ProcessKey>>> {
    static KILLS: OnceLock<Arc<Mutex<Vec<ProcessKey>>>> = OnceLock::new();
    KILLS.get_or_init(Arc::default).clone()
}

impl ProcessControl {
    /// The control that goes with `source`.
    pub fn for_source(source: Source) -> Self {
        match source {
            Source::System => Self::System,
            Source::Fixture { .. } => Self::Fixture(fixture_kills()),
        }
    }

    /// Kills the process when it is still the one with `key`. Blocks. `core` is
    /// the model's machine state, the one the refresh loop samples with.
    fn kill(&self, core: &OnceLock<AppState>, key: ProcessKey) -> Result<bool, String> {
        match self {
            Self::System => core
                .get()
                .ok_or_else(|| NOT_READY.to_owned())?
                .kill_process_if_matches(key.pid, key.start_time),
            Self::Fixture(kills) => {
                kills
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(key);
                let delay = *fixture_exit_delay()
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                fixture_killed()
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(key, (Instant::now(), delay));
                Ok(true)
            }
        }
    }

    /// Whether the process with `key` is gone after a kill (the GPUI app's
    /// `process_stopped` poll). The fixture's process goes the `fixture_exit_delay` of
    /// its kill after it.
    fn stopped(&self, core: &OnceLock<AppState>, key: ProcessKey) -> bool {
        match self {
            Self::System => core.get().is_none_or(|core| {
                core.process_stopped(key.pid, key.start_time)
                    .unwrap_or(true)
            }),
            Self::Fixture(_) => {
                fixture_stop_polls().fetch_add(1, Ordering::SeqCst);
                fixture_killed()
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(&key)
                    .is_none_or(|(at, delay)| at.elapsed() >= *delay)
            }
        }
    }

    /// The environment of the process with `key`. Blocks.
    fn environment(
        &self,
        core: &OnceLock<AppState>,
        key: ProcessKey,
    ) -> Result<Vec<String>, String> {
        match self {
            Self::System => core
                .get()
                .ok_or_else(|| NOT_READY.to_owned())?
                .process_environ_if_matches(key.pid, key.start_time),
            Self::Fixture(_) => Ok(FIXTURE_ENVIRONMENT.map(str::to_owned).to_vec()),
        }
    }
}

/// The process on screen: the newest sample's row, or the last row that had it.
#[derive(Clone)]
struct Known {
    key: ProcessKey,
    process: gtop_core::ProcessInfo,
    /// Unix time of the sample the row is from.
    seen_at: u64,
}

/// The environment of the process.
#[derive(Clone, PartialEq)]
enum Environment {
    Unrequested,
    Loading,
    Loaded(Vec<String>),
    Failed(String),
}

/// The state of the details panel. Cloning copies handles.
#[derive(Clone)]
pub struct Details {
    model: AppModel,
    control: ProcessControl,
    known: Signal<Option<Known>>,
    key: Memo<Option<ProcessKey>>,
    exited: Memo<bool>,
    /// Whether the panel is on screen: a process is selected and the palette
    /// panel is not open.
    pub shown: Memo<bool>,
    /// The panel's width before the window's cap.
    pub width: Signal<DetailWidth>,
    resize: Rc<RefCell<PanelResize>>,
    /// The history read error the status shows, until a read succeeds.
    history_error: Rc<RefCell<Option<String>>>,
    analysis: Signal<Option<ProcessAnalysis>>,
    environment: Signal<Environment>,
    environment_open: Signal<bool>,
    kill: Signal<KillState>,
    pending_kill: Signal<Option<ProcessKey>>,
    /// A process the key map asked to kill: asked once the panel shows it.
    ask: Signal<Option<ProcessKey>>,
    /// The question opened from a button: its strip takes the keyboard focus, so
    /// a text field that had it cannot take Enter or Y.
    focus_confirm: Rc<Cell<bool>>,
    /// What a copy of the selection gives; empty when nothing is selected.
    pub selection: Signal<String>,
    body: ElementRef,
}

thread_local! {
    /// The panel of the last `Details` made on this thread, for the key map (S11).
    static CURRENT: RefCell<Option<Details>> = const { RefCell::new(None) };
}

/// Loads or toggles the environment, as the button does. Does nothing before
/// a panel is made.
pub fn toggle_environment() {
    if let Some(details) = CURRENT.with(|c| c.borrow().clone()) {
        details.toggle_environment();
    }
}

/// Asks to kill the shown process (the confirmation strip follows), as the
/// button does. Does nothing before a panel is made.
pub fn request_kill() {
    if let Some(details) = CURRENT.with(|c| c.borrow().clone()) {
        details.request_kill();
    }
}

impl Details {
    /// Makes the state and the effects that keep it: call it where a component
    /// is built (they belong to the current owner).
    pub fn new(model: &AppModel, control: ProcessControl) -> Self {
        let known = signal_with(None, SignalEquals::Never);
        let key = computed(move || known.with(|k: &Option<Known>| k.as_ref().map(|k| k.key)));
        let snapshot = model.snapshot;
        let exited = computed(move || {
            let Some(key) = key.get() else { return false };
            snapshot.with(|snapshot| {
                !snapshot.as_ref().is_some_and(|snapshot| {
                    snapshot
                        .processes
                        .iter()
                        .any(|p| ProcessKey::from(p) == key)
                })
            })
        });
        let palette_open = model.palette_open;
        let shown = computed(move || key.get().is_some() && !palette_open.get());
        let width = signal(model.settings.with_untracked(|s| s.detail_width));
        let details = Self {
            model: model.clone(),
            control,
            known,
            key,
            exited,
            shown,
            width,
            resize: Rc::default(),
            history_error: Rc::default(),
            analysis: signal_with(None, SignalEquals::Never),
            environment: signal(Environment::Unrequested),
            environment_open: signal(false),
            kill: signal(KillState::Ready),
            pending_kill: signal(None),
            ask: signal(None),
            focus_confirm: Rc::default(),
            selection: signal(String::new()),
            body: element_ref(),
        };
        details.follow_the_process();
        details.follow_the_key();
        details.follow_the_kill();
        CURRENT.with(|c| *c.borrow_mut() = Some(details.clone()));
        details
    }

    /// Keeps `known` on the selected process: its row in each sample, and
    /// the last row once the process leaves the list. A selection no sample
    /// has shown shows no panel.
    fn follow_the_process(&self) {
        let (selected, snapshot, known) = (self.model.selected, self.model.snapshot, self.known);
        effect(move || {
            let (selected, snapshot) = (selected.get(), snapshot.get());
            let next = selected.and_then(|key| {
                let found = snapshot.as_ref().and_then(|snapshot| {
                    snapshot
                        .processes
                        .iter()
                        .find(|p| ProcessKey::from(*p) == key)
                        .map(|p| Known {
                            key,
                            process: p.clone(),
                            seen_at: snapshot.process_observed_at,
                        })
                });
                found.or_else(|| known.get_untracked().filter(|k| k.key == key))
            });
            known.set(next);
        });
    }

    /// A new process starts with nothing loaded; the analysis is read again
    /// with the first sample of each minute (the GPUI app's rule).
    fn follow_the_key(&self) {
        let details = self.clone();
        let (previous, minute) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(None)));
        effect(move || {
            let (key, _tick) = (details.key.get(), details.model.ticks.get());
            if previous.get() != Some(key) {
                previous.set(Some(key));
                minute.set(None);
                batch(|| {
                    details.analysis.set(None);
                    details.environment.set(Environment::Unrequested);
                    details.environment_open.set(false);
                    details.kill.set(KillState::Ready);
                });
            }
            let Some(key) = key else { return };
            if details.ask.get_untracked() == Some(key) {
                details.ask.set(None);
                untracked(|| details.request_kill());
            }
            let now = format::now() as u64 / 60;
            if minute.get() == Some(now) {
                return;
            }
            minute.set(Some(now));
            let (name, command) = details
                .known
                .with_untracked(|k| {
                    k.as_ref()
                        .map(|k| (k.process.name.clone(), k.process.command.clone()))
                })
                .unwrap_or_default();
            let (history, analysis, status) = (
                details.model.history.clone(),
                details.analysis,
                details.model.status,
            );
            let current = details.key;
            let rewind = minute.clone();
            let history_error = details.history_error.clone();
            spawn(async move {
                let read = blocking(move || {
                    history
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .analyze_process(&name, &command, now)
                })
                .await;
                if current.get_untracked() != Some(key) {
                    return;
                }
                match read {
                    Ok(Ok(read)) => {
                        analysis.set(Some(read));
                        clear_history_error(&status, &history_error);
                    }
                    Ok(Err(error)) => {
                        rewind.set(None);
                        let message = format!("History could not be read: {error}");
                        *history_error.borrow_mut() = Some(message.clone());
                        status.set(message);
                    }
                    Err(_) => rewind.set(None),
                }
            });
        });
    }

    /// The X key: selects `key` and asks to kill it. The panel's state follows the
    /// selection by effects, so a new selection asks once the panel has reset
    /// itself for it (`follow_the_key`); the process the panel shows asks at once.
    pub fn select_and_ask_to_kill(&self, key: ProcessKey) {
        if self.key.get_untracked() == Some(key) {
            self.request_kill();
            return;
        }
        batch(|| {
            self.model.selected.set(Some(key));
            self.ask.set(Some(key));
        });
    }

    /// A kill that was sent is done when the next sample no longer lists the
    /// process (or lists it as a zombie).
    fn follow_the_kill(&self) {
        // A process that exits while its confirmation shows drops the confirmation.
        let (exited, kill) = (self.exited, self.kill);
        effect(move || {
            if exited.get() && kill.get_untracked() == KillState::Confirming {
                kill.set(KillState::Ready);
            }
        });
        let (snapshot, pending, status) =
            (self.model.snapshot, self.pending_kill, self.model.status);
        effect(move || {
            let Some(key) = pending.get() else { return };
            let done = snapshot.with(|snapshot| {
                snapshot
                    .as_ref()
                    .is_some_and(|snapshot| kill_completed(key, &snapshot.processes))
            });
            if done {
                pending.set(None);
                status.set(format!("PID {} stopped.", key.pid));
            }
        });
    }

    /// The width the panel has in this window: the saved one, kept 820 points
    /// short of the window's width.
    pub fn effective_width(&self) -> f32 {
        self.width.get().for_window(window().width.0).pixels()
    }

    /// The pointer went down on the left edge: a drag starts from the width the
    /// panel has now.
    fn grab_edge(&self) {
        let current = DetailWidth::new(self.effective_width());
        self.resize.borrow_mut().begin(false, 0.0, current);
    }

    /// A double press of the edge gives the width back its default, and saves it.
    fn reset_edge(&self) {
        let current = DetailWidth::new(self.effective_width());
        if let Some(width) = self.resize.borrow_mut().begin(true, 0.0, current) {
            self.width.set(width);
            self.save_width();
        }
    }

    /// The pointer moved `offset` points from where it grabbed the edge: left
    /// widens the panel.
    fn drag_edge(&self, offset: f32) {
        let width = self.resize.borrow().width_at(offset);
        if let Some(width) = width {
            self.width.set(width.for_window(window().width.0));
        }
    }

    fn release_edge(&self) {
        if self.resize.borrow_mut().finish() {
            self.save_width();
        }
    }

    /// Writes the width into the settings when it differs from the saved one.
    fn save_width(&self) {
        let width = self.width.get_untracked();
        if self.model.settings.with_untracked(|s| s.detail_width) != width {
            self.model.edit_settings(move |s| s.detail_width = width);
        }
    }

    /// Closes the panel: nothing is selected any more.
    pub fn close(&self) {
        self.model.selected.set(None);
    }

    /// Loads the environment of the process, or shows and hides it once loaded.
    pub fn toggle_environment(&self) {
        let Some(key) = self.key.get_untracked() else {
            return;
        };
        if self.exited.get_untracked() {
            return;
        }
        if matches!(
            self.environment.get_untracked(),
            Environment::Loaded(_) | Environment::Loading
        ) {
            let open = !self.environment_open.get_untracked();
            self.environment_open.set(open);
            if open {
                self.body.scroll_to_end(false);
            }
            return;
        }
        batch(|| {
            self.environment_open.set(true);
            self.environment.set(Environment::Loading);
        });
        self.body.scroll_to_end(false);
        let details = self.clone();
        spawn(async move {
            let (control, core) = (details.control.clone(), details.model.core.clone());
            let read = blocking(move || control.environment(&core, key)).await;
            if details.key.get_untracked() != Some(key) {
                return;
            }
            details.environment.set(match read {
                Ok(Ok(values)) => Environment::Loaded(values),
                Ok(Err(error)) => Environment::Failed(error),
                Err(error) => Environment::Failed(error.to_string()),
            });
            details.body.scroll_to_end(false);
        });
    }

    /// Asks for the confirmation of a kill: the strip under the table shows
    /// ([`Self::kill_confirmation`]) until Kill sends the signal or Keep drops it.
    pub fn request_kill(&self) {
        if self.known.get_untracked().is_none()
            || self.exited.get_untracked()
            || self.kill.get_untracked() != KillState::Ready
        {
            return;
        }
        self.kill.set(KillState::Confirming);
    }

    /// The Kill button: asks as the X key does, and the strip that opens takes the
    /// keyboard focus.
    pub fn request_kill_by_press(&self) {
        self.request_kill();
        self.focus_confirm.set(self.confirming_kill());
    }

    /// [`Self::confirming_kill`], subscribing the running computation.
    pub fn confirming_kill_tracked(&self) -> bool {
        self.kill.get() == KillState::Confirming
    }

    /// Whether a kill waits for its answer (the key map then owns Y, N, Enter
    /// and Escape).
    pub fn confirming_kill(&self) -> bool {
        self.kill.get_untracked() == KillState::Confirming
    }

    /// Kill · Y: sends the signal of the confirmation on screen.
    pub fn confirm_kill(&self) {
        if let Some(key) = self.key.get_untracked() {
            self.send_kill(key);
        }
    }

    /// Keep · N: drops the confirmation on screen and kills nothing.
    pub fn keep_process(&self) {
        if self.confirming_kill() {
            self.kill.set(KillState::Ready);
        }
    }

    /// The strip that asks to confirm the kill, in the place of the key hints; `None`
    /// while no kill waits. Reading it subscribes to the kill's state.
    pub fn kill_confirmation(&self) -> Option<View> {
        if self.kill.get() != KillState::Confirming {
            return None;
        }
        let known = self.known.get_untracked()?;
        let tokens = self.model.tokens;
        let message = format!(
            "Kill {} · PID {} · started {}?",
            known.process.name,
            known.key.pid,
            timestamp(known.key.start_time, "%Y-%m-%d %H:%M:%S")
        );
        let (kill, keep) = (self.clone(), self.clone());
        let (answer, take_focus) = (element_ref(), Cell::new(self.focus_confirm.take()));
        Some(
            confirm::strip("kill-confirmation", message, tokens)
                .child(
                    confirm::answer("confirm-kill", "Kill · Y", true, tokens, move || {
                        kill.confirm_kill()
                    })
                    .element_ref(&answer)
                    .on_layout(move |_: &Bounds<Points>| {
                        if take_focus.replace(false) {
                            answer.focus();
                        }
                    }),
                )
                .child(confirm::answer(
                    "cancel-kill",
                    "Keep · N",
                    false,
                    tokens,
                    move || keep.keep_process(),
                )),
        )
    }

    /// Sends the signal of a confirmed kill, off the UI thread, and says what happened.
    fn send_kill(&self, key: ProcessKey) {
        if self.key.get_untracked() != Some(key)
            || self.kill.get_untracked() != KillState::Confirming
            || self.exited.get_untracked()
        {
            return;
        }
        self.kill.set(KillState::Sending);
        let details = self.clone();
        // The strip's buttons are rebuilt by the Sending state this sets, and a task
        // belongs to the owner that spawns it: spawn under the app's owner.
        Owner::detached().run(|| {
            spawn(async move {
                let (control, core) = (details.control.clone(), details.model.core.clone());
                let (waiter, waiter_core) = (control.clone(), core.clone());
                let result = blocking(move || control.kill(&core, key)).await;
                let result = result.map_err(|error| error.to_string()).and_then(|r| r);
                let sent = matches!(result, Ok(true));
                details.model.status.set(match result {
                    Ok(true) => {
                        details.pending_kill.set(Some(key));
                        format!("Kill signal sent to PID {}. Waiting for refresh.", key.pid)
                    }
                    Ok(false) => format!(
                        "Could not kill PID {}. It exited, changed, or permission was denied.",
                        key.pid
                    ),
                    Err(error) => format!("Kill failed: {error}"),
                });
                if details.key.get_untracked() == Some(key) {
                    details.kill.set(KillState::Ready);
                }
                if sent && details.model.paused.get_untracked() {
                    // A paused sampler takes no sample of its own: the strip would
                    // wait for a refresh for good. As GPUI polls the process, follow
                    // its exit for as long as it takes, then take one sample. The task
                    // follows only its own `key`: a later kill, which holds
                    // `pending_kill` after it, has a task of its own.
                    let mut tries = 0_u32;
                    loop {
                        let (waiter, waiter_core) = (waiter.clone(), waiter_core.clone());
                        // A failed task says nothing about the process: stop.
                        let Ok(gone) = blocking(move || waiter.stopped(&waiter_core, key)).await
                        else {
                            break;
                        };
                        if gone {
                            let shown = details.model.snapshot.with_untracked(|snapshot| {
                                snapshot.as_ref().is_none_or(|snapshot| {
                                    !kill_completed(key, &snapshot.processes)
                                })
                            });
                            if shown {
                                details.model.refresh_now();
                            } else if details.pending_kill.get_untracked() == Some(key) {
                                // A sample already showed it leave.
                                details.pending_kill.set(None);
                            }
                            break;
                        }
                        tries += 1;
                        let wait = if tries < FAST_POLLS { 50 } else { 1000 };
                        timer(Duration::from_millis(wait)).await;
                    }
                } else {
                    details.model.wake();
                }
            })
        });
    }

    /// The panel, or nothing while no process is shown.
    pub fn view(&self) -> AnyElement {
        let (details, key, shown) = (self.clone(), self.key, self.shown);
        dynamic(move || {
            if !shown.get() {
                return Vec::new();
            }
            key.get().map(|_| vec![panel(&details)]).unwrap_or_default()
        })
    }
}

/// Clears the status once a history read succeeds, when the status still shows
/// the error that read set (the GPUI app's `HistoryReadErrors`).
fn clear_history_error(status: &Signal<String>, owned: &RefCell<Option<String>>) {
    let Some(message) = owned.borrow_mut().take() else {
        return;
    };
    if status.with_untracked(|shown| *shown == message) {
        status.set(IDLE_STATUS.to_owned());
    }
}

// --- Pure helpers ------------------------------------------------------------

/// The bars of a process's trace: bar `i` shows the newest point within 1.5 s
/// after and 3 s before its slot, the slots ending at `now`.
pub fn trace_bars(trace: Option<&VecDeque<(f64, f32)>>, now: f64) -> [Option<f32>; BAR_COUNT] {
    std::array::from_fn(|i| {
        let at = now - 90.0 + i as f64 * 1.5;
        trace.and_then(|trace| {
            trace
                .iter()
                .rev()
                .find(|(time, _)| *time <= at + 1.5 && *time > at - 3.0)
                .map(|(_, value)| *value)
        })
    })
}

/// The height of a bar: its share of `top` of `full`, at least 1 point.
pub fn bar_height(value: Option<f32>, top: f32, full: f32) -> f32 {
    value.map_or(1.0, |v| (v / top.max(1.0) * full).clamp(1.0, full))
}

/// One column of a small history chart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    pub height: f32,
    pub hot: bool,
}

/// The CPU columns of the analysis: `None` is a minute the history has not recorded.
pub fn cpu_columns(values: &[Option<f32>], cores: usize, full: f32) -> Vec<Option<Column>> {
    values
        .iter()
        .map(|v| {
            v.map(|v| Column {
                height: (v / (cores.max(1) as f32 * 50.0) * full).clamp(2.0, full),
                hot: v > HOT_CPU,
            })
        })
        .collect()
}

/// The disk columns of the analysis, scaled to the largest value (at least 1).
pub fn disk_columns(values: &[Option<f64>], full: f32) -> Vec<Option<Column>> {
    let max = values.iter().flatten().copied().fold(1.0, f64::max);
    values
        .iter()
        .map(|v| {
            v.map(|v| Column {
                height: ((v / max * f64::from(full)) as f32).clamp(1.0, full),
                hot: false,
            })
        })
        .collect()
}

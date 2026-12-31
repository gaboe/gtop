//! The refresh loop of the app: when a sample is due, how it is taken, and
//! what each tick feeds (history, now.json, the process traces, the perf
//! recorder). The rules come from `gtop_model::refresh`.

use std::{
    cell::Cell,
    collections::{HashMap, VecDeque},
    future::Future,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use futures::{FutureExt, StreamExt, channel::mpsc};
use gtop_core::{AppState, Snapshot};
use gtop_model::{
    format,
    history::{self, History},
    model::ProcessKey,
    now_json,
    palette::{self, Settings},
    perf,
    refresh::{
        record_sample, refresh_stopped, sampled_metrics, should_sample, take_forced_refresh,
        update_process_status,
    },
};
use nsh_core::prelude::*;
use nsh_core::{element::desktop::on_app_quit, platform::Lifecycle};

use crate::app::AppModel;

mod perf_row;
use perf_row::{WindowMeter, perf_writer, window_state};

/// The default sample interval, the same as the GPUI app's.
pub const DEFAULT_INTERVAL: Duration = Duration::from_secs(3);
/// How often the port table is collected for the process search.
const PORTS_INTERVAL: Duration = Duration::from_secs(10);
/// The status line a fresh app and a healthy refresh show.
pub const IDLE_STATUS: &str = "Select a process for details";
/// The status line until the first sample arrives.
pub const STARTING_STATUS: &str = "Reading system information…";

/// Where a sample comes from.
#[derive(Clone, Copy)]
pub enum Source {
    /// The machine, through `gtop_core::AppState`.
    System,
    /// A fixed snapshot for headless tests. It never reaches the machine and
    /// never kills a process.
    Fixture { snapshot: fn() -> Snapshot },
}

/// When the fonts were answered, and the family names or the first refusal.
pub type FontsAnswer = (Instant, Result<Vec<String>, String>);

/// What a test reads back from a running app, and what the app logs for the
/// measurement: ticks taken, the fonts' answers and the first layout.
#[derive(Default)]
pub struct Probe {
    /// Samples the loop has taken and published.
    pub ticks: AtomicU64,
    /// When the five fonts were answered, and their family names.
    pub fonts: Mutex<Option<FontsAnswer>>,
    /// When the root view was laid out first, and its content size in points.
    pub first_layout: Mutex<Option<(Instant, (f32, f32))>>,
    /// What the next perf row is written from.
    pub counters: Arc<perf::PerfCounters>,
    /// How many times the port table was collected.
    pub port_reads: AtomicU64,
    /// Samples the hidden app has kept back.
    pub held: AtomicU64,
    /// The port table a test gives the fixture source; the machine is not asked.
    pub fixture_ports: Mutex<HashMap<u32, Vec<u16>>>,
}

/// Everything the app is told when it starts.
#[derive(Clone)]
pub struct AppConfig {
    pub source: Source,
    /// The folder of history.sqlite, now.json, perf.sqlite and palette.json.
    pub support_dir: PathBuf,
    pub interval: Duration,
    pub probe: Arc<Probe>,
}

impl AppConfig {
    /// The installed app: the machine as the source, the user's own folder.
    pub fn system() -> Self {
        Self {
            source: Source::System,
            support_dir: default_support_dir(),
            interval: DEFAULT_INTERVAL,
            probe: Arc::default(),
        }
    }
}

/// The support folder of this run: see [`support_dir_for`].
pub fn default_support_dir() -> PathBuf {
    support_dir_for(std::env::current_exe().ok().as_deref())
}

/// The installed app (a binary in `<name>.app/Contents/MacOS`) keeps its data in
/// `~/Library/Application Support/gtop`, the folder the GPUI app used, so the
/// history goes on. Any other run (a dev build, `nsh-compare`) uses
/// `~/Library/Application Support/gtop-nsh`.
///
/// On Linux the folders are in `~/.local/share`, and the installed app is a
/// binary named `gtop`.
pub fn support_dir_for(exe: Option<&Path>) -> PathBuf {
    let installed = if cfg!(target_os = "macos") {
        exe.and_then(Path::parent)
            .filter(|dir| dir.ends_with("Contents/MacOS"))
            .and_then(|dir| dir.parent()?.parent())
            .is_some_and(|bundle| bundle.extension().is_some_and(|ext| ext == "app"))
    } else {
        exe.and_then(Path::file_name)
            .is_some_and(|name| name == "gtop")
    };
    let app = if installed { "gtop" } else { "gtop-nsh" };
    let marker = history::support_path_in(app, "x");
    marker.parent().map(Path::to_path_buf).unwrap_or_default()
}

/// What a tick keeps of each process: when and how busy, the last 90 s.
pub type Traces = HashMap<ProcessKey, VecDeque<(f64, f32)>>;

/// Wakes the loop and asks it for a forced sample.
#[derive(Clone)]
pub struct Control {
    wake: std::rc::Rc<std::cell::RefCell<mpsc::Sender<()>>>,
    forced: Arc<AtomicBool>,
}

impl Control {
    pub fn new() -> (Self, mpsc::Receiver<()>) {
        let (wake, events) = mpsc::channel(1);
        let control = Self {
            wake: std::rc::Rc::new(std::cell::RefCell::new(wake)),
            forced: Arc::new(AtomicBool::new(false)),
        };
        (control, events)
    }

    /// Wakes the loop: it reads the pause and the interval again.
    pub fn wake(&self) {
        let _ = self.wake.borrow_mut().try_send(());
    }

    /// Closes the wake channel: the loop ends after the sample it is taking.
    fn stop(&self) {
        self.wake.borrow_mut().close_channel();
    }

    /// Takes a sample now, also while paused.
    pub fn refresh_now(&self) {
        self.forced.store(true, Ordering::Release);
        self.wake();
    }
}

/// The ports of every process, collected on the side and read by each sample.
#[derive(Clone)]
struct Ports {
    cache: Arc<Mutex<HashMap<u32, Vec<u16>>>>,
    collecting: Arc<Mutex<()>>,
    /// The window came back and no sample has read the ports since: the cache
    /// may be from before it left.
    stale: Arc<AtomicBool>,
    source: Source,
    probe: Arc<Probe>,
}

impl Ports {
    fn new(config: &AppConfig) -> Self {
        Self {
            cache: Arc::default(),
            collecting: Arc::default(),
            stale: Arc::default(),
            source: config.source,
            probe: config.probe.clone(),
        }
    }

    /// Reads the port table into the cache.
    fn collect(&self) {
        let _guard = locked(&self.collecting);
        let table = match self.source {
            Source::System => gtop_core::monitoring::collect_ports_by_pid(),
            Source::Fixture { .. } => locked(&self.probe.fixture_ports).clone(),
        };
        *locked(&self.cache) = table;
        self.probe.port_reads.fetch_add(1, Ordering::Release);
    }
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Starts every task of the app's data side. They end with the current owner.
pub fn start(config: &AppConfig, model: &AppModel, events: mpsc::Receiver<()>) {
    let counters = config.probe.counters.clone();
    let ports = Ports::new(config);
    let meter = Arc::new(Mutex::new(WindowMeter::new(counters.clone())));
    spawn(perf_writer(
        config.support_dir.join("perf.sqlite"),
        counters.clone(),
        meter.clone(),
    ));
    spawn(collect_ports(model.paused, ports.clone()));
    spawn(sample_loop(
        config.clone(),
        model.clone(),
        events,
        ports.clone(),
        counters,
    ));
    // Quitting stops the loop and saves the history itself: a sample that is
    // still being collected must not decide whether the last minute is kept.
    let (control, history) = (model.control.clone(), model.history.clone());
    on_app_quit(move || {
        control.stop();
        let history = history.clone();
        async move {
            let saved = blocking(move || locked(&history).persist(format::now() as u64)).await;
            if let Ok(Err(error)) = saved {
                eprintln!("History could not be saved at shutdown: {error}");
            }
        }
    });
    let shown = model.clone();
    let probe = config.probe.clone();
    let (control, paused) = (model.control.clone(), model.paused);
    let was_hidden = Cell::new(false);
    effect(move || {
        let state = lifecycle();
        locked(&meter).switch(window_state(state));
        let hidden = state == Lifecycle::Background;
        let returned = was_hidden.replace(hidden) && !hidden;
        if !hidden {
            show_held(&shown, &probe);
        }
        if returned {
            // The ports are not collected in the background: the loop takes the
            // next sample now and reads them on its blocking thread.
            ports.stale.store(true, Ordering::Release);
            if !paused.get_untracked() {
                control.wake();
            }
        }
    });
}

/// The machine's state, being read since before the window was made.
static EARLY: Mutex<Option<JoinHandle<AppState>>> = Mutex::new(None);

/// Starts to read the machine's state on a thread. `main` calls it before it makes the
/// window, so that the first process list is there with the window.
pub fn read_system_early() {
    *locked(&EARLY) = Some(std::thread::spawn(AppState::new));
}

/// The state [`read_system_early`] reads, or a new one.
fn system_state() -> AppState {
    let early = locked(&EARLY).take();
    early
        .and_then(|thread| thread.join().ok())
        .unwrap_or_default()
}

/// A snapshot as it was read.
struct Taken {
    snapshot: Result<Arc<Snapshot>, String>,
    sampled_at: Instant,
    /// How long taking the snapshot lasted.
    sample_time: Duration,
}

/// A sample, and what recording it into the history said.
struct Sampled {
    snapshot: Result<Arc<Snapshot>, String>,
    sampled_at: Instant,
    /// How long taking the snapshot lasted.
    sample_time: Duration,
    history_save: Option<Result<(), String>>,
    minute: Option<u64>,
}

async fn sample_loop(
    config: AppConfig,
    model: AppModel,
    mut events: mpsc::Receiver<()>,
    ports: Ports,
    counters: Arc<perf::PerfCounters>,
) {
    let source = config.source;
    if matches!(source, Source::System) {
        match blocking(system_state).await {
            Ok(state) => drop(model.core.set(state)),
            Err(error) => {
                model
                    .status
                    .set(format!("System information could not be read: {error}"));
                return;
            }
        }
    }
    // The first process list shows before the history opens. Its tick follows once the
    // history holds it, because the history views read the store with each tick.
    let mut first = {
        let (core, ports, counters) = (model.core.clone(), ports.clone(), counters.clone());
        blocking(move || read_snapshot(source, &core, &ports, &counters, false, false))
            .await
            .ok()
    };
    if let Some(Ok(snapshot)) = first.as_ref().map(|taken| &taken.snapshot)
        && !in_background()
    {
        model.snapshot.set(Some(snapshot.clone()));
    }
    let history = model.history.clone();
    let (history_path, legacy_path) = (
        config.support_dir.join("history.sqlite"),
        config.support_dir.join("history.json"),
    );
    let opened = {
        let history = history.clone();
        blocking(move || {
            let opened = History::open(&history_path, &legacy_path, format::now() as u64)
                .map_err(|error| error.to_string())?;
            *locked(&history) = opened;
            Ok::<(), String>(())
        })
        .await
    };
    if let Ok(Err(error)) = opened {
        model
            .status
            .set(format!("History could not be opened: {error}"));
    }
    let now_json = match now_json::Writer::start(config.support_dir.clone()) {
        Ok(writer) => Some(writer),
        Err(error) => {
            eprintln!("Current metrics writer could not start: {error}");
            None
        }
    };
    let mut cached_minute = None;
    loop {
        // The first sample was read before the history opened: a wake that came
        // since then asks for the sample after it, so it stays queued.
        if first.is_none() && refresh_stopped(&mut events) {
            break;
        }
        let forced = take_forced_refresh(&model.control.forced);
        let paused = model.paused.get_untracked();
        let interval = model.interval.get_untracked();
        counters.set_refresh_interval(interval.as_secs());
        if paused {
            locked(&history).suspend();
        }
        if !should_sample(paused, forced) {
            // It would be old when the samples go on.
            first = None;
            if events.next().await.is_none() {
                break;
            }
            continue;
        }
        let taken = first.take().filter(|_| !forced);
        // Nothing reads the ports in the background, a forced sample included.
        let ports_wanted = taken.is_none()
            && !in_background()
            && (ports.stale.swap(false, Ordering::AcqRel)
                || forced
                || model.needs_ports.get_untracked());
        let job = Job {
            source,
            core: model.core.clone(),
            ports: ports.clone(),
            history: history.clone(),
            counters: counters.clone(),
            forced,
            ports_wanted,
            paused,
            interval,
            cached_minute,
            taken,
        };
        let sampled = match blocking(move || take_sample(job)).await {
            Ok(sampled) => sampled,
            // The sample panicked: say so and take the next one. At quit the closed
            // wake channel ends the loop.
            Err(error) => {
                model.status.set(format!("Refresh failed: {error}"));
                if wait(interval, &mut events).await {
                    break;
                }
                continue;
            }
        };
        cached_minute = sampled.minute.or(cached_minute);
        let visible = !in_background();
        publish(
            &model,
            &config,
            now_json.as_ref(),
            sampled,
            forced,
            interval,
            visible,
        );
        if wait(interval, &mut events).await {
            break;
        }
    }
}

/// Whether the window is hidden or the screen locked, without subscribing to it.
fn in_background() -> bool {
    untracked(|| lifecycle() == Lifecycle::Background)
}

/// Waits for the next tick or a wake. True when the wake channel closed.
async fn wait(interval: Duration, events: &mut mpsc::Receiver<()>) -> bool {
    let timer = timer(interval).fuse();
    let event = events.next().fuse();
    futures::pin_mut!(timer, event);
    futures::select! {
        _ = timer => false,
        event = event => event.is_none(),
    }
}

/// What one sample needs, moved to a blocking thread.
struct Job {
    source: Source,
    core: Arc<OnceLock<AppState>>,
    ports: Ports,
    history: Arc<Mutex<History>>,
    counters: Arc<perf::PerfCounters>,
    forced: bool,
    ports_wanted: bool,
    paused: bool,
    interval: Duration,
    /// The minute the history last persisted.
    cached_minute: Option<u64>,
    /// The snapshot to record when it is already read: the first one.
    taken: Option<Taken>,
}

/// Reads one snapshot from `source`.
fn read_snapshot(
    source: Source,
    core: &OnceLock<AppState>,
    ports: &Ports,
    counters: &perf::PerfCounters,
    forced: bool,
    ports_wanted: bool,
) -> Taken {
    let start = Instant::now();
    if ports_wanted {
        ports.collect();
    }
    let snapshot = match (source, core.get()) {
        (Source::Fixture { snapshot }, _) => Ok(fixture_sample(snapshot(), ports)),
        (Source::System, Some(state)) => {
            let cache = locked(&ports.cache);
            if forced {
                state.snapshot_with_fresh_power_source_times(&cache)
            } else {
                state.snapshot_with_cached_ports(false, &cache)
            }
            .map_err(|error| error.to_string())
        }
        (Source::System, None) => Err("The system source is not ready".into()),
    };
    let sampled_at = Instant::now();
    let sample_time = sampled_at.duration_since(start);
    counters.add_sampler(sample_time);
    Taken {
        snapshot: snapshot.map(Arc::new),
        sampled_at,
        sample_time,
    }
}

/// Gives the fixture's rows the ports the test listed, as the system source
/// gives its rows the ports of the cache.
fn fixture_sample(mut snapshot: Snapshot, ports: &Ports) -> Snapshot {
    let cache = locked(&ports.cache);
    if !cache.is_empty() {
        for row in Arc::make_mut(&mut snapshot.processes) {
            if let Some(found) = cache.get(&row.pid) {
                row.ports = found.clone();
            }
        }
    }
    snapshot
}

fn take_sample(job: Job) -> Sampled {
    let Job {
        source,
        core,
        ports,
        history,
        counters,
        forced,
        ports_wanted,
        paused,
        interval,
        cached_minute,
        taken,
    } = job;
    let history = &*history;
    let Taken {
        snapshot,
        sampled_at,
        sample_time,
    } = taken
        .unwrap_or_else(|| read_snapshot(source, &core, &ports, &counters, forced, ports_wanted));
    let mut history_save = None;
    let mut minute = None;
    if let Ok(snapshot) = &snapshot {
        let update = record_sample(
            &mut locked(history),
            snapshot,
            interval,
            paused,
            cached_minute,
            &counters,
        );
        match update {
            Ok(persisted_minute) => {
                minute = persisted_minute;
                history_save = persisted_minute.map(|_| Ok(()));
            }
            Err(error) => history_save = Some(Err(error.to_string())),
        }
    }
    Sampled {
        snapshot,
        sampled_at,
        sample_time,
        history_save,
        minute,
    }
}

/// A sample the hidden app kept back until it is in front again.
pub(crate) struct Held {
    snapshot: Arc<Snapshot>,
    tick_ms: f64,
    /// Seconds since the sample before it. None for a stale sample, which
    /// leaves the signal as it was.
    sample_seconds: Option<f64>,
}

/// Sets the signals that one sample feeds, in one batch, and counts the tick.
fn show(model: &AppModel, probe: &Probe, held: Held) {
    batch(|| {
        model.tick_ms.set(held.tick_ms);
        if let Some(seconds) = held.sample_seconds {
            model.sample_seconds.set(seconds);
        }
        model.snapshot.set(Some(held.snapshot));
        model.ticks.update(|ticks| *ticks += 1);
    });
    probe.ticks.fetch_add(1, Ordering::Release);
}

/// Shows the sample the hidden app kept back, once.
fn show_held(model: &AppModel, probe: &Probe) {
    let held = model.held.borrow_mut().take();
    if let Some(held) = held {
        show(model, probe, held);
    }
}

/// Hands a finished sample to the UI side: signals, traces, now.json, perf
/// lines. While the app is in the background the sample is held back and no
/// view signal changes.
fn publish(
    model: &AppModel,
    config: &AppConfig,
    now_json: Option<&now_json::Writer>,
    sampled: Sampled,
    forced: bool,
    interval: Duration,
    visible: bool,
) {
    let Sampled {
        snapshot,
        sampled_at,
        sample_time,
        history_save,
        ..
    } = sampled;
    if let Some(save) = history_save {
        model.status.update(|status| match save {
            Err(error) => *status = format!("History could not be saved: {error}"),
            Ok(()) if status.starts_with("History could not be saved") => {
                *status = IDLE_STATUS.into();
            }
            Ok(()) => {}
        });
    }
    match snapshot {
        Ok(snapshot) => {
            model
                .status
                .update(|status| update_process_status(status, &snapshot.process_data));
            if !model.paused.get_untracked() || forced {
                let sample_seconds = observe_sample(model, &snapshot, interval);
                if let Some(writer) = now_json {
                    writer.update(sampled_metrics(&snapshot, interval, sampled_at));
                }
                let (rows, total) = (snapshot.processes.len(), snapshot.processes.len());
                let held = Held {
                    snapshot,
                    tick_ms: sample_time.as_secs_f64() * 1000.0,
                    sample_seconds,
                };
                if visible {
                    // A sample on screen replaces any sample held back before it.
                    *model.held.borrow_mut() = None;
                    show(model, &config.probe, held);
                } else {
                    *model.held.borrow_mut() = Some(held);
                    config.probe.held.fetch_add(1, Ordering::Release);
                }
                if gtop_core::perf_enabled() {
                    eprintln!(
                        "perf ui tick visible={visible} active=true rows={rows} total={total}"
                    );
                }
            }
        }
        Err(error) => model.status.set(format!("Refresh failed: {error}")),
    }
}

/// Keeps the 90 s trace of every process. Returns the seconds since the last
/// sample, or None for a stale sample.
fn observe_sample(model: &AppModel, snapshot: &Snapshot, interval: Duration) -> Option<f64> {
    if matches!(snapshot.process_data, gtop_core::ProcessData::Stale { .. }) {
        return None;
    }
    let now = format::now();
    let last = model.last_sample.replace(Some(now));
    let seconds = last.map_or(interval.as_secs_f64(), |t| (now - t).max(0.001));
    let keys: std::collections::HashSet<_> =
        snapshot.processes.iter().map(ProcessKey::from).collect();
    let mut traces = model.traces.borrow_mut();
    let selected = model.selected.get_untracked();
    // A process that left the list takes its trace and its COMMAND display with it.
    let mut commands = model.commands.borrow_mut();
    traces.retain(|key, _| {
        let keep = keys.contains(key) || Some(*key) == selected;
        if !keep {
            commands.forget(key);
        }
        keep
    });
    drop(commands);
    for process in snapshot.processes.iter() {
        let trace = traces.entry(ProcessKey::from(process)).or_default();
        trace.push_back((now, process.cpu_usage));
        while trace.front().is_some_and(|(t, _)| *t < now - 90.) || trace.len() > 90 {
            trace.pop_front();
        }
    }
    Some(seconds)
}

/// Collects the ports of every process every 10 s while the table is on screen:
/// its Ports column, the port search, the sort and the detail read them.
async fn collect_ports(paused: Signal<bool>, ports: Ports) {
    loop {
        if !paused.get_untracked() && !in_background() {
            let ports = ports.clone();
            let _ = blocking(move || ports.collect()).await;
        }
        timer(PORTS_INTERVAL).await;
    }
}

/// Saves the latest of the settings that arrive, one write for a burst. Calls
/// `save` once per write; an error goes to `failed`.
pub async fn drain_settings<F, Fut>(
    mut events: mpsc::UnboundedReceiver<Settings>,
    mut save: F,
    mut failed: impl FnMut(String),
) where
    F: FnMut(Settings) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    while let Some(settings) = palette::next_settings(&mut events).await {
        if let Err(error) = save(settings).await {
            failed(format!("Settings could not be saved: {error}"));
        }
    }
}

/// Closes the writer's queue and waits until it has written the edits that are
/// still queued. It sends nothing: a quit without an edit writes nothing. The NSH
/// twin of `palette::finish_writer`, for a model that keeps its own sender.
pub async fn finish_settings_writer(
    queue: mpsc::UnboundedSender<Settings>,
    writer: impl Future<Output = ()>,
) {
    queue.close_channel();
    writer.await;
}

/// Starts the writer of palette.json in `dir`. When the app quits, the newest
/// settings are written before it exits.
pub fn start_settings_writer(
    dir: PathBuf,
    events: mpsc::UnboundedReceiver<Settings>,
    model: &AppModel,
) {
    let path = dir.join("palette.json");
    let status = model.status;
    let writer = spawn(drain_settings(
        events,
        move |settings| {
            let path = path.clone();
            async move {
                match blocking(move || settings.save_to(&path)).await {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(error)) => Err(error.to_string()),
                    Err(error) => Err(error.to_string()),
                }
            }
        },
        move |message| status.set(message),
    ));
    let queue = model.settings_writes.clone();
    let mut writer = Some(writer);
    on_app_quit(move || {
        let (queue, writer) = (queue.clone(), writer.take());
        async move {
            if let Some(writer) = writer {
                finish_settings_writer(queue, writer).await;
            }
        }
    });
}

#[cfg(test)]
mod tests;

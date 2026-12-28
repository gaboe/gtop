//! The refresh loop of the app: when a sample is due, how it is taken, and
//! what each tick feeds (history, now.json, the process traces, the perf
//! recorder). The rules come from `gtop_model::refresh`.

use std::{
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
pub fn support_dir_for(exe: Option<&Path>) -> PathBuf {
    let in_bundle = exe
        .and_then(Path::parent)
        .filter(|dir| dir.ends_with("Contents/MacOS"))
        .and_then(|dir| dir.parent()?.parent())
        .is_some_and(|bundle| bundle.extension().is_some_and(|ext| ext == "app"));
    let app = if in_bundle { "gtop" } else { "gtop-nsh" };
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
#[derive(Clone, Default)]
struct Ports {
    cache: Arc<Mutex<HashMap<u32, Vec<u16>>>>,
    collecting: Arc<Mutex<()>>,
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Starts every task of the app's data side. They end with the current owner.
pub fn start(config: &AppConfig, model: &AppModel, events: mpsc::Receiver<()>) {
    let counters = config.probe.counters.clone();
    let ports = Ports::default();
    let meter = Arc::new(Mutex::new(WindowMeter::new(counters.clone())));
    spawn(perf_writer(
        config.support_dir.join("perf.sqlite"),
        counters.clone(),
        meter.clone(),
    ));
    if matches!(config.source, Source::System) {
        spawn(collect_ports(model.paused, ports.clone()));
    }
    spawn(sample_loop(
        config.clone(),
        model.clone(),
        events,
        ports,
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
    effect(move || {
        let state = lifecycle();
        locked(&meter).switch(window_state(state));
        if state != Lifecycle::Background {
            show_held(&shown, &probe);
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
        && untracked(|| lifecycle() != Lifecycle::Background)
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
        if refresh_stopped(&mut events) {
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
        let job = Job {
            source,
            core: model.core.clone(),
            ports: ports.clone(),
            history: history.clone(),
            counters: counters.clone(),
            forced,
            ports_wanted: model.needs_ports.get_untracked(),
            paused,
            interval,
            cached_minute,
            taken: first.take().filter(|_| !forced),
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
        let visible = untracked(|| lifecycle() != Lifecycle::Background);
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
    let snapshot = match (source, core.get()) {
        (Source::Fixture { snapshot }, _) => Ok(snapshot()),
        (Source::System, Some(state)) => if forced || ports_wanted {
            let _guard = locked(&ports.collecting);
            let fresh = gtop_core::monitoring::collect_ports_by_pid();
            *locked(&ports.cache) = fresh.clone();
            if forced {
                state.snapshot_with_fresh_power_source_times(&fresh)
            } else {
                state.snapshot_with_cached_ports(false, &fresh)
            }
        } else {
            state.snapshot_with_cached_ports(false, &locked(&ports.cache))
        }
        .map_err(|error| error.to_string()),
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

/// Collects the ports of every process every 10 s while the app runs.
async fn collect_ports(paused: Signal<bool>, ports: Ports) {
    loop {
        if !paused.get_untracked() {
            let ports = ports.clone();
            let _ = blocking(move || {
                let _guard = locked(&ports.collecting);
                *locked(&ports.cache) = gtop_core::monitoring::collect_ports_by_pid();
            })
            .await;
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
mod tests {
    use super::*;
    use futures::executor::block_on;

    #[test]
    fn a_burst_of_settings_is_one_write_of_the_last_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("palette.json");
        let (sender, receiver) = mpsc::unbounded();
        let mut custom = Settings::default();
        for active in 0..5 {
            custom.active = active;
            sender.unbounded_send(custom.clone()).unwrap();
        }
        drop(sender);
        let writes = std::cell::Cell::new(0);
        block_on(drain_settings(
            receiver,
            |settings| {
                writes.set(writes.get() + 1);
                let saved = settings.save_to(&path).map_err(|error| error.to_string());
                async move { saved }
            },
            |message| panic!("{message}"),
        ));
        assert_eq!(writes.get(), 1);
        assert_eq!(Settings::load_from(&path).active, 4);
    }

    #[test]
    fn quitting_writes_the_queued_settings_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("palette.json");
        let (sender, receiver) = mpsc::unbounded();
        let queued = Settings {
            active: 2,
            ..Settings::default()
        };
        sender.unbounded_send(queued).unwrap();
        let writer = drain_settings(
            receiver,
            |settings| {
                let saved = settings.save_to(&path).map_err(|error| error.to_string());
                async move { saved }
            },
            |message| panic!("{message}"),
        );
        block_on(finish_settings_writer(sender, writer));
        assert_eq!(Settings::load_from(&path).active, 2);
    }

    #[test]
    fn a_failed_write_is_reported_as_a_status() {
        let (sender, receiver) = mpsc::unbounded();
        sender.unbounded_send(Settings::default()).unwrap();
        drop(sender);
        let mut messages = Vec::new();
        block_on(drain_settings(
            receiver,
            |_| async { Err("disk full".to_string()) },
            |message| messages.push(message),
        ));
        assert_eq!(messages, ["Settings could not be saved: disk full"]);
    }

    fn fixture_job(history: Arc<Mutex<History>>, cached_minute: Option<u64>) -> Job {
        Job {
            source: Source::Fixture {
                snapshot: gtop_model::test_data::snapshot,
            },
            core: Arc::default(),
            ports: Ports::default(),
            history,
            counters: Arc::default(),
            forced: false,
            ports_wanted: false,
            paused: false,
            interval: DEFAULT_INTERVAL,
            cached_minute,
            taken: None,
        }
    }

    #[test]
    fn a_fixture_sample_is_recorded_and_persists_once_per_minute() {
        let dir = tempfile::tempdir().unwrap();
        let opened = History::open(
            &dir.path().join("history.sqlite"),
            &dir.path().join("history.json"),
            format::now() as u64,
        )
        .unwrap();
        let history = Arc::new(Mutex::new(opened));
        let first = take_sample(fixture_job(history.clone(), None));
        assert_eq!(first.snapshot.as_ref().unwrap().processes.len(), 4);
        assert!(
            matches!(first.history_save, Some(Ok(()))),
            "{:?}",
            first.history_save
        );
        let minute = first.minute.expect("the first sample persists its minute");
        let again = take_sample(fixture_job(history, Some(minute)));
        assert!(again.history_save.is_none() && again.minute.is_none());
    }

    #[test]
    fn refresh_now_forces_one_sample_and_wakes_the_loop() {
        let (control, mut events) = Control::new();
        assert!(!take_forced_refresh(&control.forced));
        control.refresh_now();
        assert!(take_forced_refresh(&control.forced));
        assert!(!take_forced_refresh(&control.forced));
        assert!(events.try_recv().is_ok());
        assert!(!refresh_stopped(&mut events));
    }

    #[test]
    fn the_installed_app_keeps_its_data_in_the_gtop_folder() {
        let exe = Path::new("/Applications/gtop.app/Contents/MacOS/gtop");
        let dir = support_dir_for(Some(exe));
        assert!(dir.ends_with("Library/Application Support/gtop"), "{dir:?}");
    }

    #[test]
    fn a_dev_run_keeps_its_data_apart_in_the_gtop_nsh_folder() {
        for exe in [
            Some(Path::new("/work/gtop/target/debug/gtop-nsh")),
            Some(Path::new("/work/MacOS/gtop")),
            Some(Path::new("/work/gtop/Contents/MacOS/gtop")),
            None,
        ] {
            let dir = support_dir_for(exe);
            assert!(
                dir.ends_with("Library/Application Support/gtop-nsh"),
                "{exe:?} -> {dir:?}"
            );
        }
    }
}

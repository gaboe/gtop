//! The app shell: the model every view reads and the root layout with its three
//! slots (tower, main, side).
//!
//! [`AppModel`] owns the state the views share: the samples, the selected process,
//! the palette panel, the memory breakdown and the history moment. The shell makes
//! one process table and one details panel and keeps the table compact while a panel
//! sits beside it. S11 adds the key map and the menu here.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use futures::channel::mpsc;
use gtop_core::{AppState, Snapshot};
use gtop_model::{
    history::{History, MomentSelection},
    model::ProcessKey,
    palette::{Settings, Tokens},
};
use nsh_core::{Bounds, Points, prelude::*};

use crate::{
    details::{Details, ProcessControl},
    history_view::HistoryState,
    keys::Keys,
    palette_panel::{PaletteState, palette_panel},
    processes::{CommandCache, ProcessTable},
    refresh::{self, AppConfig, Control, STARTING_STATUS, Traces},
    theme::{self, JETBRAINS_MONO},
};

/// Padding of the root, in points.
pub const ROOT_PADDING: f32 = 10.0;
/// Gap between the three slots, in points.
pub const SLOT_GAP: f32 = 8.0;
/// Width of the tower slot, in points.
pub const TOWER_WIDTH: f32 = 300.0;

/// What every view reads and writes. Cloning it copies handles.
#[derive(Clone)]
pub struct AppModel {
    /// The newest sample; `None` until the first one arrives.
    pub snapshot: Signal<Option<Arc<Snapshot>>>,
    /// The status line text.
    pub status: Signal<String>,
    /// Samples stop while it holds (a forced refresh still samples).
    pub paused: Signal<bool>,
    /// Time between two samples.
    pub interval: Signal<Duration>,
    /// Samples published so far.
    pub ticks: Signal<u64>,
    /// Seconds between the last two samples.
    pub sample_seconds: Signal<f64>,
    /// Milliseconds the last snapshot took to read (the tower's TICK).
    pub tick_ms: Signal<f64>,
    /// The selected process, kept in the traces while it is gone from the list.
    /// Every view that picks a process (the table, the history rows) sets it.
    pub selected: Signal<Option<ProcessKey>>,
    /// Whether the settings and palette panel shows. While it does the details
    /// panel is hidden and the disk explorer is closed.
    pub palette_open: Signal<bool>,
    /// Whether the memory window shows its breakdown.
    pub memory_open: Signal<bool>,
    /// The history moment on show, `None` when no span is on screen or it was
    /// cleared (opening the disk explorer clears it).
    pub moment: Signal<Option<MomentSelection>>,
    /// Whether the process search needs ports: the next sample collects them fresh.
    pub needs_ports: Signal<bool>,
    /// The colors of the active palette.
    pub tokens: Signal<Tokens>,
    /// The saved settings; change them with [`AppModel::edit_settings`].
    pub settings: Signal<Settings>,
    /// CPU history of each process, the last 90 s.
    pub traces: Rc<RefCell<Traces>>,
    /// The COMMAND cell of each process, made once; the sampler drops the
    /// entries of processes that left the list.
    pub commands: Rc<RefCell<CommandCache>>,
    pub(crate) last_sample: Rc<Cell<Option<f64>>>,
    /// The newest sample the hidden app kept back, shown when it is in front again.
    pub(crate) held: Rc<RefCell<Option<refresh::Held>>>,
    /// The history store, shared with the loop's blocking tasks.
    pub history: Arc<Mutex<History>>,
    /// The machine's state, made by the refresh loop on the system source and
    /// shared with the kill and environment requests. Empty on the fixture source.
    pub core: Arc<OnceLock<AppState>>,
    pub(crate) control: Control,
    pub(crate) settings_writes: mpsc::UnboundedSender<Settings>,
}

impl AppModel {
    /// Makes the model and starts nothing: the settings come from
    /// `config.support_dir`. Returns the loop's wake receiver with it.
    pub fn new(
        config: &AppConfig,
    ) -> (Self, mpsc::Receiver<()>, mpsc::UnboundedReceiver<Settings>) {
        let settings = Settings::load_from(&config.support_dir.join("palette.json"));
        let tokens = settings.base().tokens();
        let (control, events) = Control::new();
        let (settings_writes, settings_events) = mpsc::unbounded();
        let model = Self {
            snapshot: signal_with(None, SignalEquals::Never),
            status: signal(STARTING_STATUS.to_string()),
            paused: signal(false),
            interval: signal(config.interval),
            ticks: signal(0),
            sample_seconds: signal(config.interval.as_secs_f64()),
            tick_ms: signal(0.0),
            selected: signal(None),
            palette_open: signal(false),
            memory_open: signal(false),
            moment: signal(None),
            needs_ports: signal(false),
            tokens: signal_with(tokens, SignalEquals::Never),
            settings: signal_with(settings, SignalEquals::Never),
            traces: Rc::default(),
            commands: Rc::new(RefCell::new(CommandCache::new(
                std::env::var("HOME").unwrap_or_default(),
            ))),
            last_sample: Rc::default(),
            held: Rc::default(),
            history: Arc::default(),
            core: Arc::default(),
            control,
            settings_writes,
        };
        (model, events, settings_events)
    }

    /// Wakes the refresh loop after a change of the pause or the interval.
    pub fn wake(&self) {
        self.control.wake();
    }

    /// Takes a sample now, also while paused.
    pub fn refresh_now(&self) {
        self.control.refresh_now();
    }

    /// Opens or closes the memory breakdown, as a press on the memory window does.
    pub fn toggle_memory_breakdown(&self) {
        self.memory_open.update(|open| *open = !*open);
    }

    /// The S key and the Settings button: shows the settings and palette panel or
    /// hides it. Showing it clears the history moment and closes the disk explorer,
    /// as the GPUI app does (the explorer closes by an effect of the shell).
    pub fn toggle_palette(&self) {
        let open = !self.palette_open.get_untracked();
        batch(|| {
            if open {
                self.moment.set(None);
            }
            self.palette_open.set(open);
        });
    }

    /// Changes the settings, applies a changed palette at once (tokens and
    /// appearance) and queues one write of palette.json.
    pub fn edit_settings(&self, edit: impl FnOnce(&mut Settings)) {
        let mut settings = self.settings.get_untracked();
        let before = settings.base();
        edit(&mut settings);
        let base = settings.base();
        if base != before {
            let tokens = base.tokens();
            theme::apply_appearance(&tokens);
            self.tokens.set(tokens);
        }
        self.settings.set(settings.clone());
        let _ = self.settings_writes.unbounded_send(settings);
    }
}

/// A slot of the root: a column that holds one area's views.
fn slot(id: &str) -> View {
    view().test_id(id).flex_col().min_h(px(0.0))
}

/// The window's content: the model, its tasks, the fonts and the layout.
pub fn screen(config: AppConfig) -> impl IntoElement {
    let (model, events, settings_events) = AppModel::new(&config);
    refresh::start(&config, &model, events);
    refresh::start_settings_writer(config.support_dir.clone(), settings_events, &model);
    screen_with(&model, config)
}

/// The fonts and the layout over a model whose tasks are running. The tests start
/// the model themselves to keep a handle on it.
pub fn screen_with(model: &AppModel, config: AppConfig) -> impl IntoElement + use<> {
    let model = model.clone();
    let probe = config.probe.clone();
    spawn(async move {
        let answer = theme::register_fonts().await;
        if let Err(error) = &answer {
            eprintln!("Fonts could not be registered: {error}");
        }
        *probe
            .fonts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((Instant::now(), answer));
    });
    theme::apply_appearance(&model.tokens.get_untracked());

    let tokens = model.tokens;
    let table = ProcessTable::new(&model);
    let details = Details::new(&model, ProcessControl::for_source(config.source));
    let compact_for_hints = table.compact;
    let palette = PaletteState::new(&model);
    let history = HistoryState::new(&model);
    crate::keys::install(&Keys {
        model: model.clone(),
        table: table.clone(),
        history,
        palette: palette.clone(),
        details: details.clone(),
    });
    let palette_open = model.palette_open;
    let (compact, details_shown) = (table.compact, details.shown);
    // The table gives up its wide columns while a panel sits beside it.
    effect(move || compact.set(palette_open.get() || details_shown.get()));
    // The explorer covers the window: opening the palette closes it.
    effect(move || {
        if palette_open.get() {
            untracked(|| crate::disk::explorer().close());
        }
    });

    let tower = slot("tower").w(px(TOWER_WIDTH)).flex_none();
    let tower = tower.child(crate::tower::tower(&model));
    let main = slot("main").flex_1().min_w(px(0.0));
    let search = table.clone();
    let main = main.child(crate::history_view::history_view_with(
        &model,
        history,
        move || crate::processes::search_bar(&search),
        move || table.list(),
    ));
    let main = main.child(crate::keys::hint_strip(&model, compact_for_hints, &details));
    let main = main.child(crate::disk::disk(&model)); // S9: the disk explorer, an overlay while open.
    let side = slot("side").flex_none();
    let side = side.child(details.view()).child(palette_panel(palette));

    let probe = config.probe;
    view()
        .test_id("root")
        .flex_1()
        .flex_row()
        .p(px(ROOT_PADDING))
        .gap(px(SLOT_GAP))
        .bg(move || rgb(tokens.get().base.ground))
        .text_color(move || rgb(tokens.get().base.silk))
        // The GPUI root sets the same two: a text with no style of its own is 12 point
        // JetBrains Mono, not the system font at 14 points.
        .font_family(JETBRAINS_MONO)
        .text_size(px(12.0))
        .on_layout(move |bounds: &Bounds<Points>| log_first_layout(&probe, bounds))
        .child(tower)
        .child(main)
        .child(side)
}

/// Records the first layout of the root view: the content size the window
/// gave it, in points. With GTOP_PERF it prints the same as one line.
fn log_first_layout(probe: &refresh::Probe, bounds: &Bounds<Points>) {
    let mut first = probe
        .first_layout
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if first.is_some() {
        return;
    }
    let (width, height) = (bounds.size.width.0, bounds.size.height.0);
    *first = Some((Instant::now(), (width, height)));
    if gtop_core::perf_enabled() {
        eprintln!("perf window content={width:.0}x{height:.0}");
    }
}

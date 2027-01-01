//! The TSX side of the app. `App.tsx` places [`AppHost`], the one owner of the model,
//! its tasks, the fonts, the menu, the keys and the quit hooks, and inside it the
//! three slots with their Rust views. The frame reads its colors and its key strip
//! from [`Frame`], the history view its texts from the memos of [`history_memo`]. A
//! sample that changes no shown text crosses nothing to TSX.

use std::{
    cell::Cell,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Instant,
};

use gtop_model::palette::Tokens;
use nsh_core::{
    element::{ClassDef, JsHost, JsOwned, JsValue, PropError, Ret, TsTypes},
    prelude::*,
};

use crate::{
    app::{self, AppModel},
    details::{
        Details, ProcessControl,
        projection::{self, CommandText, DetailsProjection, DetailsView, KillView},
    },
    history_view,
    keys::{self, Keys},
    menu,
    palette_panel::PaletteState,
    refresh::{self, AppConfig, Probe},
    settings::{self, PaletteView},
};

/// What runs on the model before its tasks start; the view it returns shows above
/// the frame.
type Setup = Box<dyn FnOnce(&AppModel) -> Option<View> + Send>;

static NEXT: Mutex<Option<(AppConfig, Setup)>> = Mutex::new(None);

/// Gives the next [`AppHost`] of this process `config` in place of the machine and the
/// user's folder, and runs `setup` on its model. For the tests and the examples: TSX
/// cannot reach it.
pub fn prepare(config: AppConfig, setup: impl FnOnce(&AppModel) -> Option<View> + Send + 'static) {
    *NEXT.lock().unwrap_or_else(PoisonError::into_inner) = Some((config, Box::new(setup)));
}

/// Whether the frame got its first layout in this process: the release smoke run reads it.
static LAID_OUT: AtomicBool = AtomicBool::new(false);

/// Whether the frame of this process has had its first layout.
pub fn laid_out() -> bool {
    LAID_OUT.load(Ordering::SeqCst)
}

/// The handles the views of the frame read, while an [`AppHost`] is up.
#[derive(Default)]
struct Installed(Option<AppParts>);

struct AppParts {
    keys: Keys,
    probe: Arc<Probe>,
    details: DetailsProjection,
}

/// The key map of the current app: the views and the tests use it.
pub fn keys() -> Keys {
    global::<Installed>()
        .with_untracked(|installed| installed.0.as_ref().map(|parts| parts.keys.clone()))
        .expect("AppHost holds the views of the frame")
}

/// The props of [`AppHost`].
#[derive(Debug, Clone, PartialEq, Props)]
pub struct AppHostProps {
    /// The frame. TSX makes it only where [`AppHost`] places it, so its Rust views
    /// find the handles the owner holds.
    #[prop(lazy)]
    pub children: Prop<Children>,
}

/// The app's one owner: the model, its tasks, the fonts, the menu, the keys and the
/// quit hooks live as long as it does. Every other view goes inside it.
#[component]
pub fn AppHost(props: AppHostProps) -> impl IntoElement {
    let next = NEXT.lock().unwrap_or_else(PoisonError::into_inner).take();
    let (config, setup) = match next {
        Some((config, setup)) => (config, Some(setup)),
        None => (AppConfig::system(), None),
    };
    menu::install();
    let (model, events, settings_events) = AppModel::new(&config);
    let above = setup.and_then(|setup| setup(&model));
    refresh::start(&config, &model, events);
    refresh::start_settings_writer(config.support_dir.clone(), settings_events, &model);
    let control = ProcessControl::for_source(config.source);
    let keys = app::wire(&model, control, config.probe.clone());
    history_view::follow(&model, keys.history, config.probe.span_reads.clone());
    let details = projection::project(&keys.details, config.probe.clone());
    global::<Installed>().set(Installed(Some(AppParts {
        keys,
        probe: config.probe,
        details,
    })));
    cleanup(|| global::<Installed>().set(Installed::default()));
    view()
        .flex_1()
        .flex_col()
        .children(above)
        .child(props.children)
}

/// The tower: the readings of the machine.
#[component]
pub fn TowerPane() -> impl IntoElement {
    crate::tower::tower(&keys().model).into_element()
}

/// The props of [`DiskPane`].
#[derive(Debug, Clone, PartialEq, Props)]
pub struct DiskPaneProps {
    /// The workspace, made only while the explorer is open.
    #[prop(lazy)]
    pub children: Prop<Children>,
}

/// The place of the disk explorer: it lies over the main area, and takes no pointer
/// itself. An explorer placed by TSX in a view with no box would get no area.
#[component]
pub fn DiskPane(props: DiskPaneProps) -> impl IntoElement {
    let model = keys().model;
    view()
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::BoxNone)
        .child(crate::disk::pane(&model, props.children))
}

/// The width of the disk inspector in a window of `window` points, as the saved
/// setting gives it.
pub(crate) fn inspector_width(window: f32) -> f32 {
    keys()
        .model
        .settings
        .get()
        .disk_inspector_width
        .for_window(window)
        .pixels()
}

/// The current app’s details state.
pub fn details_state() -> Details {
    keys().details
}

/// The kill that waits, over the app's one details panel.
pub(crate) fn kill_question() -> Memo<Option<KillView>> {
    let installed = global::<Installed>();
    computed(move || {
        installed.with(|i| {
            i.0.as_ref()
                .and_then(|parts| projection::question(&parts.keys.details))
        })
    })
}

pub(crate) fn details_view() -> Memo<Option<DetailsView>> {
    let installed = global::<Installed>();
    let view = computed(move || installed.with(|i| i.0.as_ref()?.details.view.get()));
    // Counts what TSX reads: each value, and the one change to none.
    let was_shown = Cell::new(false);
    effect(move || {
        let shown = view.with(Option::is_some);
        if was_shown.replace(shown) || shown {
            installed.with_untracked(|i| {
                if let Some(parts) = &i.0 {
                    parts.probe.details_updates.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    });
    view
}

pub(crate) fn details_commands() -> Memo<Option<CommandText>> {
    global::<Installed>().with_untracked(|installed| {
        installed
            .0
            .as_ref()
            .expect("AppHost owns details")
            .details
            .commands
    })
}

/// The current app's palette state.
pub fn palette_state() -> PaletteState {
    keys().palette
}

pub(crate) fn palette_view() -> Memo<Option<PaletteView>> {
    let installed = global::<Installed>();
    computed(move || {
        installed.with(|i| {
            let AppParts { keys, probe, .. } = i.0.as_ref()?;
            if !keys.model.palette_open.get() {
                return None;
            }
            probe.palette_projections.fetch_add(1, Ordering::Relaxed);
            Some(settings::project(&keys.palette))
        })
    })
}

/// The reads of the history view, as [`Probe`] counts them.
#[derive(Debug, Clone, Copy)]
pub enum HistoryPart {
    Controls,
    Live,
    Span,
    Moment,
}

/// The reads of the disk explorer, as [`Probe`] counts them.
#[derive(Debug, Clone, Copy)]
pub enum DiskPart {
    Shelf,
    Navigation,
    Map,
    Legend,
    Disclosure,
    Inspector,
    Question,
}

/// The two counters of one read: the runs of its projection and the values TSX got.
type Counters = fn(&Probe, usize) -> (&AtomicU64, &AtomicU64);

/// One read of the history view: `project` over the app's state, `null` while its
/// part is not on screen.
pub(crate) fn history_memo<T: Clone + PartialEq + 'static>(
    part: HistoryPart,
    project: fn(&Keys) -> Option<T>,
) -> Memo<Option<T>> {
    counted_memo(
        |probe, part| {
            (
                &probe.history_projections[part],
                &probe.history_updates[part],
            )
        },
        part as usize,
        project,
    )
}

/// One read of the disk explorer: `project` over the palette, `null` while the
/// explorer is closed.
pub(crate) fn disk_memo<T: Clone + PartialEq + 'static>(
    part: DiskPart,
    project: impl Fn(Signal<Tokens>) -> Option<T> + 'static,
) -> Memo<Sent<T>> {
    let part = part as usize;
    let view = projected(
        |probe, part| (&probe.disk_projections[part], &probe.disk_updates[part]),
        part,
        move |keys| project(keys.model.tokens),
    );
    let installed = global::<Installed>();
    computed(move || Sent {
        value: view.get(),
        probe: installed.with_untracked(|i| i.0.as_ref().map(|parts| parts.probe.clone())),
        part,
    })
}

/// A disk value on its way to TSX. It counts itself in [`Probe::disk_updates`] when
/// the engine turns it into what the accessor TSX reads gets.
#[derive(Clone)]
pub struct Sent<T> {
    value: Option<T>,
    probe: Option<Arc<Probe>>,
    part: usize,
}

impl<T: PartialEq> PartialEq for Sent<T> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl<T: JsValue> Ret for Sent<T> {
    fn ts_type(types: &mut TsTypes) -> String {
        <Option<T> as Ret>::ts_type(types)
    }

    fn into_js<'a>(self, host: &'a dyn JsHost) -> Result<JsOwned<'a>, PropError> {
        if let Some(probe) = &self.probe {
            probe.disk_updates[self.part].fetch_add(1, Ordering::Relaxed);
        }
        Ret::into_js(self.value, host)
    }

    fn classes(out: &mut Vec<&'static ClassDef>) {
        <Option<T> as Ret>::classes(out);
    }
}

/// The memo of a read, which counts the runs of its projection.
fn projected<T: Clone + PartialEq + 'static>(
    counters: Counters,
    part: usize,
    project: impl Fn(&Keys) -> Option<T> + 'static,
) -> Memo<Option<T>> {
    let installed = global::<Installed>();
    computed(move || {
        installed.with(|i| {
            let AppParts { keys, probe, .. } = i.0.as_ref()?;
            // Counted before the part decides whether it is on screen, so that work
            // done before that decision is seen.
            counters(probe, part).0.fetch_add(1, Ordering::Relaxed);
            project(keys)
        })
    })
}

fn counted_memo<T: Clone + PartialEq + 'static>(
    counters: Counters,
    part: usize,
    project: impl Fn(&Keys) -> Option<T> + 'static,
) -> Memo<Option<T>> {
    let installed = global::<Installed>();
    let view = projected(counters, part, project);
    // Counts what TSX reads: each value, and the one change to none.
    let was_shown = Cell::new(false);
    effect(move || {
        let shown = view.with(Option::is_some);
        if was_shown.replace(shown) || shown {
            installed.with_untracked(|i| {
                if let Some(parts) = &i.0 {
                    counters(&parts.probe, part)
                        .1
                        .fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    });
    view
}

/// One key of the strip under the main area.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct KeyHint {
    /// What the keycap says.
    pub key: String,
    /// What the key does.
    pub description: String,
}

/// The colors of the active palette and the key strip.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct FrameView {
    /// Behind the window.
    pub ground: String,
    /// The text.
    pub silk: String,
    /// Dimmed text.
    pub silk_dim: String,
    /// Behind the strip.
    pub plate: String,
    /// The border of the strip.
    pub rule: String,
    /// The border of a keycap.
    pub rule_hi: String,
    /// The keys that show now.
    pub hints: Vec<KeyHint>,
    /// What an operation says, while one does.
    pub status: Option<String>,
    /// The color of `status`.
    pub status_color: String,
}

fn hex(color: u32) -> String {
    format!("#{color:06x}")
}

fn frame_view(keys: &Keys) -> FrameView {
    let tokens = keys.model.tokens.get();
    let (hints, status) = keys::strip(keys);
    let status_color = if status.as_deref().is_some_and(|s| s.ends_with("stopped.")) {
        tokens.base.ok
    } else {
        tokens.base.hot
    };
    FrameView {
        ground: hex(tokens.base.ground),
        silk: hex(tokens.base.silk),
        silk_dim: hex(tokens.silk_dim),
        plate: hex(tokens.base.plate),
        rule: hex(tokens.rule),
        rule_hi: hex(tokens.rule_hi),
        hints: hints
            .into_iter()
            .map(|(key, description)| KeyHint {
                key: key.to_owned(),
                description: description.to_owned(),
            })
            .collect(),
        status,
        status_color: hex(status_color),
    }
}

/// What the TSX frame reads from the app.
#[module]
pub struct Frame;

#[module]
impl Frame {
    /// The colors and the key strip, `null` until the app is up.
    pub fn view(_cx: &mut ModuleCx) -> Memo<Option<FrameView>> {
        let installed = global::<Installed>();
        computed(move || {
            installed.with(|i| {
                i.0.as_ref().map(|parts| {
                    parts
                        .probe
                        .frame_projections
                        .fetch_add(1, Ordering::Relaxed);
                    frame_view(&parts.keys)
                })
            })
        })
    }

    /// Records the first layout of the frame: the content size the window gave it, in
    /// points. With GTOP_PERF it prints the same as one line.
    pub fn first_layout(width: f64, height: f64, _cx: &mut ModuleCx) {
        let Some(probe) =
            global::<Installed>().with_untracked(|i| i.0.as_ref().map(|parts| parts.probe.clone()))
        else {
            return;
        };
        let mut first = probe
            .first_layout
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if first.is_some() {
            return;
        }
        *first = Some((Instant::now(), (width as f32, height as f32)));
        LAID_OUT.store(true, Ordering::SeqCst);
        if gtop_core::perf_enabled() {
            eprintln!("perf window content={width:.0}x{height:.0}");
        }
    }
}

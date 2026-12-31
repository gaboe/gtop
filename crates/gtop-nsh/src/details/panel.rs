//! The details panel: header, body, CPU and analysis sections.

use super::*;

pub(super) fn frame(d: &Details, children: Prop<Children>) -> View {
    let tokens = d.model.tokens;
    let edge = {
        let (start, drag, end) = (d.clone(), d.clone(), d.clone());
        view()
            .test_id("details-edge")
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .w(px(EDGE_WIDTH))
            .child(
                resize_handle()
                    .edge(HandleEdge::Leading)
                    .on_drag_start(move || start.grab_edge())
                    .on_drag_move(move |offset: &Points| drag.drag_edge(offset.0))
                    .on_drag_end(move |_: &Points| end.release_edge())
                    .child(edge_grip(d.clone())),
            )
    };
    let width = d.clone();
    view()
        .test_id("details")
        .relative()
        .flex_col()
        .flex_none()
        .h_full()
        .min_h(px(0.0))
        .overflow_hidden()
        .style_with(move |s| s.w(px(width.effective_width())))
        .bg(move || rgb(tokens.get().base.plate))
        .border_1()
        .border_color(move || rgb(tokens.get().rule_hi))
        .child(dynamic(move || screws(tokens)))
        .child(children)
        .child(edge)
}

pub(super) fn screws(tokens: Signal<Tokens>) -> Vec<CanvasView> {
    vec![vfd::screws(&tokens.get(), "details")]
}

/// The grip on the panel's left edge, as the GPUI app draws it: a 1 point line
/// inset 5 points from the top and the bottom, in a band 7 points wide. A press
/// the system counts as a double press gives the width back its default.
fn edge_grip(d: Details) -> View {
    view()
        .test_id("details-edge-grip")
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .w(px(EDGE_WIDTH))
        .cursor(Cursor::ColResize)
        .on_press_down(move |press: &PressEvent| {
            if press.clicks == 2 {
                d.reset_edge();
            }
        })
        .child(
            view()
                .absolute()
                .top(px(5.0))
                .bottom(px(5.0))
                .left_0()
                .w(px(1.0))
                .bg(move || rgba(0x88888880)),
        )
}

/// The CPU of the last 90 s: the share now, and a bar per 1.5 s. The well and its dot
/// mesh are made once for a palette; a sample changes the share and the bars in it.
pub(super) fn cpu_section(d: &Details, key: ProcessKey) -> View {
    let (tokens, known, model, exited) = (d.model.tokens, d.known, d.model.clone(), d.exited);
    let cores = core_count(&model);
    let settings = model.settings;
    let share = computed(move || {
        known.with(|known| {
            let cpu = known.as_ref().map_or(0.0, |known| known.process.cpu_usage);
            let scale = settings.with(|s| s.cpu_scale);
            (
                format_cpu_share(f64::from(cpu), cores.get(), scale),
                cpu > HOT_CPU,
            )
        })
    });
    section_body().test_id("detail-cpu").child(dynamic(move || {
        let model = model.clone();
        let bars = sized_canvas(move |size| {
            let _tick = model.ticks.get();
            let traces = model.traces.borrow();
            let trace = traces.get(&key);
            let now = if exited.get() {
                trace
                    .and_then(|trace| trace.back().map(|(time, _)| *time))
                    .unwrap_or_else(format::now)
            } else {
                format::now()
            };
            let top = cores.get() as f32 * 50.0;
            cpu_bars_painter(
                &trace_bars(trace, now),
                top,
                size.width.0,
                BAR_HEIGHT,
                &tokens.get(),
            )
        })
        .test_id("detail-cpu-bars")
        .w_full()
        .h(px(BAR_HEIGHT));
        vfd::well(&tokens.get())
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .child(vfd::label("CPU · LAST 90 S", tokens))
                    .child(dynamic(move || {
                        let (share, hot) = share.get();
                        vfd::lit_unit(share, '%', 22.0, hot, &tokens.get())
                    })),
            )
            .child(bars)
    }))
}

/// The logical cores of the newest sample.
fn core_count(model: &AppModel) -> Memo<usize> {
    let snapshot = model.snapshot;
    computed(move || snapshot.with(|snapshot| logical_cpu_count(snapshot.as_deref())))
}

/// What the history knows of the process, over its last day. The panel is made again
/// when an analysis arrives, once a minute; a sample changes one sentence in it.
pub(super) fn analysis_section(d: &Details) -> View {
    let (tokens, analysis, known, exited) = (d.model.tokens, d.analysis, d.known, d.exited);
    let (settings, snapshot) = (d.model.settings, d.model.snapshot);
    let cores = core_count(&d.model);
    let scale = computed(move || settings.with(|s| s.cpu_scale));
    let name = computed(move || {
        known.with(|known| {
            known
                .as_ref()
                .map(|known| known.process.name.clone())
                .unwrap_or_default()
        })
    });
    let sample = computed(move || {
        analysis.with(|analysis| {
            let history = analysis.as_ref()?.history.as_ref()?;
            known.with(|known| {
                let process = &known.as_ref()?.process;
                let current = snapshot.with(|snapshot| {
                    snapshot.as_deref().map_or(process.cpu_usage, |s| {
                        current_cpu(&s.processes, &process.name)
                    })
                });
                let last_seen = exited.get().then_some(process.cpu_usage);
                let (label, sentence) =
                    analysis_sample(history, last_seen, current, cores.get(), scale.get());
                Some((label, format!("{} {sentence}", history.pattern)))
            })
        })
    });
    section(tokens)
        .test_id("detail-analysis")
        .child(dynamic(move || {
            analysis.with(|analysis| {
                analysis_panel(
                    analysis.as_ref(),
                    &name.get(),
                    sample,
                    cores.get(),
                    scale.get(),
                    tokens,
                )
            })
        }))
}

pub(super) fn analysis_sample(
    history: &ProcessHistory,
    last_seen: Option<f32>,
    current: f32,
    cores: usize,
    scale: CpuScale,
) -> (&'static str, String) {
    match last_seen {
        Some(cpu) => (
            "LAST SEEN",
            sample_sentence("Last seen", cpu, history.busy_average, cores, scale),
        ),
        None => (
            "NOW",
            now_sentence(current, history.busy_average, cores, scale),
        ),
    }
}

pub(super) fn plain_line(t: &Tokens, name: &str, value: impl IntoReactive<SharedString>) -> View {
    let tokens = *t;
    view()
        .flex_row()
        .flex_none()
        .items_baseline()
        .gap(px(8.0))
        .py(px(4.0))
        .child(
            text(name.to_uppercase())
                .w(px(96.0))
                .flex_none()
                .font_family(ARCHIVO_LABELS)
                .text_size(px(10.0))
                .whitespace_nowrap()
                .truncate()
                .text_color(rgb(tokens.base.silk)),
        )
        .child(
            text(value)
                .flex_1()
                .min_w(px(0.0))
                .whitespace_nowrap()
                .truncate()
                .text_color(rgb(tokens.base.silk)),
        )
}

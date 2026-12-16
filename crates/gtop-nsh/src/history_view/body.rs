//! Heading, live strip, leaders and readouts of the history view.

use super::*;

/// Everything below the span switch for a span: heading, tabs, I/O readout, tape,
/// table and the moment panel.
pub(super) fn history_body(model: &AppModel, state: HistoryState, tokens: Signal<Tokens>) -> View {
    let t = tokens.get();
    let model_for_panel = model.clone();
    let tape = tape(
        model,
        state,
        state.loaded,
        SPAN_TAPE_HEIGHT,
        "history-tape",
        &t,
    );
    let table = history_table(model, state, &t);
    // The span's heading, tabs, readout, tape and axis sit in one readout panel, as GPUI's win().
    let panel = vfd::well(&t)
        .child(dynamic(move || heading_row(state, tokens)))
        .child(dynamic(move || metric_tabs(state, tokens)))
        .child(caption(
            move || io_readout(state.metric.get(), state.loaded.get().as_deref()),
            &t,
        ))
        .child(tape)
        .child(dynamic(move || time_axis(state, tokens)));
    let body = view()
        .flex_col()
        .flex_1()
        .min_w(px(0.0))
        .gap(px(8.0))
        .child(panel)
        .child(table);
    view()
        .flex_row()
        .flex_1()
        .min_w(px(0.0))
        .gap(px(8.0))
        .child(body)
        .child(dynamic(move || {
            moment_panel(&model_for_panel, state, tokens)
        }))
}

/// The span's heading and its RECORDED line, as GPUI draws them over the tape.
pub(super) fn heading_row(state: HistoryState, tokens: Signal<Tokens>) -> View {
    let hours = state.span.get().unwrap_or(1);
    let covered = state.loaded.get().map_or(0, |loaded| loaded.covered);
    let heading = format!(
        "{} · LAST {hours} H · ONE COLUMN PER {} MIN",
        state.metric.get().label().to_uppercase(),
        step_for(hours * 60)
    );
    view()
        .flex_row()
        .justify_between()
        .child(vfd::label(&heading, tokens))
        .child(vfd::label(
            &format!("RECORDED {covered} OF {} MIN", hours * 60),
            tokens,
        ))
}

/// Five time labels under the tape: the first minute, the quarters and the last
/// minute of the span.
pub(super) fn time_axis(state: HistoryState, tokens: Signal<Tokens>) -> View {
    let mut axis = view().flex_row().justify_between();
    let Some(loaded) = state.loaded.get() else {
        return axis;
    };
    let end = loaded
        .columns
        .iter()
        .rev()
        .flatten()
        .next()
        .map_or_else(|| format::now() as u64 / 60, |column| column.minute);
    let back = loaded.columns.len().saturating_sub(1) as f64;
    for fraction in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let at = end.saturating_sub((back * (1.0 - fraction)) as u64);
        axis = axis.child(vfd::label(&format::timestamp(at * 60, "%H:%M"), tokens));
    }
    axis
}

/// LIVE below the span switch: the LAST HOUR strip above the process table, and the
/// moment panel beside them while a moment is picked.
pub(super) fn live_body(model: &AppModel, state: HistoryState, table: impl IntoElement) -> View {
    let tokens = model.tokens;
    let model_for_panel = model.clone();
    // The strip follows the palette: it is made again when the tokens change.
    let model_for_strip = model.clone();
    let strip = dynamic(move || live_strip(&model_for_strip, state, tokens));
    view()
        .flex_row()
        .flex_1()
        .min_w(px(0.0))
        .child(
            view()
                .flex_col()
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .gap(px(8.0))
                .child(strip)
                .child(table),
        )
        .child(dynamic(move || {
            if state.moment.get().is_some() {
                view()
                    .flex_none()
                    .ml(px(8.0))
                    .child(moment_panel(&model_for_panel, state, tokens))
            } else {
                view()
            }
        }))
}

/// The LAST HOUR strip LIVE shows: the metric tabs, the leaders of the hour, its I/O
/// readout and its tape. A press on the tape picks a moment, and the moment panel
/// then offers the Full hour button.
pub(super) fn live_strip(model: &AppModel, state: HistoryState, tokens: Signal<Tokens>) -> View {
    let t = tokens.get();
    vfd::well(&t)
        .test_id("live-strip")
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(14.0))
                .child(vfd::label("LAST HOUR", tokens))
                .child(dynamic(move || metric_tabs(state, tokens)))
                .child(view().flex_1())
                .child(vfd::label("V SWITCHES · 1 OPENS THE FULL HOUR", tokens)),
        )
        .child(dynamic(move || {
            leaders_row(state.live.get(), state.metric.get(), tokens)
        }))
        .child(caption(
            move || io_readout(state.metric.get(), state.live.get().as_deref()),
            &t,
        ))
        .child(tape(
            model,
            state,
            state.live,
            LIVE_TAPE_HEIGHT,
            "live-tape",
            &t,
        ))
}

/// The top processes of the hour for `metric`, each with its figure.
pub(super) fn leaders_row(
    loaded: Option<Arc<HistoryView>>,
    metric: Metric,
    tokens: Signal<Tokens>,
) -> View {
    let t = tokens.get();
    let mut row = view().flex_row().flex_wrap().gap(px(16.0));
    let Some(loaded) = loaded else {
        return row;
    };
    for (name, value) in loaded.leaders(metric) {
        let figure = match metric {
            Metric::Temperature => vfd::lit_unit(format!("{value:3.0}"), '°', 15.0, false, &t),
            Metric::Cpu | Metric::Gpu => vfd::lit(format!("{:.1}m", value / 60.0), 15.0, false, &t),
            _ => vfd::lit(bytes(value as u64), 15.0, false, &t),
        };
        row = row.child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(vfd::label(&name, tokens))
                .child(figure),
        );
    }
    row
}

/// The nine metric tabs; the active one is marked.
pub(super) fn metric_tabs(state: HistoryState, tokens: Signal<Tokens>) -> View {
    let mut row = view().flex_row().flex_wrap().gap(px(2.0));
    let active = state.metric.get();
    for metric in Metric::ALL {
        let mark = if metric == active { "■" } else { "□" };
        row = row.child(metric_tab(
            &format!("{mark} {}", metric.label().to_uppercase()),
            tokens,
            move || state.metric.get() == metric,
            move || state.metric.set(metric),
        ));
    }
    row
}

/// A metric tab: a small outlined button in Archivo Labels 9 point. The shown
/// metric fills in the led color, as GPUI's primary button does.
pub(super) fn metric_tab(
    name: &str,
    tokens: Signal<Tokens>,
    active: impl Fn() -> bool + Clone + 'static,
    press: impl Fn() + 'static,
) -> View {
    let (bg_on, label_on) = (active.clone(), active);
    view()
        .flex_row()
        .items_center()
        .justify_center()
        .h(px(24.0))
        .px(px(8.0))
        .border_1()
        .border_color(move || rgb(tokens.get().rule_hi))
        .bg(move || {
            let t = tokens.get();
            rgb(if bg_on() { t.base.led } else { t.readout })
        })
        .cursor_pointer()
        .on_press(press)
        .child(
            text(format::tracked(name))
                .font_family(theme::ARCHIVO_LABELS)
                .font_weight(FontWeight::BOLD)
                .text_size(px(9.0))
                .whitespace_nowrap()
                .text_color(move || {
                    let t = tokens.get();
                    rgb(if label_on() { t.on_led } else { t.base.silk })
                }),
        )
}

/// The small caps line of the I/O readout (totals and peaks; the mean of free space).
pub(super) fn io_readout(metric: Metric, loaded: Option<&HistoryView>) -> String {
    if (metric as usize) < Metric::NetworkRx as usize {
        return String::new();
    }
    let Some(view) = loaded else {
        return "NO I/O SAMPLE".into();
    };
    if metric == Metric::DiskFree {
        let mean = history::weighted_average(
            view.columns
                .iter()
                .flatten()
                .filter_map(|b| b.value(metric).map(|v| (v, b.weight(metric)))),
        );
        return match mean {
            Some(value) => format!("MEAN {}", bytes(value as u64)),
            None => "NO I/O SAMPLE".into(),
        };
    }
    let index = metric as usize - Metric::NetworkRx as usize;
    let totals: Vec<_> = view
        .columns
        .iter()
        .flatten()
        .filter(|b| b.io.bytes[index].is_some())
        .collect();
    if totals.is_empty() {
        return "NO I/O SAMPLE".into();
    }
    let total: f64 = totals.iter().filter_map(|b| b.io.bytes[index]).sum();
    let peak = totals
        .iter()
        .filter_map(|b| b.io.peaks[index])
        .fold(0.0, f64::max);
    format!(
        "TOTAL {} · PEAK {}/s",
        bytes(total as u64),
        bytes(peak as u64)
    )
}

/// A small tracked label that follows its text.
pub(super) fn caption(content: impl Fn() -> String + 'static, t: &Tokens) -> Text {
    text(move || format::tracked(content()))
        .font_family(theme::ARCHIVO_LABELS)
        .font_weight(FontWeight::BOLD)
        .text_size(px(10.0))
        .text_color(rgb(t.silk_dim))
}

/// How many minutes one tape column holds for a span of `columns` minutes.
pub(super) fn step_for(columns: usize) -> usize {
    if columns > 480 {
        10
    } else if columns > 60 {
        5
    } else {
        1
    }
}

//! The moment panel and its ranking list.

use super::*;

/// The moment panel: the selected span of minutes with its averages and peaks.
pub(super) fn moment_panel(model: &AppModel, state: HistoryState, tokens: Signal<Tokens>) -> View {
    let t = &tokens.get();
    let Some(selection) = state.moment.get() else {
        return view().w(px(380.0)).flex_none();
    };
    let step = selection.step as u64;
    let start = selection.start_minute * 60;
    let end = (selection.start_minute + step) * 60;
    let when = if step == 1 {
        format::timestamp(start, "%H:%M")
    } else {
        format!(
            "{}–{}",
            format::timestamp(start, "%H:%M"),
            format::timestamp(end, "%H:%M")
        )
    };
    let detail = state.detail.get().filter(|d| d.selection == selection);
    let recorded = detail.as_ref().map(|d| d.recorded_minutes).unwrap_or(0);
    // As GPUI's `h_full`: the panel fills its slot to the bottom, and its buttons
    // sit at the foot.
    let mut panel = view()
        .test_id("moment-panel")
        .w(px(380.0))
        .h_full()
        .flex_none()
        .flex_col()
        .bg(rgb(t.base.plate))
        .border_1()
        .border_color(rgb(t.rule))
        .child(
            view()
                .px(px(14.0))
                .py(px(12.0))
                .child(vfd::label(
                    &format!(
                        "{} · {} MIN · {} RECORDED · ← → STEP",
                        format::timestamp(start, "%x"),
                        step,
                        recorded
                    ),
                    tokens,
                ))
                .child(vfd::lit(when, 26.0, false, t)),
        );
    match detail {
        Some(_) if recorded == 0 => {
            panel = panel.child(
                view().p(px(14.0)).child(
                    text("gtop was not running. Nothing was recorded for this span.")
                        .text_color(rgb(t.silk_dim)),
                ),
            );
        }
        Some(detail) => {
            let percent = |value: Option<f64>| match value {
                Some(v) => format!("{v:.1}"),
                None => "·".into(),
            };
            let readings = [
                (
                    "CPU %",
                    percent(detail.cpu_average),
                    percent(detail.cpu_peak),
                ),
                (
                    "MEMORY",
                    bytes_or_dot(detail.memory_average),
                    bytes_or_dot(detail.memory_peak),
                ),
                (
                    "GPU %",
                    percent(detail.gpu_average),
                    percent(detail.gpu_peak),
                ),
                (
                    "CPU °C",
                    percent(detail.temperature_average),
                    percent(detail.temperature_peak),
                ),
            ];
            let mut grid = view().flex_row().flex_wrap().gap(px(6.0)).p(px(10.0));
            for (name, average, peak) in readings {
                grid = grid.child(
                    view()
                        .w(px(170.0))
                        .p(px(8.0))
                        .border_1()
                        .border_color(rgb(t.rule))
                        .child(vfd::label(name, tokens))
                        .child(vfd::lit(average, 18.0, false, t))
                        .child(vfd::label(&format!("PEAK {peak}"), tokens)),
                );
            }
            for metric in [
                Metric::NetworkRx,
                Metric::NetworkTx,
                Metric::DiskRead,
                Metric::DiskWrite,
            ] {
                let value = detail
                    .io
                    .value(metric)
                    .map(|v| format!("{}/s", bytes(v as u64)));
                grid = grid.child(
                    view()
                        .w(px(170.0))
                        .p(px(8.0))
                        .child(vfd::label(&metric.label().to_uppercase(), tokens))
                        .child(vfd::lit(
                            value.unwrap_or_else(|| "·".into()),
                            18.0,
                            false,
                            t,
                        )),
                );
            }
            panel = panel
                .child(grid)
                .child(ranking_list(model, state, tokens, &detail));
        }
        None => {}
    }
    let close = model.clone();
    let mut actions = view().flex_row().p(px(8.0)).gap(px(6.0)).child(
        button(
            "Close · Esc",
            tokens,
            || false,
            move || close.moment.set(None),
        )
        .test_id("close-moment"),
    );
    if state.span.get().is_none() {
        actions = actions.child(
            button(
                "Full hour · 1",
                tokens,
                || false,
                move || {
                    state.moment.set(None);
                    state.span.set(Some(1));
                },
            )
            .test_id("moment-full-hour"),
        );
    }
    panel.child(view().flex_1()).child(actions)
}

/// The processes of the moment ranked by the metric on show: a press on a running
/// one opens it. The row the keyboard stands on has the silk rule.
pub(super) fn ranking_list(
    model: &AppModel,
    state: HistoryState,
    tokens: Signal<Tokens>,
    detail: &MomentDetail,
) -> View {
    let t = tokens.get();
    let metric = state.metric.get();
    let rows = detail.ranked(metric);
    let current = state.moment_row.get();
    let max = rows.first().map_or(1.0, |row| row.2).max(0.001);
    let snapshot = model.snapshot.get_untracked();
    let ranking = match metric {
        Metric::Cpu | Metric::Temperature => "CORE TIME",
        Metric::Memory => "PEAK MEMORY",
        Metric::Gpu => "GPU TIME",
        Metric::DiskRead => "SSD READ",
        Metric::DiskWrite => "SSD WRITE",
        _ => "NO PROCESS ATTRIBUTION",
    };
    let mut list = view().flex_col().gap(px(1.0)).px(px(8.0));
    for (index, (name, total, value)) in rows.into_iter().enumerate() {
        let running = snapshot
            .as_ref()
            .and_then(|snapshot| running_history_process(&name, &snapshot.processes))
            .map(ProcessKey::from);
        let value_label = match metric {
            Metric::Memory => bytes(total.peak_memory),
            Metric::Gpu => format!("{:.1} min", total.gpu_seconds / 60.0),
            Metric::DiskRead => bytes(total.disk_read_bytes as u64),
            Metric::DiskWrite => bytes(total.disk_write_bytes as u64),
            _ => format!("{:.1} min", total.cpu_seconds / 60.0),
        };
        let value_label = if running.is_some() {
            value_label
        } else {
            format!("{value_label} · exited")
        };
        let top = index < 3;
        let ink = if top { t.base.led } else { t.ink_row };
        let mut row = view()
            .test_id("moment-process")
            .h(px(26.0))
            .flex_row()
            .items_center()
            .gap(px(7.0))
            .px(px(8.0))
            .border_b_1()
            .border_color(rgb(if current == index {
                t.base.silk
            } else {
                t.row_rule
            }))
            .child(view().w(px(6.0)).h(px(6.0)).flex_none().bg(rgb(if top {
                t.base.led
            } else {
                t.seg_off
            })))
            .child(
                view().w(px(142.0)).min_w(px(0.0)).child(
                    text(name)
                        .text_color(rgb(ink))
                        .whitespace_nowrap()
                        .truncate(),
                ),
            )
            .child(view().w(px(92.0)).child(vfd::segments(
                (value / max * 100.0) as f32,
                16,
                8.0,
                &t,
            )))
            .child(
                view().w(px(76.0)).flex_row().justify_end().child(
                    text(value_label)
                        .text_size(px(10.0))
                        .text_color(rgb(ink))
                        .whitespace_nowrap(),
                ),
            );
        if let Some(key) = running {
            let model = model.clone();
            row = row
                .cursor_pointer()
                .on_press(move || model.selected.set(Some(key)));
        }
        list = list.child(row);
    }
    view()
        .flex_col()
        .child(
            view()
                .px(px(12.0))
                .py(px(8.0))
                .child(vfd::label(&format!("TOP PROCESSES · {ranking}"), tokens)),
        )
        .child(list)
        .child(view().px(px(12.0)).py(px(8.0)).child(vfd::label_wrapping(
            "CLICK A RUNNING PROCESS TO OPEN IT. EXITED PROCESSES KEEP ONLY THEIR HISTORY.",
            tokens,
        )))
}

pub(super) fn bytes_or_dot(value: Option<f64>) -> String {
    value.map(|v| bytes(v as u64)).unwrap_or_else(|| "·".into())
}

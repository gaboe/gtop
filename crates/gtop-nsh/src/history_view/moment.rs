//! The ranking rows of the moment panel.

use super::*;

/// The rows of the moment's processes, ranked by the metric on show: a press on a running
/// one opens it. The row the keyboard stands on has the silk rule.
pub(super) fn ranking_list(model: &AppModel, state: HistoryState) -> View {
    let selection = state.moment.get();
    let Some(detail) = state
        .detail
        .get()
        .filter(|d| Some(d.selection) == selection && d.recorded_minutes != 0)
    else {
        return view();
    };
    let t = model.tokens.get();
    let metric = state.metric.get();
    let rows = detail.ranked(metric);
    let current = state.moment_row.get();
    let max = rows.first().map_or(1.0, |row| row.2).max(0.001);
    let snapshot = model.snapshot.get_untracked();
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
    list
}

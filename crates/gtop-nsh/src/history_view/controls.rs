//! Follow tasks and table data of the history view.

use std::sync::atomic::Ordering;

use super::*;
use crate::refresh::{Probe, SpanRead, SpanReads};

/// Reads the span on a blocking thread when picked and with the first sample of
/// each minute. A failed read is made again with the next sample.
pub(super) fn follow_store(model: &AppModel, state: HistoryState, reads: Option<Arc<SpanReads>>) {
    let model = model.clone();
    let read = Rc::new(Cell::new(None::<(usize, u64)>));
    let shown = Cell::new(None::<usize>);
    effect(move || {
        let span = state.span.get();
        if span != shown.get() {
            shown.set(span);
            read.set(None);
        }
        let Some(hours) = span else {
            return;
        };
        let _ = model.ticks.get();
        let now = format::now() as u64;
        if read.get() == Some((hours, now / 60)) {
            return;
        }
        let (model, history, read) = (model.clone(), model.history.clone(), read.clone());
        let task = reads.clone().map(SpanRead);
        let held = reads.clone();
        spawn(async move {
            let _task = task;
            let answer = blocking(move || {
                let view = history
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .view(hours, now);
                if let Some(held) = held {
                    held.hold(hours);
                }
                view
            })
            .await;
            if state.span.get_untracked() != Some(hours) {
                return;
            }
            match answer {
                Ok(Ok(view)) => {
                    if view.columns.last().is_some_and(Option::is_some) {
                        read.set(Some((hours, now / 60)));
                    }
                    let end = view.start_minute + view.columns.len() as u64;
                    let picked = state.moment.get_untracked();
                    let kept = picked.is_some_and(|selection| {
                        history::selection_in_window(selection, view.start_minute, end)
                    });
                    // The first read of a span picks its newest moment; a moment the
                    // user closed since stays closed on the reads that follow.
                    let first = !state.read_once.get_untracked();
                    if !kept && (first || picked.is_some()) {
                        state.moment.set(history::newest_moment(&view));
                    }
                    batch(|| {
                        state.read_once.set(true);
                        state.loaded.set(Some(Arc::new(view)));
                    });
                    clear_read_error(&model);
                }
                Ok(Err(error)) => {
                    read_failed(&model, state, format!("History could not be read: {error}"))
                }
                Err(error) => read_failed(
                    &model,
                    state,
                    format!("History read did not finish: {error}"),
                ),
            }
        });
    });
}

/// The status line of a failed span read starts with this.
const READ_ERROR: &str = "History could not be read";

/// A span read failed: the table and the tape show no rows of an older read, and
/// the status line says why.
fn read_failed(model: &AppModel, state: HistoryState, message: String) {
    eprintln!("{message}");
    batch(|| {
        state.loaded.set(None);
        model.status.set(message);
    });
}

/// A span read worked: the error of an earlier read leaves the status line.
fn clear_read_error(model: &AppModel) {
    if model
        .status
        .with_untracked(|status| status.starts_with(READ_ERROR))
    {
        model.status.set(crate::refresh::IDLE_STATUS.to_owned());
    }
}

/// Reads the last hour for the LAST HOUR strip on a blocking thread with the first
/// sample of each minute while LIVE shows (the GPUI app's rule): the strip draws whole
/// minutes, and reading an hour costs more than taking a sample. Only a read that landed
/// with a column for its minute counts; any other is made again with the next sample.
pub(super) fn follow_live(model: &AppModel, state: HistoryState) {
    let model = model.clone();
    let read_minute = Rc::new(Cell::new(None));
    effect(move || {
        // The store opens before the first sample.
        if state.span.get().is_some() || model.ticks.get() == 0 {
            return;
        }
        let now = format::now() as u64;
        if read_minute.get() == Some(now / 60) {
            return;
        }
        let (history, read_minute) = (model.history.clone(), read_minute.clone());
        // A run of this effect cancels the read of the run before it.
        spawn(async move {
            let answer = blocking(move || {
                history
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .view(1, now)
            })
            .await;
            match answer {
                Ok(Ok(view)) => {
                    if view.columns.last().is_some_and(Option::is_some) {
                        read_minute.set(Some(now / 60));
                    }
                    state.live.set(Some(Arc::new(view)));
                }
                Ok(Err(error)) => eprintln!("History could not be read: {error}"),
                Err(error) => eprintln!("History read did not finish: {error}"),
            }
        });
    });
}

/// Reads the moment's detail on a blocking thread when the selection or a sample changes.
pub(super) fn follow_moment(model: &AppModel, state: HistoryState) {
    let model = model.clone();
    effect(move || {
        let Some(selection) = state.moment.get() else {
            return;
        };
        let _ = model.ticks.get();
        let history = model.history.clone();
        spawn(async move {
            let answer = blocking(move || {
                history
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .moment(selection)
            })
            .await;
            if state.moment.get_untracked() != Some(selection) {
                return;
            }
            match answer {
                Ok(Ok(detail)) => state.detail.set(Some(Arc::new(detail))),
                Ok(Err(error)) => eprintln!("Moment could not be read: {error}"),
                Err(error) => eprintln!("Moment read did not finish: {error}"),
            }
        });
    });
}

/// Makes the table's rows again when the data, the sort or the CPU scale changes.
pub(super) fn build_table(model: &AppModel, state: HistoryState, probe: Arc<Probe>) {
    let model = model.clone();
    let snapshot = model.snapshot;
    // A new sample of the same machine makes no rows again.
    let logical = computed(move || snapshot.with(|s| logical_cpu_count(s.as_deref())));
    effect(move || {
        let Some(view) = state.loaded.get() else {
            // Nothing is loaded for this span: no rows of another read stay.
            state.table.set(Arc::new(Table::default()));
            return;
        };
        let sort = state.sort.get();
        let scale = model.settings.get().cpu_scale;
        probe.history_tables.fetch_add(1, Ordering::Relaxed);
        state
            .table
            .set(Arc::new(table_for(&view, sort, logical.get(), scale)));
    });
}

/// The table's rows in the order `sort` gives, with the text each cell shows.
pub(super) fn table_for(
    view: &HistoryView,
    sort: HistorySort,
    logical: usize,
    scale: CpuScale,
) -> Table {
    let order = sort.order(&view.rows);
    let rows: Vec<&(String, ProcessTotal)> = order.iter().map(|&i| &view.rows[i]).collect();
    let text =
        |f: &dyn Fn(&ProcessTotal) -> String| rows.iter().map(|(_, p)| f(p)).collect::<Vec<_>>();
    let data = DataTableRows::new(rows.len())
        .texts("name", rows.iter().map(|(name, _)| name.clone()))
        .texts("core_time", text(&|p| core_time(p.cpu_seconds)))
        .texts("share", text(&|_| String::new()))
        .texts(
            "cpu_share",
            text(&|p| format!("{:.1}%", p.cpu_seconds / view.total_cpu.max(0.001) * 100.0)),
        )
        .texts(
            "gpu_time",
            text(&|p| {
                if p.gpu_seconds > 3.0 {
                    core_time(p.gpu_seconds)
                } else {
                    "·".into()
                }
            }),
        )
        .texts("peak_memory", text(&|p| bytes(p.peak_memory)))
        .texts(
            "peak_cpu",
            text(&|p| format_cpu_share(p.peak_cpu as f64, logical, scale)),
        )
        .texts("disk_read", text(&|p| bytes(p.disk_read_bytes as u64)))
        .texts("disk_write", text(&|p| bytes(p.disk_write_bytes as u64)));
    Table {
        rows: data,
        names: rows.iter().map(|(name, _)| name.clone()).collect(),
        peaks: rows.iter().map(|(_, p)| p.peak_cpu).collect(),
    }
}

/// The table's column widths for `viewport`, after the lamp, as `SPECS` lists them.
pub(super) fn column_widths(widths: &Widths, viewport: f32) -> Vec<f32> {
    widths
        .compute(&HISTORY, viewport)
        .into_iter()
        .skip(1)
        .collect()
}

/// The history table's columns with their widths: the lamp column, then the data columns.
pub(super) fn columns(widths: &[f32]) -> Vec<DataTableColumn> {
    std::iter::once(lamp_column())
        .chain(SPECS.iter().zip(widths).map(|(spec, width)| {
            let mut column = DataTableColumn::default();
            column.key = spec.key.into();
            column.title = Some(format::tracked(spec.sort.label().to_uppercase()).into());
            column.width = Some(Points(*width));
            column.min_width = Some(Points(spec.column.minimum()));
            column.sortable = true;
            column.align = if spec.end {
                DataTableAlign::End
            } else {
                DataTableAlign::Start
            };
            column
        }))
        .collect()
}

/// The lamp column in front of the data columns: 22 points wide, with no title.
fn lamp_column() -> DataTableColumn {
    let mut column = DataTableColumn::default();
    column.key = "lamp".into();
    column.title = Some("".into());
    column.width = Some(Points(22.0));
    column.min_width = Some(Points(22.0));
    column.max_width = Some(Points(22.0));
    column
}

/// The data column that `key` names, with its spec.
pub(super) fn spec_for(key: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|spec| spec.key == key)
}

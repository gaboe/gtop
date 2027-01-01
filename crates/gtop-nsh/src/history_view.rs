//! S8: the history view: the state, the reads of the store and the Rust parts.
//! `History.tsx` draws the span switch (LIVE, 1 H, 8 H, 24 H), the metric tabs,
//! the headings, the readouts and the moment panel around them.
//!
//! The store is read on blocking threads. A span is read when picked and with the
//! first sample of each minute. A failed span read is made again with the next sample.
//! The selected moment is read when picked and with each sample. The strip under
//! LIVE reads the store once a minute.

use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, PoisonError},
};

use gtop_model::{
    column_widths::{Column, HISTORY, Widths},
    format,
    history::{
        self, HistorySort, HistorySortColumn, HistoryView, Metric, MomentDetail, MomentSelection,
        ProcessTotal, SortDirection,
    },
    model::{
        HistoryRowAction, ProcessKey, bytes, format_cpu_share, history_row_action,
        logical_cpu_count, running_history_process,
    },
    palette::{CpuScale, Tokens},
    rack_model::core_time,
};
use nsh_base::{
    DataTableAlign, DataTableCell, DataTableColumn, DataTableEvent, DataTablePress, DataTableRows,
    DataTableSelection, DataTableSort, DataTableSortDirection, DataTableStyles, data_table,
    text_view::PartStyle,
};
use nsh_core::{Bounds, Color, Points, PressEvent, Size, element::StyleRefinement, prelude::*};

use crate::{app::AppModel, refresh::Probe, theme, vfd};

mod controls;
use controls::*;
mod tape;
use tape::*;
mod table;
use table::*;
mod moment;
use moment::*;
pub(crate) mod parts;
pub(crate) mod projection;

/// The spans the switch offers after LIVE, in hours.
pub const SPANS: [usize; 3] = [1, 8, 24];

/// One history table column after its lamp: its key, its width column, its sort
/// column and whether its cells align at the end.
struct Spec {
    key: &'static str,
    column: Column,
    sort: HistorySortColumn,
    end: bool,
}

/// The table's columns, in the order of `HISTORY` after its lamp.
const SPECS: [Spec; 9] = [
    Spec {
        key: "name",
        column: Column::Name,
        sort: HistorySortColumn::Name,
        end: false,
    },
    Spec {
        key: "core_time",
        column: Column::CoreTime,
        sort: HistorySortColumn::CoreTime,
        end: true,
    },
    Spec {
        key: "share",
        column: Column::Share,
        sort: HistorySortColumn::Share,
        end: false,
    },
    Spec {
        key: "cpu_share",
        column: Column::CpuShare,
        sort: HistorySortColumn::CpuShare,
        end: true,
    },
    Spec {
        key: "gpu_time",
        column: Column::GpuTime,
        sort: HistorySortColumn::GpuTime,
        end: true,
    },
    Spec {
        key: "peak_memory",
        column: Column::PeakMemory,
        sort: HistorySortColumn::PeakMemory,
        end: true,
    },
    Spec {
        key: "peak_cpu",
        column: Column::PeakCpu,
        sort: HistorySortColumn::PeakCpu,
        end: true,
    },
    Spec {
        key: "disk_read",
        column: Column::DiskRead,
        sort: HistorySortColumn::DiskRead,
        end: true,
    },
    Spec {
        key: "disk_write",
        column: Column::DiskWrite,
        sort: HistorySortColumn::DiskWrite,
        end: true,
    },
];

/// The rows the table shows, already sorted, the process name of each and the peak
/// CPU each share bar draws.
#[derive(Default)]
struct Table {
    rows: DataTableRows,
    names: Vec<String>,
    peaks: Vec<f32>,
}

/// What the history view reads and writes: the key map moves the span, the metric,
/// the row and the moment through it. Copying it copies handles.
#[derive(Clone, Copy)]
pub struct HistoryState {
    /// The span in hours; `None` is LIVE.
    pub span: Signal<Option<usize>>,
    /// The metric the tape draws.
    pub metric: Signal<Metric>,
    sort: Signal<HistorySort>,
    /// The width the table has, in points.
    viewport: Signal<f32>,
    moment: Signal<Option<MomentSelection>>,
    loaded: Signal<Option<Arc<HistoryView>>>,
    /// Whether a read of the span on show has landed: the first one picks the
    /// newest moment, and a failed read does not make the next one the first.
    read_once: Signal<bool>,
    /// The last hour LIVE shows in its strip, read once a minute.
    live: Signal<Option<Arc<HistoryView>>>,
    detail: Signal<Option<Arc<MomentDetail>>>,
    table: Signal<Arc<Table>>,
    /// The process name of the table row the keyboard stands on.
    pub selected: Signal<Option<String>>,
    /// The row of the moment panel's ranking the keyboard stands on.
    pub moment_row: Signal<usize>,
}

impl HistoryState {
    /// Makes the state over the model's moment. Call it where a component is built.
    pub fn new(model: &AppModel) -> Self {
        let state = Self {
            span: signal(None),
            metric: signal(Metric::Cpu),
            sort: signal(HistorySort::default()),
            viewport: signal(0.0),
            moment: model.moment,
            loaded: signal_with(None, SignalEquals::Never),
            read_once: signal(false),
            live: signal_with(None, SignalEquals::Never),
            detail: signal_with(None, SignalEquals::Never),
            table: signal_with(Arc::new(Table::default()), SignalEquals::Never),
            selected: signal(None),
            moment_row: signal(0),
        };
        // A new moment starts its ranking at the top.
        let (moment, row) = (state.moment, state.moment_row);
        effect(move || {
            let _ = moment.get();
            row.set(0);
        });
        // A new span shows nothing of the old one until its own read lands: not its
        // tape, not its rows, and not a moment picked on another step.
        let (span, loaded, read_once) = (state.span, state.loaded, state.read_once);
        effect(move || {
            let hours = span.get().unwrap_or(1);
            loaded.set(None);
            read_once.set(false);
            let step = step_for(hours * 60);
            if moment
                .get_untracked()
                .is_some_and(|picked| picked.step != step)
            {
                moment.set(None);
            }
        });
        state
    }

    /// The V key: the next metric (a shown moment reads its detail again).
    pub fn next_metric(&self, model: &AppModel) {
        self.metric.update(|metric| *metric = metric.next());
        if self.moment.get_untracked().is_some() {
            model.wake();
        }
    }

    /// Left and right with no moment: the newest moment of the span.
    pub fn select_newest(&self) {
        let Some(view) = self.loaded.get_untracked() else {
            return;
        };
        if let Some(selection) = history::newest_moment(&view) {
            self.moment.set(Some(selection));
        }
    }

    /// Left and right with a moment: one step back or forward inside the span.
    /// False when the moment stays where it is (the end of the span).
    pub fn step_moment(&self, direction: i8) -> bool {
        let (Some(selection), Some(view)) =
            (self.moment.get_untracked(), self.loaded.get_untracked())
        else {
            return false;
        };
        let end = view.start_minute + view.columns.len() as u64;
        let next = history::step_moment(selection, direction, view.start_minute, end);
        if next == selection {
            return false;
        }
        self.moment.set(Some(next));
        true
    }

    /// The ranking the moment panel shows, for the metric on show.
    fn ranking(&self) -> Vec<(String, ProcessTotal, f64)> {
        let metric = self.metric.get();
        self.detail
            .get()
            .filter(|detail| Some(detail.selection) == self.moment.get())
            .map(|detail| detail.ranked(metric))
            .unwrap_or_default()
    }

    /// J and K with a moment: moves the ranking's row.
    pub fn move_moment_row(&self, down: bool) {
        let last = self.ranking().len().saturating_sub(1);
        self.moment_row.update(|row| {
            *row = if down {
                (*row + 1).min(last)
            } else {
                row.saturating_sub(1)
            };
        });
    }

    /// Return with a moment: opens the process of the ranking's row when it runs.
    pub fn open_moment_row(&self, model: &AppModel) {
        let ranking = self.ranking();
        let (Some((name, ..)), Some(snapshot)) = (
            ranking.get(self.moment_row.get_untracked()),
            model.snapshot.get_untracked(),
        ) else {
            return;
        };
        if let Some(process) = running_history_process(name, &snapshot.processes) {
            model.selected.set(Some(ProcessKey::from(process)));
        }
    }

    /// The table row the keyboard stands on: the selected name's row, else the first.
    fn row_index(&self) -> usize {
        let table = self.table.get_untracked();
        let selected = self.selected.get_untracked();
        selected
            .and_then(|name| table.names.iter().position(|n| *n == name))
            .unwrap_or(0)
    }

    /// J, K and the arrows in a span: moves the row the keyboard stands on.
    pub fn move_row(&self, down: bool) {
        let table = self.table.get_untracked();
        let current = self.row_index();
        let next = if down {
            (current + 1).min(table.names.len().saturating_sub(1))
        } else {
            current.saturating_sub(1)
        };
        if let Some(name) = table.names.get(next) {
            self.selected.set(Some(name.clone()));
        }
    }

    /// Return in a span: opens the process of the row the keyboard stands on.
    pub fn open_row(&self, model: &AppModel) {
        let row = self.row_index();
        select_row(model, *self, row as u32);
    }
}

/// Starts the reads of the store that keep `state`. Call it once, in the owner
/// of the app: the reads live as long as it does, whatever TSX shows.
pub(crate) fn follow(model: &AppModel, state: HistoryState, probe: Arc<Probe>) {
    follow_store(model, state, probe.span_reads.clone());
    follow_live(model, state);
    follow_moment(model, state);
    build_table(model, state, probe);
}

/// The small caps line of the I/O readout (totals and peaks; the mean of free space).
fn io_readout(metric: Metric, loaded: Option<&HistoryView>) -> String {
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

/// How many minutes one tape column holds for a span of `columns` minutes.
fn step_for(columns: usize) -> usize {
    if columns > 480 {
        10
    } else if columns > 60 {
        5
    } else {
        1
    }
}

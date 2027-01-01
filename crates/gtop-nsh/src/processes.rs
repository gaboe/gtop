//! S6: the process table and its search.
//!
//! [`ProcessTable`] holds the state (sort, search, column widths, the
//! viewport); [`ProcessTable::list`] is the table, and [`search_bar`] its search, which the
//! nav row of the history view holds. The table is
//! one header row and one NSH `list()`: the first ten rows are 30 pt tall and
//! the rest 22 pt, in the same list (plan E4). A row is made once per recycled
//! cell. The list is keyed by process, so a re-sort moves each row's cell with
//! its process and only the cells whose value changed get new text; a cell that
//! shows another process runs the bindings that read the row's data.
//!
//! Selection goes to `AppModel::selected`. Widths live in a local signal while a
//! drag runs and go through `AppModel::edit_settings` when it ends.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gtop_core::{ProcessInfo, Snapshot};
use gtop_model::{
    column_widths::{Column, Widths},
    command_display::CommandDisplay,
    format::tracked,
    model::{ProcessColumn, ProcessKey, Search, logical_cpu_count, process_order_by},
    palette::{CpuScale, MemoryMetric, Tokens},
    process_rows::{BLINK_CPU, RowTier, TOP_ROWS, row_tier},
};
use nsh_base::{HandleEdge, resize_handle};
use nsh_core::{
    AccessibilityState, Bounds, Color, Cursor, Points,
    element::{input, scroll},
    platform::Lifecycle,
    prelude::*,
};

use crate::{
    AppModel,
    glow::{self, Face},
    theme::{ARCHIVO_LABELS, JETBRAINS_MONO},
    vfd,
};

mod awake;
use awake::awake_rows;
mod view;
pub use view::*;
mod cells;
use cells::*;
mod command_cache;
pub use command_cache::CommandCache;
#[cfg(test)]
mod tests;

/// Height of the header row, in points.
pub const HEADER_HEIGHT: f32 = 29.0;
/// Height of the first [`TOP_ROWS`] rows.
pub const PRIORITY_HEIGHT: f32 = 30.0;
/// Height of every other row.
pub const ROW_HEIGHT: f32 = 22.0;
/// The bottom border of a row, in points.
const ROW_BORDER: f32 = 1.0;
/// The padding at each side of a cell, in points.
const CELL_PADDING: f32 = 10.0;
/// The space between the CPU bar and its text, in points.
const CPU_BAR_GAP: f32 = 8.0;
/// The placeholder of the search input.
pub const SEARCH_PLACEHOLDER: &str = "name, pid, command or port";
/// What the table says while the first sample is on its way.
pub const READING: &str = "Reading processes...";
/// What the table says when the search matches nothing.
pub const NO_MATCH: &str = "No process matches. Esc clears the search.";

/// The column the rows are ordered by, and the direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub column: ProcessColumn,
    pub descending: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self {
            column: ProcessColumn::Cpu,
            descending: true,
        }
    }
}

impl Sort {
    /// The sort after a press on the title of `column`: the same column flips,
    /// another one starts descending (ascending for PID and name).
    pub fn pressed(self, column: ProcessColumn) -> Self {
        let descending = if self.column == column {
            !self.descending
        } else {
            column != ProcessColumn::Pid && column != ProcessColumn::Name
        };
        Self { column, descending }
    }
}

/// The columns the table shows: the compact layout, beside a panel, drops the
/// user and the command.
pub fn columns(compact: bool) -> Vec<ProcessColumn> {
    ProcessColumn::ALL
        .into_iter()
        .filter(|c| !compact || !matches!(c, ProcessColumn::User | ProcessColumn::Command))
        .collect()
}

/// The height of the row at `row`.
pub fn row_height(row: usize) -> f32 {
    match row_tier(row) {
        RowTier::Priority => PRIORITY_HEIGHT,
        RowTier::Remaining => ROW_HEIGHT,
    }
}

/// How many segments a CPU meter has, its width and its height, by tier.
pub fn meter(tier: RowTier) -> (usize, f32, f32) {
    match tier {
        RowTier::Priority => (18, 78.0, 12.0),
        RowTier::Remaining => (14, 69.0, 8.0),
    }
}

/// Whether a row of `order` is hot enough to blink its lamp.
pub fn has_blinking_lamp(processes: &[ProcessInfo], order: &[usize]) -> bool {
    order
        .iter()
        .any(|&index| processes[index].cpu_usage > BLINK_CPU)
}

/// The column widths for the viewport: the columns shown, in points.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    columns: Vec<(ProcessColumn, f32)>,
}

impl Layout {
    pub fn new(compact: bool, widths: &Widths, viewport: f32) -> Self {
        let shown = columns(compact);
        let computed = widths.compute(
            &shown.iter().copied().map(Column::from).collect::<Vec<_>>(),
            viewport,
        );
        Self {
            columns: shown.into_iter().zip(computed).collect(),
        }
    }

    /// The width of `column`, 0 while it is not shown.
    pub fn width(&self, column: ProcessColumn) -> f32 {
        self.columns
            .iter()
            .find(|(shown, _)| *shown == column)
            .map_or(0.0, |(_, width)| *width)
    }

    pub fn shows(&self, column: ProcessColumn) -> bool {
        self.columns.iter().any(|(shown, _)| *shown == column)
    }

    /// The width of the table, borders included.
    pub fn total(&self) -> f32 {
        self.columns.iter().map(|(_, width)| width).sum::<f32>() + 2.0
    }
}

/// What one row shows, made from the process at its position: a row's cells
/// read this, so a tick that changes nothing of it changes nothing on screen.
#[derive(Clone, Debug, PartialEq)]
pub struct RowData {
    pub key: ProcessKey,
    pub tier: RowTier,
    /// The CPU as the bar and the lamp show it ([`vfd::cpu_shown`]), so that a
    /// change they cannot show changes nothing here.
    pub cpu: f32,
    pub culprit: bool,
    /// The text of each column, in [`ProcessColumn::ALL`] order.
    pub texts: Vec<String>,
    /// The COMMAND cell's program, arguments and origin; none while the column
    /// is hidden, which is when nothing reads it.
    pub command: Option<Arc<CommandDisplay>>,
    pub label: String,
}

impl RowData {
    pub fn new(
        row: usize,
        process: &ProcessInfo,
        logical_cpus: usize,
        scale: CpuScale,
        memory: MemoryMetric,
        command: Option<Arc<CommandDisplay>>,
    ) -> Self {
        let text = |column: ProcessColumn| column.text(process, logical_cpus, scale, memory);
        let tier = row_tier(row);
        Self {
            key: ProcessKey::from(process),
            tier,
            cpu: vfd::cpu_shown(process.cpu_usage, meter(tier).0),
            culprit: process.cpu_usage > 100. && row < 4,
            texts: ProcessColumn::ALL.into_iter().map(text).collect(),
            command,
            label: format!(
                "{} PID {} CPU {}% memory {} ports {}",
                process.name,
                process.pid,
                text(ProcessColumn::Cpu),
                text(ProcessColumn::Memory),
                text(ProcessColumn::Ports),
            ),
        }
    }

    fn text(&self, column: ProcessColumn) -> &str {
        &self.texts[column as usize]
    }
}

/// Two presses on the same edge within this time are a double press.
const DOUBLE_PRESS: Duration = Duration::from_millis(500);

/// A column edge that is held: where the column started, and whether the
/// pointer has moved it.
#[derive(Clone, Copy, PartialEq)]
struct Resize {
    column: Column,
    start: f32,
    moved: bool,
}

/// The state of the table and the search. Cloning copies handles.
#[derive(Clone)]
pub struct ProcessTable {
    model: AppModel,
    /// The sort of the rows.
    pub sort: Signal<Sort>,
    /// The text of the search input.
    pub query: Signal<String>,
    /// Whether the compact layout shows (a panel is open beside the table).
    pub compact: Signal<bool>,
    /// The row the keyboard keeps its place at, as the GPUI table's selection: it
    /// follows the selected process, and J and K move it with no panel opening.
    pub cursor: Signal<Option<ProcessKey>>,
    /// Whether the search input has the keyboard focus.
    pub search_focused: Signal<bool>,
    search_input: ElementRef,
    rows_list: ElementRef,
    search: Signal<Rc<Search>>,
    widths: Signal<Widths>,
    viewport: Signal<f32>,
    resizing: Signal<Option<Resize>>,
    grabbed: Signal<Option<(Column, Instant)>>,
    blink: Signal<bool>,
    order: Memo<Vec<usize>>,
    layout: Memo<Layout>,
    commands: Rc<RefCell<CommandCache>>,
}

impl ProcessTable {
    /// Makes the state from the model; call it where a component is built
    /// (its memos and its blink task belong to the current owner).
    pub fn new(model: &AppModel) -> Self {
        let sort = signal(Sort::default());
        let query = signal(String::new());
        let compact = signal(false);
        let search = signal_with(Rc::new(Search::default()), SignalEquals::Never);
        let widths = signal(model.settings.with_untracked(|s| s.process_widths.clone()));
        let viewport = signal(0.0_f32);
        let snapshot = model.snapshot;
        let settings = model.settings;
        let commands = model.commands.clone();
        let sorted = commands.clone();
        let sorted_by_command = Cell::new(false);
        let order = computed(move || {
            let column = sort.get().column;
            // The displays of the rows out of view were made for the COMMAND sort
            // only: leaving it gives them back.
            if sorted_by_command.replace(column == ProcessColumn::Command)
                && column != ProcessColumn::Command
            {
                sorted.borrow_mut().clear();
            }
            snapshot.with(|snapshot| {
                snapshot.as_ref().map_or_else(Vec::new, |snapshot| {
                    process_order_by(
                        &snapshot.processes,
                        &search.get(),
                        column,
                        sort.get().descending,
                        settings.with(|s| s.memory),
                        &mut |process| sorted.borrow_mut().display(process),
                    )
                })
            })
        });
        let layout = computed(move || Layout::new(compact.get(), &widths.get(), viewport.get()));
        let cursor = signal(None);
        let selected = model.selected;
        effect(move || {
            if let Some(key) = selected.get() {
                cursor.set(Some(key));
            }
        });
        let table = Self {
            model: model.clone(),
            sort,
            query,
            compact,
            cursor,
            search_focused: signal(false),
            search_input: element_ref(),
            rows_list: element_ref(),
            search,
            widths,
            viewport,
            resizing: signal(None),
            grabbed: signal(None),
            blink: signal(false),
            order,
            layout,
            commands,
        };
        table.start_blink();
        table
    }

    /// The lamps of rows above [`BLINK_CPU`] flip once a second; with none of them
    /// in the list, or while the app is in the background, there is no timer.
    fn start_blink(&self) {
        let (snapshot, order, blink) = (self.model.snapshot, self.order, self.blink);
        let blinking = computed(move || {
            if lifecycle() == Lifecycle::Background {
                return false;
            }
            snapshot.with(|snapshot| {
                snapshot.as_ref().is_some_and(|snapshot| {
                    order.with(|order| has_blinking_lamp(&snapshot.processes, order))
                })
            })
        });
        effect(move || {
            if blinking.get() {
                spawn(async move {
                    while blinking.get_untracked() {
                        timer(Duration::from_secs(1)).await;
                        blink.update(|on| *on = !*on);
                    }
                });
            }
        });
    }

    fn snapshot(&self) -> Option<Arc<Snapshot>> {
        self.model.snapshot.get()
    }

    /// The process at row `row`, subscribing the running computation.
    fn row_data(&self, row: usize) -> Option<RowData> {
        let snapshot = self.snapshot()?;
        let index = self.order.with(|order| order.get(row).copied())?;
        let (scale, memory) = self.model.settings.with(|s| (s.cpu_scale, s.memory));
        let process = &snapshot.processes[index];
        // The COMMAND column is not shown beside a panel: no display is made then.
        let command = (!self.compact.get()).then(|| self.commands.borrow_mut().display(process));
        Some(RowData::new(
            row,
            process,
            logical_cpu_count(Some(&snapshot)),
            scale,
            memory,
            command,
        ))
    }

    /// How many rows the list has.
    pub fn len(&self) -> usize {
        self.order.with(Vec::len)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The key of the process at `row`, subscribing the running computation: the
    /// list reads it to follow each row's process through a re-sort.
    pub fn key_at(&self, row: usize) -> Option<ProcessKey> {
        let snapshot = self.model.snapshot.get()?;
        let index = self.order.with(|order| order.get(row).copied())?;
        Some(ProcessKey::from(&snapshot.processes[index]))
    }

    /// The row of the selected process, if the list holds it.
    pub fn selected_row(&self) -> Option<usize> {
        let key = self.model.selected.get_untracked()?;
        (0..self.order.with_untracked(Vec::len)).find(|&row| self.key_at(row) == Some(key))
    }

    /// Selects the process at `row`. As GPUI's select, it first closes the settings
    /// panel, the disk explorer and the history moment, so the details show alone.
    pub fn select(&self, row: usize) {
        if let Some(key) = self.key_at(row) {
            batch(|| {
                self.model.palette_open.set(false);
                self.model.moment.set(None);
            });
            untracked(|| crate::disk::explorer().close());
            self.model.selected.set(Some(key));
        }
    }

    /// The row of the cursor; 0 when it holds none or its process left the list.
    fn cursor_row(&self) -> usize {
        let key = self.cursor.get_untracked();
        (0..self.len())
            .find(|&row| key.is_some() && self.key_at(row) == key)
            .unwrap_or(0)
    }

    /// J, K and the arrows: moves the cursor one row (`down` or up), keeps it in
    /// view, and, while the details panel shows, points the panel at the row.
    pub fn move_cursor(&self, down: bool) {
        let current = self.cursor_row();
        let next = if down {
            (current + 1).min(self.len().saturating_sub(1))
        } else {
            current.saturating_sub(1)
        };
        let Some(key) = self.key_at(next) else {
            return;
        };
        self.cursor.set(Some(key));
        if next >= TOP_ROWS {
            self.rows_list
                .scroll_to_index(next as u32, Percentage(0.0), Points::ZERO, false);
        } else {
            self.rows_list.scroll_to_offset(Points::ZERO, false);
        }
        if self.model.selected.get_untracked().is_some() {
            self.model.selected.set(Some(key));
        }
    }

    /// The process the keyboard acts on, as GPUI's `action_target` picks it: the
    /// cursor, else the first row.
    pub fn cursor_or_first(&self) -> Option<ProcessKey> {
        self.cursor.get_untracked().or_else(|| self.key_at(0))
    }

    /// C, M, G and P: orders the rows by `column`, P ascending and the others
    /// descending.
    pub fn sort_to(&self, column: ProcessColumn) {
        self.sort.set(Sort {
            column,
            descending: column != ProcessColumn::Pid,
        });
    }

    /// The slash key: puts the keyboard in the search input.
    pub fn focus_search(&self) {
        self.search_input.focus();
    }

    /// A press on the title of `column`.
    pub fn sort_by(&self, column: ProcessColumn) {
        self.sort.update(|sort| *sort = sort.pressed(column));
    }

    /// Filters the rows by `text`. The selection stays when its process still
    /// matches, else it clears; a port term asks the sampler for ports.
    pub fn set_search(&self, text: &str) {
        let parsed = Search::new(text);
        let needs_ports = parsed.needs_ports();
        let changed_ports = self.model.needs_ports.get_untracked() != needs_ports;
        let selected = self.model.selected.get_untracked();
        let cursor = self.cursor.get_untracked();
        let sort = self.sort.get_untracked();
        let snapshot = self.model.snapshot.get_untracked();
        let matches = |key: Option<ProcessKey>| {
            let (Some(key), Some(snapshot)) = (key, snapshot.as_ref()) else {
                return false;
            };
            process_order_by(
                &snapshot.processes,
                &parsed,
                sort.column,
                sort.descending,
                self.model.settings.with_untracked(|s| s.memory),
                &mut |process| self.commands.borrow_mut().display(process),
            )
            .into_iter()
            .any(|i| ProcessKey::from(&snapshot.processes[i]) == key)
        };
        let (keep_selected, keep_cursor) = (matches(selected), matches(cursor));
        batch(|| {
            self.query.set(text.to_owned());
            self.search.set(Rc::new(parsed));
            if selected.is_some() && !keep_selected {
                self.model.selected.set(None);
            }
            if cursor.is_some() && !keep_cursor {
                self.cursor.set(None);
            }
            self.model.needs_ports.set(needs_ports);
        });
        if changed_ports {
            self.model.wake();
        }
    }

    pub fn clear_search(&self) {
        self.set_search("");
    }

    /// The width of `column`, 0 while it is not shown.
    pub fn width(&self, column: ProcessColumn) -> f32 {
        self.layout.with(|layout| layout.width(column))
    }

    /// Gives `column` `width` points (the least it may have still holds). A
    /// finished change (`commit`) is saved with the settings.
    pub fn set_width(&self, column: ProcessColumn, width: f32, commit: bool) {
        self.widths
            .update(|widths| widths.set(Column::from(column), width));
        if commit {
            self.save_widths();
        }
    }

    /// Back to the default width of `column`, saved.
    pub fn reset_width(&self, column: ProcessColumn) {
        self.resizing.set(None);
        self.widths
            .update(|widths| widths.reset(Column::from(column)));
        self.save_widths();
    }

    fn save_widths(&self) {
        let widths = self.widths.get_untracked();
        self.model
            .edit_settings(move |settings| settings.process_widths = widths);
    }

    /// The pointer went down on the edge of `column`: a second press within
    /// [`DOUBLE_PRESS`] gives the column its default width back. The press itself
    /// moves nothing: a width changes only when the pointer moves.
    fn grab_edge(&self, column: ProcessColumn) {
        let now = Instant::now();
        let before = self.grabbed.get_untracked();
        if before.is_some_and(|(c, at)| {
            c == Column::from(column) && now.duration_since(at) < DOUBLE_PRESS
        }) {
            self.grabbed.set(None);
            self.reset_width(column);
            return;
        }
        self.grabbed.set(Some((Column::from(column), now)));
        let start = self.layout.with_untracked(|layout| layout.width(column));
        self.resizing.set(Some(Resize {
            column: Column::from(column),
            start,
            moved: false,
        }));
    }

    /// The pointer moved `offset` points from where the edge was grabbed.
    fn drag_edge(&self, column: ProcessColumn, offset: f32) {
        let Some(resize) = self
            .resizing
            .get_untracked()
            .filter(|r| r.column == Column::from(column))
        else {
            return;
        };
        self.resizing.set(Some(Resize {
            moved: true,
            ..resize
        }));
        self.set_width(column, resize.start + offset, false);
    }

    /// The pointer let the edge go `offset` points from where it grabbed it.
    fn release_edge(&self, column: ProcessColumn, offset: f32) {
        let Some(resize) = self
            .resizing
            .get_untracked()
            .filter(|r| r.column == Column::from(column))
        else {
            return;
        };
        self.resizing.set(None);
        if resize.moved {
            self.set_width(column, resize.start + offset, true);
        }
    }

    /// The table without its search bar.
    pub fn list(&self) -> View {
        view()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .flex_col()
            .child(table(self))
    }
}

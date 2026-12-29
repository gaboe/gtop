//! The history table.

use super::*;
use crate::glow::{self, Face};

/// The history table: sortable columns, resizable by their edges, the CPU bar
/// in the share column.
pub(super) fn history_table(model: &AppModel, state: HistoryState, t: &Tokens) -> impl IntoElement {
    let t = *t;
    let settings = model.settings;
    let (edit, pick) = (model.clone(), model.clone());
    view()
        .test_id("history-table")
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .border_1()
        .border_color(rgb(t.rule))
        .on_layout(move |frame: &Bounds<Points>| state.viewport.set(frame.size.width.0))
        .child(
            data_table()
                .flex_1()
                .row_height(Points(22.0))
                .header_height(Some(Points(29.0)))
                .columns(move || {
                    let viewport = state.viewport.get();
                    let widths = settings.get().history_widths;
                    columns(&column_widths(&widths, viewport))
                })
                .data(move || state.table.get().rows.clone())
                .sort(move || {
                    let sort = state.sort.get();
                    let key = SPECS.iter().find(|spec| spec.sort == sort.column)?.key;
                    let mut current = DataTableSort::default();
                    current.key = key.into();
                    current.direction = match sort.direction {
                        SortDirection::Ascending => DataTableSortDirection::Ascending,
                        SortDirection::Descending => DataTableSortDirection::Descending,
                    };
                    Some(current)
                })
                .on_sort_change(move |next: &Option<DataTableSort>| {
                    // The table cycles ascending, descending, then none. Each step
                    // is a click on the sort's column, as GPUI's click: the same
                    // column turns its direction, another column takes its default.
                    // A none step comes from a press on the descending column.
                    let column = match next {
                        Some(next) => match spec_for(&next.key) {
                            Some(spec) => spec.sort,
                            None => return,
                        },
                        None => state.sort.get_untracked().column,
                    };
                    // As GPUI's header click: with no selected row shown, the row
                    // first in the order before this click takes the selection.
                    let rows = state.table.get_untracked();
                    let shown = state
                        .selected
                        .get_untracked()
                        .is_some_and(|name| rows.names.contains(&name));
                    if !shown {
                        state.selected.set(rows.names.first().cloned());
                    }
                    state.sort.update(|sort| sort.click(column));
                })
                .styles(table_styles(&t))
                .selection(move || {
                    let table = state.table.get();
                    if table.names.is_empty() {
                        return None;
                    }
                    // As GPUI's table: with no selected row shown, the first row is.
                    let row = state
                        .selected
                        .get()
                        .and_then(|name| table.names.iter().position(|n| *n == name))
                        .unwrap_or(0);
                    let mut selection = DataTableSelection::default();
                    selection.row = Some(row as u32);
                    Some(selection)
                })
                .on_row_press(move |press: &DataTablePress| select_row(&pick, state, press.row))
                .on_column_resize(move |event: &DataTableEvent| {
                    let DataTableEvent::ColumnResize(key, width) = event else {
                        return;
                    };
                    let Some(spec) = spec_for(key) else {
                        return;
                    };
                    let width = width.0;
                    edit.edit_settings(|settings| settings.history_widths.set(spec.column, width));
                })
                .render_cell(move |cell: &DataTableCell| {
                    if &*cell.key == "share" {
                        let peak = state
                            .table
                            .get_untracked()
                            .peaks
                            .get(cell.row as usize)
                            .copied()
                            .unwrap_or(0.0);
                        let width = column_widths(
                            &settings.get_untracked().history_widths,
                            state.viewport.get_untracked(),
                        )[2];
                        let bar = (width - 20.0).clamp(0.0, 120.0);
                        return vfd::cpu_segments(peak, 30, bar, 8.0, &t).into_element();
                    }
                    if &*cell.key == "lamp" {
                        return view()
                            .flex_row()
                            .items_center()
                            .pl(px(10.0))
                            .child(
                                vfd::lamp(t.base.led, cell.row < 3, &t)
                                    .w(px(7.0))
                                    .h(px(12.0)),
                            )
                            .into_element();
                    }
                    let lit = row_lit(state, cell.row);
                    let end = spec_for(&cell.key).is_some_and(|spec| spec.end);
                    let shown = if lit {
                        glow::text(cell.text.clone(), Face::Mono, false, &t)
                            .text_color(rgb(t.base.led))
                    } else {
                        text(cell.text.clone()).text_color(rgb(t.ink_row))
                    };
                    let shown = shown
                        .font_family(theme::JETBRAINS_MONO)
                        .text_size(px(12.0))
                        .whitespace_nowrap()
                        .truncate()
                        .min_w(px(0.0));
                    // The numbers sit at the right, under titles that sit there too, and end
                    // clear of the next column, whose bars start at its left edge.
                    if end {
                        view()
                            .test_id(&format!("history-cell-{}", cell.key))
                            .flex_row()
                            .justify_end()
                            .pr(px(8.0))
                            .child(shown)
                            .into_element()
                    } else {
                        shown.into_element()
                    }
                })
                .accessibility_label(Some("Process history".into())),
        )
}

/// Whether a row shows lit, as GPUI: the first three rows and the row the keyboard
/// stands on.
fn row_lit(state: HistoryState, row: u32) -> bool {
    row < 3
        || state
            .selected
            .get_untracked()
            .is_some_and(|name| state.table.get_untracked().names.get(row as usize) == Some(&name))
}

/// The table's part styles: the selected row takes the plate2 look of GPUI's rows.
pub(super) fn table_styles(t: &Tokens) -> DataTableStyles {
    let mut styles = DataTableStyles::default();
    styles.row_selected = Some(PartStyle(
        StyleRefinement::default().bg(rgb(t.plate2)).into(),
    ));
    // The titles are the LIVE table's: Archivo Labels 10 bold, tracked (the title
    // text carries the tracking), dim, and the sorted column lit.
    styles.header_cell = Some(PartStyle(
        StyleRefinement::default()
            .font_family(theme::ARCHIVO_LABELS)
            .font_weight(FontWeight::BOLD)
            .text_size(px(10.0))
            .text_color(rgb(t.silk_dim))
            .into(),
    ));
    styles.header_cell_sorted = Some(PartStyle(
        StyleRefinement::default()
            .text_color(rgb(t.base.led))
            .into(),
    ));
    styles
}

/// A press on a row of the table opens the details of the process that runs under
/// its name, as the GPUI app does; the name of an exited process only marks the row.
pub(super) fn select_row(model: &AppModel, state: HistoryState, row: u32) {
    let name = state.table.get_untracked().names.get(row as usize).cloned();
    if let Some(name) = &name {
        state.selected.set(Some(name.clone()));
    }
    let (Some(name), Some(snapshot)) = (name, model.snapshot.get_untracked()) else {
        return;
    };
    if let HistoryRowAction::OpenDetail(key) = history_row_action(&name, &snapshot.processes) {
        // As a LIVE row (GPUI's `select`): the details show alone, so the settings,
        // the moment and the disk explorer close first.
        batch(|| {
            model.palette_open.set(false);
            model.moment.set(None);
        });
        untracked(|| crate::disk::explorer().close());
        model.selected.set(Some(key));
    }
}

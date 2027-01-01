//! The process table view: search bar, header and rows.

use std::ops::Range;

use super::*;

/// The process table with its search, for a view of its own.
pub fn processes(model: &AppModel) -> impl IntoElement + use<> {
    let table = ProcessTable::new(model);
    view()
        .test_id("processes")
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .gap(px(8.0))
        .child(search_bar(&table))
        .child(table.list())
}

/// The search bar: FIND, the input and its clear button.
pub fn search_bar(table: &ProcessTable) -> View {
    let tokens = table.model.tokens;
    let (query, change, clear) = (table.query, table.clone(), table.clone());
    let (focused, focus_input, escape) = (table.search_focused, table.search_input, table.clone());
    view()
        .test_id("search-bar")
        .flex_row()
        .flex_none()
        .items_center()
        // GPUI's FIND box: a 32 point input and its 1 point borders.
        .h(px(34.0))
        .px(px(12.0))
        .gap(px(10.0))
        .border_1()
        .bg(move || rgb(tokens.with(|t| t.well)))
        .border_color(move || rgb(tokens.with(|t| t.rule)))
        .child(
            text("F\u{200a}I\u{200a}N\u{200a}D")
                .font_family(ARCHIVO_LABELS)
                .text_size(px(10.0))
                .font_weight(FontWeight::BOLD)
                .text_color(move || rgb(tokens.with(|t| t.silk_dim))),
        )
        .child(
            input()
                .test_id("search")
                .flex_1()
                .font_family(JETBRAINS_MONO)
                .text_size(px(14.0))
                .text_color(move || rgb(tokens.with(|t| t.base.silk)))
                .placeholder(SEARCH_PLACEHOLDER)
                .value(move || query.get())
                .element_ref(&focus_input)
                .on_focus(move || focused.set(true))
                .on_blur(move || focused.set(false))
                .on_key_press(move |key: &str| match key {
                    // GPUI: Escape in the search clears it and takes a fresh
                    // sample; Return hands the keys back to the table.
                    "Escape" => {
                        escape.clear_search();
                        escape.cursor.set(None);
                        focus_input.blur();
                        escape.model.wake();
                    }
                    "Enter" => focus_input.blur(),
                    _ => {}
                })
                .on_change(move |text: &str| change.set_search(text)),
        )
        .child(when(
            move || !query.get().is_empty(),
            move || {
                let clear = clear.clone();
                view()
                    .test_id("search-clear")
                    .role(AccessibilityRole::Button)
                    .label("Clear the search")
                    .px(px(6.0))
                    .on_press(move || clear.clear_search())
                    .child(text("\u{00d7}").text_color(move || rgb(tokens.with(|t| t.silk_dim))))
            },
        ))
}

pub(super) fn table(table: &ProcessTable) -> View {
    let tokens = table.model.tokens;
    let (layout, viewport) = (table.layout, table.viewport);
    let body = view()
        .test_id("process-table")
        .role(AccessibilityRole::Table)
        .flex_col()
        .h_full()
        .flex_none()
        .overflow_hidden()
        .border_1()
        .style_with(move |s| s.w(px(layout.with(Layout::total))))
        .border_color(move || rgb(tokens.with(|t| t.well_rule)))
        .child(header(table))
        .child(rows(table));
    view().flex_1().min_w(px(0.0)).min_h(px(0.0)).child(
        scroll()
            .horizontal()
            .size_full()
            .on_layout(move |bounds: &Bounds<Points>| {
                let width = (bounds.size.width.0 - 2.0).max(0.0);
                if (viewport.get_untracked() - width).abs() > 0.5 {
                    viewport.set(width);
                }
            })
            .child(body),
    )
}

pub(super) fn header(table: &ProcessTable) -> View {
    let tokens = table.model.tokens;
    view()
        .test_id("process-header")
        .flex_row()
        .flex_none()
        .h(px(HEADER_HEIGHT))
        .border_b_1()
        .bg(move || rgb(tokens.with(|t| t.table_head)))
        .border_color(move || rgb(tokens.with(|t| t.rule_hi)))
        .children(ProcessColumn::ALL.map(|column| {
            let table = table.clone();
            let layout = table.layout;
            when(
                move || layout.with(|l| l.shows(column)),
                move || header_cell(&table, column),
            )
        }))
}

pub(super) fn header_cell(table: &ProcessTable, column: ProcessColumn) -> View {
    let (tokens, layout, sort) = (table.model.tokens, table.layout, table.sort);
    let selected = move || sort.with(|s| s.column == column);
    let press = table.clone();
    let cell = view()
        .test_id(&format!("header-{}", column_id(column)))
        .role(AccessibilityRole::ColumnHeader)
        .relative()
        .flex_none()
        .px(px(10.0))
        .py(px(7.0))
        .style_with(move |s| s.w(px(layout.with(|l| l.width(column)))))
        .cursor(Cursor::Pointer)
        .on_press(move || {
            press.search_input.blur();
            press.sort_by(column);
        })
        .child(
            text(move || {
                let arrow = match sort.get() {
                    Sort {
                        column: c,
                        descending,
                    } if c == column => {
                        if descending {
                            " \u{25bc}"
                        } else {
                            " \u{25b2}"
                        }
                    }
                    _ => "",
                };
                tracked(format!("{}{arrow}", column.label().to_uppercase()))
            })
            .font_family(ARCHIVO_LABELS)
            .font_weight(FontWeight::BOLD)
            .text_size(px(10.0))
            .whitespace_nowrap()
            .truncate()
            .text_color(move || {
                let t = tokens.get();
                rgb(if selected() { t.base.led } else { t.silk_dim })
            }),
        );
    if column == ProcessColumn::Lamp {
        return cell;
    }
    cell.child(column_handle(table, column))
}

/// The band at the trailing edge of a title that a drag resizes the column
/// with. The band takes the pointer's presses (they start a drag), so a double
/// press is two grabs; see [`ProcessTable::grab_edge`].
pub(super) fn column_handle(table: &ProcessTable, column: ProcessColumn) -> impl IntoElement {
    let (start, drag, end) = (table.clone(), table.clone(), table.clone());
    view()
        .test_id(&format!("resize-{}", column_id(column)))
        // A press on the edge without a move belongs to the edge, else the title under it sorts the table.
        // PressDown adds no button role or focus stop.
        .on_press_down(|| {})
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .w(px(7.0))
        .child(
            resize_handle()
                .edge(HandleEdge::Trailing)
                .on_drag_start(move || start.grab_edge(column))
                .on_drag_move(move |offset: &Points| drag.drag_edge(column, offset.0))
                .on_drag_end(move |offset: &Points| end.release_edge(column, offset.0))
                .child(
                    view()
                        .absolute()
                        .top(px(5.0))
                        .bottom(px(5.0))
                        .right_0()
                        .w(px(1.0))
                        .bg(rgba(0x8888_8880)),
                ),
        )
}

/// The lowercase name of a column, for ids.
pub fn column_id(column: ProcessColumn) -> &'static str {
    match column {
        ProcessColumn::Lamp => "lamp",
        ProcessColumn::Name => "name",
        ProcessColumn::Pid => "pid",
        ProcessColumn::User => "user",
        ProcessColumn::Cpu => "cpu",
        ProcessColumn::Memory => "memory",
        ProcessColumn::Age => "age",
        ProcessColumn::Gpu => "gpu",
        ProcessColumn::Ports => "ports",
        ProcessColumn::Command => "command",
    }
}

pub(super) fn rows(table: &ProcessTable) -> impl IntoElement {
    let (order, snapshot, tokens) = (table.order, table.model.snapshot, table.model.tokens);
    let row_table = table.clone();
    let count = table.clone();
    let keyed = table.clone();
    let rows_list = table.rows_list;
    // The rows the list shows. A list made again, as after a history span, starts anew.
    let viewable = signal(None);
    let awake = computed(move || awake_rows(viewable.get()));
    view().flex_1().min_h(px(0.0)).child(
        list(move || count.len(), move |at| row(&row_table, awake, at))
            .key_at(move |row| keyed.key_at(row))
            .element_ref(&rows_list)
            .test_id("process-rows")
            .estimated_item_size(px(ROW_HEIGHT))
            .size_full()
            .on_viewable_items_change(move |items: &ViewableItems| viewable.set(items.viewable))
            .empty(
                text(move || {
                    if snapshot.with(Option::is_none) {
                        READING
                    } else if order.with(Vec::is_empty) {
                        NO_MATCH
                    } else {
                        ""
                    }
                })
                .p_4()
                .text_color(move || rgb(tokens.with(|t| t.base.silk))),
            ),
    )
}

pub(super) fn row(table: &ProcessTable, awake: Memo<Range<usize>>, at: Position) -> View {
    let (tokens, layout, blink) = (table.model.tokens, table.layout, table.blink);
    let data_table = table.clone();
    let awake = computed(move || awake.with(|rows| rows.contains(&at.index())));
    // What the row showed last: it keeps that while it sleeps (see `awake`).
    let last = RefCell::new(None::<Rc<RowData>>);
    let data = computed(move || {
        // The index is read once and first. That brings the list up to date, which lets
        // this row go when its process ended: NSH unwinds out of a second read
        // of the index then.
        let index = at.index();
        let awake = awake.try_get()?;
        if !awake
            && let Some(last) = last.borrow().clone()
            && data_table.key_at(index) == Some(last.key)
        {
            return Some(last);
        }
        let data = data_table.row_data(index).map(Rc::new);
        last.replace(data.clone());
        data
    });
    let look = computed(move || data.with(|d| RowLook::of(d.as_deref())));
    let selected_key = table.cursor;
    let selected = computed(move || {
        let key = data.with(|d| d.as_ref().map(|d| d.key));
        key.is_some() && selected_key.get() == key
    });
    let press = table.clone();
    let cells = ProcessColumn::ALL.map(|column| {
        let cell = RowCell {
            tokens,
            layout,
            blink,
            data,
            look,
            selected,
            column,
        };
        when(
            move || layout.with(|l| l.shows(column)),
            move || cell.view(),
        )
    });
    view()
        .role(AccessibilityRole::Row)
        .label(move || data.with(|d| d.as_ref().map(|d| d.label.clone()).unwrap_or_default()))
        .accessibility_state(move || AccessibilityState {
            selected: selected.get(),
            ..Default::default()
        })
        .flex_row()
        .items_center()
        .w_full()
        .border_b_1()
        .relative()
        .style_with(move |s| s.h(px(row_height(at.index()))))
        .bg(move || rgb(tokens.with(|t| if selected.get() { t.selection } else { t.table })))
        .border_color(move || rgb(tokens.with(|t| t.row_rule)))
        .cursor(Cursor::Pointer)
        .on_press(move || press.select(at.index()))
        .children(cells)
        .child(
            // The rule between the first ten rows and the rest.
            view()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(1.0))
                .bg(move || {
                    if at.index() == TOP_ROWS {
                        rgb(tokens.with(|t| t.rule_hi))
                    } else {
                        Color::TRANSPARENT.into()
                    }
                }),
        )
}

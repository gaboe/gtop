//! Span switch, follow tasks and table data of the history view.

use super::*;

/// The LIVE, 1 H, 8 H and 24 H buttons, and the button of the settings panel, as
/// high as the others with the same frame and label.
pub(super) fn span_switch(state: HistoryState, model: &AppModel, search: View) -> View {
    let tokens = model.tokens;
    let settings = model.clone();
    let mut row = view().flex_row().w_full().gap(px(6.0));
    let spans = std::iter::once(("LIVE", None)).chain(SPANS.map(|h| (span_label(h), Some(h))));
    for (name, hours) in spans {
        row = row.child(
            span_button(
                name,
                tokens,
                move || state.span.get() == hours,
                move || state.span.set(hours),
            )
            .test_id(&match hours {
                None => "view-live".to_owned(),
                Some(hours) => format!("view-{hours}h"),
            }),
        );
    }
    let (paused, flip) = (model.paused, model.clone());
    let t = tokens.get();
    let lamp_color = if paused.get() { t.base.hot } else { t.base.ok };
    let pause = view()
        .test_id("pause")
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(7.0))
        .bg(rgb(t.base.plate))
        .border_1()
        .border_color(rgb(t.rule))
        .cursor_pointer()
        .on_press(move || {
            flip.paused.update(|paused| *paused = !*paused);
            flip.wake();
        })
        .child(vfd::lamp(lamp_color, true, &t))
        .child(vfd::label(
            if paused.get() { "PAUSED" } else { "RUNNING" },
            tokens,
        ));
    row.child(view().flex_1().min_w(px(0.0)).child(search))
        .child(pause)
        .child(
            view()
                .test_id("settings")
                .flex_row()
                .items_center()
                .px(px(12.0))
                .py(px(7.0))
                .bg(rgb(t.base.plate))
                .border_1()
                .border_color(rgb(t.rule))
                .cursor_pointer()
                .hover(move |style| style.bg(move || rgb(tokens.get().plate2)))
                .on_press(move || settings.toggle_palette())
                .child(vfd::label("SETTINGS · S", tokens)),
        )
}

pub(super) fn span_label(hours: usize) -> &'static str {
    match hours {
        1 => "1 H",
        8 => "8 H",
        _ => "24 H",
    }
}

/// A span button of the nav row, as GPUI draws it: a lamp lit while the span
/// shows, then the label. Active, it fills in plate2 with the bright rule and the
/// silk label; inactive, the label is the dim silk.
pub(super) fn span_button(
    name: &str,
    tokens: Signal<Tokens>,
    active: impl Fn() -> bool + Clone + 'static,
    press: impl Fn() + 'static,
) -> View {
    let (border_on, bg_on, lamp_on, label_on) =
        (active.clone(), active.clone(), active.clone(), active);
    view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(7.0))
        .border_1()
        .border_color(move || {
            let t = tokens.get();
            rgb(if border_on() { t.rule_hi } else { t.rule })
        })
        .bg(move || {
            let t = tokens.get();
            rgb(if bg_on() { t.plate2 } else { t.base.plate })
        })
        .cursor_pointer()
        .on_press(press)
        .child(dynamic(move || {
            let t = tokens.get();
            vfd::lamp(t.base.ok, lamp_on(), &t)
        }))
        .child(vfd::label(name, tokens).text_color(move || {
            let t = tokens.get();
            rgb(if label_on() { t.base.silk } else { t.silk_dim })
        }))
}

/// A small framed button; `active` shows it lit.
pub(super) fn button(
    name: &str,
    tokens: Signal<Tokens>,
    active: impl Fn() -> bool + 'static,
    press: impl Fn() + 'static,
) -> View {
    view()
        .flex_row()
        .items_center()
        .justify_center()
        .px(px(8.0))
        .py(px(4.0))
        .border_1()
        .border_color(move || rgb(tokens.get().rule))
        .bg(move || {
            let t = tokens.get();
            rgb(if active() { t.plate2 } else { t.base.plate })
        })
        .cursor_pointer()
        .on_press(press)
        .child(vfd::label(name, tokens))
}

/// Reads the span on a blocking thread when picked and with the first sample of
/// each minute. A failed read is made again with the next sample.
pub(super) fn follow_store(model: &AppModel, state: HistoryState) {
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
        spawn(async move {
            let answer = blocking(move || {
                history
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .view(hours, now)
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
pub(super) fn build_table(model: &AppModel, state: HistoryState) {
    let model = model.clone();
    effect(move || {
        let Some(view) = state.loaded.get() else {
            // Nothing is loaded for this span: no rows of another read stay.
            state.table.set(Arc::new(Table::default()));
            return;
        };
        let sort = state.sort.get();
        let scale = model.settings.get().cpu_scale;
        let logical = logical_cpu_count(model.snapshot.get().as_deref());
        state
            .table
            .set(Arc::new(table_for(&view, sort, logical, scale)));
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

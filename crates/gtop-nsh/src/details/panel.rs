//! The details panel: header, body, CPU and analysis sections.

use super::*;

/// The whole panel for the process shown now.
pub(super) fn panel(d: &Details) -> View {
    let tokens = d.model.tokens;
    let known = d
        .known
        .get_untracked()
        .expect("a panel shows a known process");
    let (key, process) = (known.key, known.process);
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
        .child(header(d))
        .child(body(d, key, &process))
        .child(footer(d))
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

/// Exit marker, PID and user, the switch hint and the name.
pub(super) fn header(d: &Details) -> View {
    let (tokens, known, exited) = (d.model.tokens, d.known, d.exited);
    let identity = move || {
        known.with(|k| {
            k.as_ref()
                .map(|k| format!("PID {} · {}", k.process.pid, k.process.user))
                .unwrap_or_default()
        })
    };
    let title = move || {
        known.with(|k| {
            k.as_ref()
                .map(|k| k.process.name.clone())
                .unwrap_or_default()
        })
    };
    view()
        .test_id("detail-header")
        .flex_col()
        .flex_none()
        .child(when(exited, move || {
            section(tokens)
                .test_id("detail-exit-marker")
                .child(label(tokens, move || {
                    known.with(|k| {
                        k.as_ref()
                            .map(|k| {
                                format!("EXITED · last seen {}", timestamp(k.seen_at, "%H:%M:%S"))
                            })
                            .unwrap_or_default()
                    })
                }))
        }))
        .child(
            section(tokens)
                .child(
                    label(tokens, identity)
                        .test_id("detail-identity")
                        .whitespace_nowrap()
                        .truncate(),
                )
                .child(
                    label(tokens, "CLICK ANOTHER ROW TO SWITCH")
                        .whitespace_nowrap()
                        .truncate(),
                )
                .child(
                    text(move || title().to_uppercase())
                        .test_id("detail-process-title")
                        .min_w(px(0.0))
                        .whitespace_nowrap()
                        .truncate()
                        .font_family(ARCHIVO_DISPLAY)
                        .font_weight(FontWeight::EXTRA_BOLD)
                        .text_size(px(30.0))
                        .text_color(move || rgb(tokens.get().base.silk))
                        .tooltip(text(title)),
                ),
        )
}

/// The scrolling body: one selectable view over the sections.
pub(super) fn body(
    d: &Details,
    key: ProcessKey,
    process: &gtop_core::ProcessInfo,
) -> impl IntoElement + use<> {
    let tokens = d.model.tokens;
    let selection = d.selection;
    let arguments: Vec<String> = detail_arguments(&process.argv, &process.executable).to_vec();
    let shell = shell_arguments(&arguments);
    let executable = process.executable.clone();
    let command = process.command.clone();
    let command_shown = !command_is_duplicate(&process.executable, &process.argv, &process.command);
    let mut content = view()
        .flex_col()
        .flex_none()
        .child(cpu_section(d, key))
        .child(analysis_section(d))
        .child(readouts_section(d))
        .child(
            section(tokens)
                .child(section_header(
                    tokens,
                    tracked("EXECUTABLE"),
                    "copy-executable",
                    {
                        let executable = executable.clone();
                        move || executable.clone()
                    },
                ))
                .child(executable_value(tokens, &executable).test_id("executable-value"))
                .child(
                    section_header(
                        tokens,
                        tracked(format!("ARGUMENTS · {}", arguments.len())),
                        "copy-arguments",
                        move || shell.clone(),
                    )
                    .mt(px(4.0)),
                )
                .child(arguments_value(tokens, &arguments).test_id("arguments-value")),
        );
    if command_shown {
        let copy = command.clone();
        content = content.child(
            section(tokens)
                .child(section_header(
                    tokens,
                    tracked("COMMAND"),
                    "copy-command",
                    move || copy.clone(),
                ))
                .child(
                    scroll()
                        .test_id("command-scroll")
                        .max_h(px(192.0))
                        .min_w(px(0.0))
                        .mt(px(4.0))
                        .p_2()
                        .bg(move || rgb(tokens.get().well))
                        .child(
                            value_text(command)
                                .test_id("command-value")
                                .text_color(move || rgb(tokens.get().cmd)),
                        ),
                ),
        );
    }
    content = content.child(environment_section(d));
    scroll()
        .test_id("detail-body")
        .element_ref(&d.body)
        .flex_1()
        .min_h(px(0.0))
        .selectable(true)
        .select_none()
        .selection_color(move || Hsla::from(rgb(tokens.get().selection)))
        .on_text_selection_change(move |event: &TextSelectionEvent| {
            selection.set(event.text.clone());
        })
        .child(content)
}

/// The CPU of the last 90 s: the share now, and a bar per 1.5 s.
pub(super) fn cpu_section(d: &Details, key: ProcessKey) -> View {
    let (tokens, known, model, exited) = (d.model.tokens, d.known, d.model.clone(), d.exited);
    section_body().test_id("detail-cpu").child(dynamic(move || {
        let t = tokens.get();
        let _tick = model.ticks.get();
        let Some(known) = known.get() else {
            return Vec::new();
        };
        let cores = logical_cpu_count(model.snapshot.get_untracked().as_deref());
        let scale = model.settings.with(|s| s.cpu_scale);
        let share = format_cpu_share(f64::from(known.process.cpu_usage), cores, scale);
        let now = if exited.get_untracked() {
            model
                .traces
                .borrow()
                .get(&key)
                .and_then(|trace| trace.back().map(|(time, _)| *time))
                .unwrap_or_else(format::now)
        } else {
            format::now()
        };
        let values = trace_bars(model.traces.borrow().get(&key), now);
        let top = cores as f32 * 50.0;
        let painter_tokens = t;
        let bars = sized_canvas(move |size| {
            cpu_bars_painter(&values, top, size.width.0, BAR_HEIGHT, &painter_tokens)
        })
        .test_id("detail-cpu-bars")
        .w_full()
        .h(px(BAR_HEIGHT));
        vec![
            vfd::well(&t)
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .child(vfd::label("CPU · LAST 90 S", tokens))
                        .child(vfd::lit_unit(
                            share,
                            '%',
                            22.0,
                            known.process.cpu_usage > HOT_CPU,
                            &t,
                        )),
                )
                .child(bars),
        ]
    }))
}

/// What the history knows of the process, over its last day.
pub(super) fn analysis_section(d: &Details) -> View {
    let (tokens, model, analysis, known, exited) = (
        d.model.tokens,
        d.model.clone(),
        d.analysis,
        d.known,
        d.exited,
    );
    section(tokens)
        .test_id("detail-analysis")
        .child(dynamic(move || {
            let (scale, snapshot) = (model.settings.with(|s| s.cpu_scale), model.snapshot.get());
            let Some(known) = known.get() else {
                return Vec::new();
            };
            let cores = logical_cpu_count(snapshot.as_deref());
            let current = snapshot.as_deref().map_or(known.process.cpu_usage, |s| {
                current_cpu(&s.processes, &known.process.name)
            });
            let last_seen = exited.get_untracked().then_some(known.process.cpu_usage);
            vec![analysis_panel(
                analysis.get().as_ref(),
                &known.process.name,
                last_seen,
                current,
                cores,
                scale,
                tokens,
            )]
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

pub(super) fn plain_line(t: &Tokens, name: &str, value: String) -> View {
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

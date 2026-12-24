//! The analysis, readout, environment and footer sections.

use super::*;

pub(super) fn chart(
    columns: Vec<Option<Column>>,
    height: f32,
    glow: bool,
    t: Tokens,
) -> CanvasView {
    sized_canvas(move |size| columns_painter(&columns, size.width.0, height, glow, &t))
        .w_full()
        .h(px(height))
}

pub(super) fn analysis_panel(
    analysis: Option<&ProcessAnalysis>,
    name: &str,
    sample: Memo<Option<(&'static str, String)>>,
    cores: usize,
    scale: CpuScale,
    tokens: Signal<Tokens>,
) -> View {
    let t = &tokens.get();
    let Some(analysis) = analysis else {
        return vfd::well(t).child(text("Reading process analysis…").text_color(rgb(t.base.silk)));
    };
    let identity = vfd::well(t)
        .test_id("analysis-identity")
        .child(
            view()
                .flex_row()
                .justify_between()
                .gap(px(8.0))
                .child(vfd::label("WHAT IT IS", tokens).whitespace_nowrap())
                .child(
                    vfd::label(analysis.identity.source, tokens)
                        .min_w(px(0.0))
                        .whitespace_nowrap()
                        .truncate(),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text(analysis.identity.what.clone())
                        .min_w(px(0.0))
                        .whitespace_nowrap()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(14.0))
                        .text_color(rgb(t.base.silk)),
                )
                .child(
                    vfd::label(&analysis.identity.kind.to_uppercase(), tokens)
                        .flex_none()
                        .whitespace_nowrap(),
                ),
        )
        .child(
            text(analysis.identity.about.clone())
                .text_size(px(12.0))
                .text_color(rgb(t.ink_row)),
        );
    let mut history_panel = vfd::well(t).test_id("analysis-history").child(
        view()
            .flex_row()
            .gap(px(8.0))
            .justify_between()
            .child(vfd::label("HISTORY · 24 H", tokens).whitespace_nowrap())
            .child(when(analysis.history.is_some(), {
                let title = format!("ALL {name} PROCESSES");
                move || {
                    vfd::label(&title, tokens)
                        .min_w(px(0.0))
                        .whitespace_nowrap()
                        .truncate()
                }
            })),
    );
    if let Some(history) = &analysis.history {
        history_panel = history_panel.child(chart(
            cpu_columns(&history.columns, cores, ANALYSIS_HEIGHT),
            ANALYSIS_HEIGHT,
            true,
            *t,
        ));
        for (index, title) in ["SSD read", "SSD write"].into_iter().enumerate() {
            let total = if index == 0 {
                history.disk_read_bytes
            } else {
                history.disk_write_bytes
            };
            history_panel = history_panel
                .child(plain_line(t, title, bytes(total as u64)))
                .child(chart(
                    disk_columns(&history.disk_columns[index], DISK_HEIGHT),
                    DISK_HEIGHT,
                    false,
                    *t,
                ));
        }
        history_panel = history_panel
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .child(vfd::label("24 H AGO", tokens))
                    .child(vfd::label_of(
                        move || {
                            sample.with(|s| s.as_ref().map_or("", |(label, _)| label).to_owned())
                        },
                        tokens,
                    )),
            )
            .child(
                text(move || {
                    sample.with(|s| s.as_ref().map(|(_, text)| text.clone()).unwrap_or_default())
                })
                .text_size(px(11.0))
                .text_color(rgb(t.ink_row)),
            )
            .child(plain_line(
                t,
                "Core time",
                format!("{:.1} min", history.core_minutes),
            ))
            .child(plain_line(
                t,
                "Busy average",
                format!("{} %", format_cpu_share(history.busy_average, cores, scale)),
            ))
            .child(plain_line(
                t,
                "Peak CPU",
                format!(
                    "{} % at {}",
                    format_cpu_share(history.peak_cpu, cores, scale),
                    timestamp(history.peak_minute * 60, "%H:%M")
                ),
            ))
            .child(plain_line(
                t,
                "Longest busy run",
                format!(
                    "{} min over {} %",
                    history.longest_busy_minutes,
                    format_cpu_share(50.0, cores, scale)
                ),
            ))
            .child(plain_line(t, "Peak memory", bytes(history.peak_memory)));
    } else {
        history_panel = history_panel.child(
            text("Not seen in the recorded history. gtop records only while it runs.")
                .text_size(px(12.0))
                .text_color(rgb(t.base.silk)),
        );
    }
    view().flex_col().child(identity).child(history_panel)
}

/// Memory, GPU, disk rates, ports, start and run time. The well and the lines are made
/// once for a palette; a sample changes only the values that differ.
pub(super) fn readouts_section(d: &Details) -> View {
    let (tokens, known, model) = (d.model.tokens, d.known, d.model.clone());
    // What `show` makes of the process row, empty without one.
    let shown = move |show: fn(&gtop_core::ProcessInfo) -> String| {
        move || known.with(|k| k.as_ref().map(|k| show(&k.process)).unwrap_or_default())
    };
    let (settings, sample_seconds) = (model.settings, model.sample_seconds);
    let memory = move || {
        let mode = settings.with(|s| s.memory);
        known.with(|k| {
            k.as_ref()
                .map(|k| bytes(mode.shown(&k.process)))
                .unwrap_or_default()
        })
    };
    let rate = move |pick: fn((u64, u64)) -> u64| {
        move || {
            known.with(|k| {
                let Some(k) = k else { return String::new() };
                let seconds = k
                    .process
                    .disk_sample_seconds
                    .unwrap_or_else(|| sample_seconds.get());
                let value = pick(k.process.disk_usage);
                format!("{:.1} MB/s", value as f64 / seconds / 1e6)
            })
        }
    };
    section(tokens)
        .test_id("detail-readouts")
        .child(dynamic(move || {
            let t = tokens.get();
            vec![
                vfd::well(&t)
                    .child(
                        view()
                            .flex_row()
                            .gap(px(10.0))
                            .child(readout("MEMORY", memory, tokens))
                            .child(readout(
                                "GPU",
                                shown(|p| {
                                    p.gpu_usage
                                        .map_or_else(|| "N/A".into(), |v| format!("{v:.1}%"))
                                }),
                                tokens,
                            )),
                    )
                    .child(
                        view()
                            .flex_col()
                            .gap(px(2.0))
                            .child(readout("DISK READ", rate(|usage| usage.0), tokens))
                            .child(readout("DISK WRITE", rate(|usage| usage.1), tokens)),
                    ),
                plain_line(&t, "Ports", shown(|p| ports_line(&p.ports))).mt(px(14.0)),
                plain_line(&t, "Started", shown(|p| timestamp(p.start_time, "%x %X"))),
                plain_line(&t, "Running for", shown(|p| duration(p.run_time))),
            ]
        }))
}

/// The ports of a process in one line; "none" without any.
fn ports_line(ports: &[u16]) -> String {
    if ports.is_empty() {
        return "none".to_owned();
    }
    ports
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Environment: LOAD or HIDE, then the values when they are loaded and shown.
pub(super) fn environment_section(d: &Details) -> impl IntoElement + use<> {
    let (tokens, environment, open, exited) =
        (d.model.tokens, d.environment, d.environment_open, d.exited);
    let toggle = {
        let details = d.clone();
        view()
            .test_id("toggle-environment")
            .flex_row()
            .items_center()
            .justify_center()
            .h(px(24.0))
            .px(px(8.0))
            .border_1()
            .border_color(move || rgb(tokens.get().rule_hi))
            .cursor(Cursor::Pointer)
            .role(AccessibilityRole::Button)
            .opacity(move || if exited.get() { 0.4_f32 } else { 1.0 })
            .disabled(move || exited.get())
            .on_press(move || details.toggle_environment())
            .child(
                text(move || if open.get() { "HIDE · E" } else { "LOAD · E" })
                    .font_family(ARCHIVO_LABELS)
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(10.0))
                    .whitespace_nowrap()
                    .text_color(move || rgb(tokens.get().base.silk)),
            )
    };
    let values = dynamic(move || -> Vec<AnyElement> {
        let t = tokens.get_untracked();
        let note =
            |content: &'static str| text(content).test_id("environment-state").into_element();
        match (environment.get(), open.get()) {
            (Environment::Unrequested, _) => Vec::new(),
            (Environment::Loading, _) => vec![note("Reading environment...")],
            (Environment::Failed(error), _) => vec![
                text(error)
                    .test_id("environment-state")
                    .text_color(rgb(t.base.hot))
                    .into_element(),
            ],
            (Environment::Loaded(_), false) => vec![note("Environment hidden")],
            (Environment::Loaded(values), true) if values.is_empty() => {
                vec![note("This process exposes no environment variables.")]
            }
            (Environment::Loaded(values), true) => vec![
                scroll()
                    .horizontal()
                    .test_id("environment-scroll")
                    .child(
                        text(values.join("\n"))
                            .test_id("environment-value")
                            .flex_none()
                            .font_family(JETBRAINS_MONO)
                            .text_size(px(12.0))
                            .select_text()
                            .whitespace_nowrap()
                            .text_color(rgb(t.cmd)),
                    )
                    .into_element(),
            ],
        }
    });
    scroll()
        .test_id("environment-section")
        .max_h(px(ENVIRONMENT_HEIGHT))
        .flex_none()
        .px(px(12.0))
        .py(px(10.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(label(tokens, tracked("ENVIRONMENT")))
                .child(toggle),
        )
        .child(values)
}

/// Close and Kill.
pub(super) fn footer(d: &Details) -> View {
    let (tokens, exited) = (d.model.tokens, d.exited);
    let close = d.clone();
    let kill = d.clone();
    view()
        .flex_row()
        .flex_none()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(10.0))
        .child(
            button(tokens, "Close · Esc")
                .test_id("close-details")
                .flex_1()
                .on_press(move || close.close()),
        )
        .child(
            danger_button(tokens, "Kill · X")
                .test_id("kill")
                .flex_1()
                .opacity(move || if exited.get() { 0.4_f32 } else { 1.0 })
                .disabled(move || exited.get())
                .on_press(move || kill.request_kill_by_press()),
        )
}

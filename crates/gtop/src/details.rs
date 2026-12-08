use crate::rack::RackButton;
use crate::{
    model::{bytes, duration, ProcessKey},
    theme, Monitor,
};
use gpui::{prelude::*, *};
use gpui_component::{
    button::{Button, ButtonVariants},
    tooltip::Tooltip,
    Disableable, Sizable,
};
use gtop_core::ProcessInfo;
use rust_gui_testing_gpui::ProbeExt;
use serde::{Deserialize, Deserializer, Serialize};
use std::{cell::RefCell, ops::Range, rc::Rc};

pub(super) const DETAIL_WIDTH_MIN: f32 = 280.;
pub(super) const DETAIL_WIDTH_MAX: f32 = 560.;
pub(super) const DETAIL_WIDTH_DEFAULT: f32 = 380.;
const DETAIL_WINDOW_RESERVED_WIDTH: f32 = 820.;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub(super) struct DetailWidth(f32);

impl DetailWidth {
    pub(super) fn new(width: f32) -> Self {
        Self(if width.is_finite() {
            width.clamp(DETAIL_WIDTH_MIN, DETAIL_WIDTH_MAX)
        } else {
            DETAIL_WIDTH_DEFAULT
        })
    }

    pub(super) fn pixels(self) -> f32 {
        self.0
    }

    pub(super) fn for_window(self, window_width: f32) -> Self {
        let maximum =
            (window_width - DETAIL_WINDOW_RESERVED_WIDTH).clamp(DETAIL_WIDTH_MIN, DETAIL_WIDTH_MAX);
        Self(self.0.min(maximum))
    }
}

impl Default for DetailWidth {
    fn default() -> Self {
        Self(DETAIL_WIDTH_DEFAULT)
    }
}

impl<'de> Deserialize<'de> for DetailWidth {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        f32::deserialize(deserializer).map(Self::new)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct DetailResize {
    start_x: f32,
    start_width: DetailWidth,
}

impl DetailResize {
    pub(super) fn new(start_x: f32, start_width: DetailWidth) -> Self {
        Self {
            start_x,
            start_width,
        }
    }

    pub(super) fn width_at(self, x: f32) -> DetailWidth {
        DetailWidth::new(self.start_width.pixels() + self.start_x - x)
    }
}

#[derive(Default)]
pub(super) struct PanelResize {
    drag: Option<DetailResize>,
}

impl PanelResize {
    pub(super) fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub(super) fn begin(
        &mut self,
        reset: bool,
        start_x: f32,
        width: DetailWidth,
    ) -> Option<DetailWidth> {
        if reset {
            self.drag = None;
            Some(DetailWidth::default())
        } else {
            self.drag = Some(DetailResize::new(start_x, width));
            None
        }
    }

    pub(super) fn width_at(&self, x: f32) -> Option<DetailWidth> {
        self.drag.map(|drag| drag.width_at(x))
    }

    pub(super) fn finish(&mut self) -> bool {
        self.drag.take().is_some()
    }
}

enum Environment {
    Unrequested,
    Loading,
    Loaded(Vec<String>),
    Failed(String),
}

pub(super) struct Details {
    pub(super) key: ProcessKey,
    last_known: ProcessInfo,
    last_seen: u64,
    pub(super) name: String,
    pub(super) executable: String,
    pub(super) analysis: Option<crate::analysis::ProcessAnalysis>,
    environment: Environment,
    environment_open: bool,
    body_scroll: ScrollHandle,
    pub(super) copy_selection: Rc<DetailCopySelection>,
    pub(super) kill: KillState,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum KillState {
    Ready,
    Confirming,
    Sending,
}

pub(super) fn close_details(details: &mut Option<Details>) {
    *details = None;
}

pub(super) fn kill_completed(key: ProcessKey, processes: &[ProcessInfo]) -> bool {
    !processes
        .iter()
        .any(|process| ProcessKey::from(process) == key && process.status != "Zombie")
}

impl Details {
    fn new(process: ProcessInfo, observed_at: u64) -> Self {
        let name = process.name.clone();
        let executable = process.executable.clone();
        Self {
            key: ProcessKey::from(&process),
            last_known: process,
            last_seen: observed_at,
            name,
            executable,
            analysis: None,
            environment: Environment::Unrequested,
            environment_open: false,
            body_scroll: ScrollHandle::new(),
            copy_selection: Rc::new(DetailCopySelection::default()),
            kill: KillState::Ready,
        }
    }

    pub(super) fn observe(&mut self, process: &ProcessInfo, last_seen: u64) {
        if ProcessKey::from(process) == self.key {
            self.last_known = process.clone();
            self.last_seen = last_seen;
            self.name.clone_from(&process.name);
            self.executable.clone_from(&process.executable);
        }
    }

    fn process<'a>(&'a self, processes: &'a [ProcessInfo]) -> &'a ProcessInfo {
        processes
            .iter()
            .find(|process| ProcessKey::from(*process) == self.key)
            .unwrap_or(&self.last_known)
    }

    fn exited(&self, processes: &[ProcessInfo]) -> bool {
        !processes
            .iter()
            .any(|process| ProcessKey::from(process) == self.key)
    }

    fn exit_marker(&self) -> String {
        format!(
            "EXITED · last seen {}",
            crate::rack::timestamp(self.last_seen, "%H:%M:%S")
        )
    }

    fn can_load_environment(&self, processes: &[ProcessInfo]) -> bool {
        !self.exited(processes)
    }

    pub(super) fn cancel_kill_if_exited(&mut self, processes: &[ProcessInfo]) {
        if self.exited(processes) {
            self.cancel_kill(self.key);
        }
    }

    pub(super) fn request_kill(&mut self, rendered_for: ProcessKey, alive: bool) {
        if alive && self.key == rendered_for && self.kill == KillState::Ready {
            self.kill = KillState::Confirming;
        }
    }

    pub(super) fn cancel_kill(&mut self, rendered_for: ProcessKey) {
        if self.key == rendered_for && self.kill == KillState::Confirming {
            self.kill = KillState::Ready;
        }
    }

    fn take_kill_confirmation(&mut self, rendered_for: ProcessKey) -> Option<ProcessKey> {
        if self.key != rendered_for || self.kill != KillState::Confirming {
            return None;
        }
        self.kill = KillState::Sending;
        Some(self.key)
    }
}

impl Monitor {
    pub(super) fn select(&mut self, key: ProcessKey, cx: &mut Context<Self>) {
        self.moment = None;
        self.panel_resize.finish();
        if let Some(disk) = &mut self.disk {
            disk.close();
        }
        if self
            .details
            .as_ref()
            .is_some_and(|details| details.key == key)
        {
            return;
        }
        let process = self.snapshot.as_ref().and_then(|snapshot| {
            snapshot
                .processes
                .iter()
                .find(|process| ProcessKey::from(*process) == key)
                .cloned()
        });
        let Some(process) = process else { return };
        self.details = Some(Details::new(
            process,
            self.snapshot.as_ref().unwrap().process_observed_at,
        ));
        self.wake();
        self.table.update(cx, |table, cx| {
            if table.selected != Some(key) {
                table.selected = Some(key);
                cx.notify();
            }
        });
        cx.notify();
    }

    fn selected_process(&self) -> Option<&ProcessInfo> {
        let details = self.details.as_ref()?;
        Some(details.process(&self.snapshot.as_ref()?.processes))
    }

    pub(super) fn process_exited(&self) -> bool {
        self.details.as_ref().is_some_and(|details| {
            self.snapshot
                .as_ref()
                .is_none_or(|snapshot| details.exited(&snapshot.processes))
        })
    }

    fn environment_enabled(&self) -> bool {
        self.details.as_ref().is_some_and(|details| {
            self.snapshot
                .as_ref()
                .is_some_and(|snapshot| details.can_load_environment(&snapshot.processes))
        })
    }

    pub(super) fn fetch_environment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.process_exited() {
            return;
        }
        let Some(core) = self.core.clone() else {
            return;
        };
        let Some(details) = self.details.as_mut() else {
            return;
        };
        if matches!(
            details.environment,
            Environment::Loaded(_) | Environment::Loading
        ) {
            details.environment_open = !details.environment_open;
            if details.environment_open {
                details.body_scroll.scroll_to_bottom();
            }
            cx.notify();
            return;
        }
        details.environment_open = true;
        details.body_scroll.scroll_to_bottom();
        let key = details.key;
        details.environment = Environment::Loading;
        cx.notify();
        cx.spawn_in(window, async move |entity, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { core.process_environ_if_matches(key.pid, key.start_time) })
                .await;
            let _ = entity.update_in(cx, |this, _, cx| {
                if let Some(details) = this.details.as_mut().filter(|details| details.key == key) {
                    details.body_scroll.scroll_to_bottom();
                    details.environment = match result {
                        Ok(values) => Environment::Loaded(values),
                        Err(error) => Environment::Failed(error),
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn kill(
        &mut self,
        rendered_for: ProcessKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        if self.process_exited() {
            return;
        }
        let Some(core) = self.core.clone() else {
            return;
        };
        let Some(details) = self.details.as_mut() else {
            return;
        };
        let Some(key) = details.take_kill_confirmation(rendered_for) else {
            return;
        };
        cx.notify();
        cx.spawn_in(window, async move |entity, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { core.kill_process_if_matches(key.pid, key.start_time) })
                .await;
            let _ = entity.update_in(cx, |this, _, cx| {
                this.status = match result {
                    Ok(true) => {
                        this.pending_kill = Some(key);
                        format!("Kill signal sent to PID {}. Waiting for refresh.", key.pid)
                    }
                    Ok(false) => format!(
                        "Could not kill PID {}. It exited, changed, or permission was denied.",
                        key.pid
                    ),
                    Err(error) => format!("Kill failed: {error}"),
                };
                if let Some(details) = this.details.as_mut().filter(|details| details.key == key) {
                    details.kill = KillState::Ready;
                }
                this.wake();
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn confirmation(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let t = self.draft.unwrap_or(self.settings.base()).tokens();
        let d = self.details.as_ref()?;
        if d.kill != KillState::Confirming {
            return None;
        }
        let key = d.key;
        Some(
            div()
                .id("kill-confirmation")
                .role(Role::AlertDialog)
                .flex()
                .items_center()
                .gap_3()
                .p(px(8.))
                .bg(rgb(t.confirmation_surface))
                .border_1()
                .border_color(rgb(theme::RED))
                .text_color(rgb(t.base.silk))
                .child(format!(
                    "Kill {} · PID {} · started {}?",
                    self.selected_process()
                        .map(|p| p.name.as_str())
                        .unwrap_or("exited process"),
                    key.pid,
                    crate::rack::timestamp(key.start_time, "%Y-%m-%d %H:%M:%S")
                ))
                .child(
                    Button::new("confirm-kill")
                        .debug_selector(|| "confirm-kill".into())
                        .label("Kill · Y")
                        .rack(&t)
                        .danger()
                        .small()
                        .on_click(cx.listener(move |this, _, w, cx| this.kill(key, w, cx))),
                )
                .child(
                    Button::new("cancel-kill")
                        .label("Keep · N")
                        .rack(&t)
                        .small()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(d) = this.details.as_mut() {
                                d.cancel_kill(key);
                            }
                            cx.notify();
                        })),
                ),
        )
    }
    pub(super) fn details(
        &self,
        window: &mut Window,
        panel_width: DetailWidth,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let details = self.details.as_ref()?;
        let key = details.key;
        let t = self.draft.unwrap_or(self.settings.base()).tokens();
        let mut frame = div()
            .relative()
            .child(crate::rack::screws(&t, "details"))
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(panel_width.pixels()))
            .h_full()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(t.base.plate))
            .border_1()
            .border_color(rgb(t.rule_hi));
        let mut panel = div().flex().flex_col().flex_shrink_0();
        if let Some(p) = self.selected_process() {
            details.copy_selection.begin_frame();
            let exit_marker = self.process_exited().then(|| details.exit_marker());
            frame = frame.child(detail_header(
                p.pid,
                &p.user,
                &p.name,
                exit_marker.as_deref(),
                &t,
            ));
            let trace = self.traces.get(&key);
            let top = self.snapshot.as_ref().unwrap().stats.cpu_usage.len() as f32 * 50.;
            let trace_now = if self.process_exited() {
                trace
                    .and_then(|points| points.back().map(|(time, _)| *time))
                    .unwrap_or_else(crate::rack::now)
            } else {
                crate::rack::now()
            };
            let bars = div()
                .h(px(64.))
                .flex()
                .items_end()
                .gap(px(1.))
                .children((0..60).map(|i| {
                    let at = trace_now - 90. + i as f64 * 1.5;
                    let v = trace
                        .and_then(|t| {
                            t.iter()
                                .rev()
                                .find(|(time, _)| *time <= at + 1.5 && *time > at - 3.)
                        })
                        .map(|(_, v)| *v);
                    div()
                        .flex_1()
                        .h(px(v
                            .map(|v| (v / top.max(1.) * 64.).clamp(1., 64.))
                            .unwrap_or(1.)))
                        .bg(rgb(v
                            .map(|v| if v > 400. { t.base.hot } else { t.base.led })
                            .unwrap_or(t.led_off)))
                        .when(v.is_some() && !t.light, |bar| {
                            bar.shadow(vec![crate::glow::shadow(t.base.led, 3., 115)])
                        })
                }));
            panel = panel.child(
                div().px(px(12.)).py(px(10.)).child(
                    crate::rack::win(&t)
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .child(crate::rack::label("CPU · LAST 90 S", &t))
                                .child(crate::rack::lit_unit(
                                    crate::model::format_cpu_share(
                                        p.cpu_usage as f64,
                                        crate::model::logical_cpu_count(
                                            self.snapshot
                                                .as_ref()
                                                .map(|snapshot| snapshot.as_ref()),
                                        ),
                                        self.settings.cpu_scale,
                                    ),
                                    '%',
                                    22.,
                                    p.cpu_usage > 400.,
                                    &t,
                                )),
                        )
                        .child(bars),
                ),
            );
            panel = panel.child(analysis_panel(
                details.analysis.as_ref(),
                &details.name,
                self.process_exited().then_some(p.cpu_usage),
                self.snapshot
                    .as_ref()
                    .map(|snapshot| {
                        crate::analysis::current_cpu(&snapshot.processes, &details.name)
                    })
                    .unwrap_or(p.cpu_usage),
                crate::model::logical_cpu_count(
                    self.snapshot.as_ref().map(|snapshot| snapshot.as_ref()),
                ),
                self.settings.cpu_scale,
                &t,
            ));
            panel = panel.child(
                div()
                    .px(px(12.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .child(
                        crate::rack::win(&t)
                            .child(
                                div()
                                    .flex()
                                    .gap(px(10.))
                                    .child(detail_readout("MEMORY", bytes(p.memory_usage), &t))
                                    .child(detail_readout(
                                        "GPU",
                                        p.gpu_usage
                                            .map(|v| format!("{v:.1}%"))
                                            .unwrap_or_else(|| "N/A".into()),
                                        &t,
                                    )),
                            )
                            .child(disk_rate_readouts(
                                format!(
                                    "{:.1} MB/s",
                                    p.disk_usage.0 as f64
                                        / p.disk_sample_seconds.unwrap_or(self.sample_seconds)
                                        / 1e6
                                ),
                                format!(
                                    "{:.1} MB/s",
                                    p.disk_usage.1 as f64
                                        / p.disk_sample_seconds.unwrap_or(self.sample_seconds)
                                        / 1e6
                                ),
                                &t,
                            )),
                    )
                    .child(
                        detail_line(
                            "Ports",
                            if p.ports.is_empty() {
                                "none".into()
                            } else {
                                p.ports
                                    .iter()
                                    .map(u16::to_string)
                                    .collect::<Vec<_>>()
                                    .join(" ")
                            },
                        )
                        .mt(px(14.)),
                    )
                    .child(detail_line(
                        "Started",
                        crate::rack::timestamp(p.start_time, "%x %X"),
                    ))
                    .child(detail_line("Running for", duration(p.run_time))),
            );
            panel = panel.child(
                div()
                    .px(px(12.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .child(detail_section_header(
                        "EXECUTABLE",
                        "copy-executable",
                        p.executable.clone(),
                        &t,
                        cx,
                    ))
                    .child(executable_value(
                        &p.executable,
                        key,
                        &t,
                        details.copy_selection.clone(),
                        window,
                        cx,
                    ))
                    .child(detail_section_header(
                        &format!(
                            "ARGUMENTS · {}",
                            detail_arguments(&p.argv, &p.executable).len()
                        ),
                        "copy-arguments",
                        shell_arguments(detail_arguments(&p.argv, &p.executable)),
                        &t,
                        cx,
                    ))
                    .child(arguments_value(
                        detail_arguments(&p.argv, &p.executable),
                        key,
                        &t,
                        details.copy_selection.clone(),
                        window,
                        cx,
                    )),
            );
            if !command_is_duplicate(&p.executable, &p.argv, &p.command) {
                panel = panel.child(
                    div()
                        .px(px(12.))
                        .py(px(10.))
                        .border_b_1()
                        .border_color(rgb(t.rule))
                        .child(detail_section_header(
                            "COMMAND",
                            "copy-command",
                            p.command.clone(),
                            &t,
                            cx,
                        ))
                        .child(
                            div()
                                .id("command-value")
                                .max_h(px(192.))
                                .overflow_y_scroll()
                                .min_w_0()
                                .p_2()
                                .bg(rgb(t.well))
                                .child(selectable_wrapped_content(
                                    window,
                                    format!("command-text-{}-{}", key.pid, key.start_time),
                                    &p.command,
                                    &t,
                                    details.copy_selection.clone(),
                                    DetailTextSection::Command,
                                    cx,
                                )),
                        ),
                );
            }
        }
        let environment = environment_content(
            window,
            &details.environment,
            details.environment_open,
            &t,
            details.copy_selection.clone(),
            cx,
        );
        panel = panel.child(environment_section(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(crate::rack::label("ENVIRONMENT", &t))
                .child(
                    Button::new("toggle-environment")
                        .label(if details.environment_open {
                            "HIDE · E"
                        } else {
                            "LOAD · E"
                        })
                        .rack(&t)
                        .small()
                        .disabled(!self.environment_enabled())
                        .on_click(cx.listener(|this, _, w, cx| this.fetch_environment(w, cx)))
                        .probe("toggle-environment")
                        .role("button"),
                ),
            environment,
        ));
        let mut frame = frame
            .child(
                detail_body(panel, &details.body_scroll)
                    .probe("detail-body")
                    .scroll_y()
                    .scroll_offset({
                        let scroll = details.body_scroll.clone();
                        move || scroll.offset()
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_shrink_0()
                    .px(px(12.))
                    .py(px(10.))
                    .child(
                        Button::new("close-details")
                            .debug_selector(|| "close-details".into())
                            .flex_1()
                            .label("Close · Esc")
                            .rack(&t)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.panel_resize.finish();
                                close_details(&mut this.details);
                                cx.notify();
                            }))
                            .probe("close-details")
                            .role("button"),
                    )
                    .child(
                        Button::new("kill")
                            .debug_selector(|| "kill".into())
                            .flex_1()
                            .label("Kill · X")
                            .rack(&t)
                            .danger()
                            .disabled(self.process_exited())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let alive = !this.process_exited();
                                if let Some(d) = this.details.as_mut() {
                                    d.request_kill(key, alive);
                                }
                                cx.notify();
                            }))
                            .probe("kill")
                            .role("button"),
                    ),
            );
        frame = frame.child(self.panel_resize_handle(cx));
        frame = frame.child(self.panel_resize_events(cx));
        Some(frame)
    }
}

fn detail_body(content: Div, scroll: &ScrollHandle) -> Stateful<Div> {
    div()
        .id("detail-body")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .child(content)
}

fn environment_content(
    window: &mut Window,
    environment: &Environment,
    open: bool,
    tokens: &crate::palette::Tokens,
    copy_selection: Rc<DetailCopySelection>,
    cx: &mut App,
) -> Div {
    match environment {
        Environment::Unrequested => div(),
        Environment::Loading => div().child("Reading environment..."),
        Environment::Failed(error) => div().text_color(rgb(tokens.base.hot)).child(error.clone()),
        Environment::Loaded(values) if open => {
            if values.is_empty() {
                div().child("This process exposes no environment variables.")
            } else {
                selectable_content(
                    window,
                    "environment-text",
                    &values.join("\n"),
                    tokens,
                    copy_selection,
                    cx,
                )
            }
        }
        Environment::Loaded(_) => div().child("Environment hidden"),
    }
}

fn environment_section(header: Div, content: Div) -> Stateful<Div> {
    div()
        .id("environment-scroll")
        .max_h(px(240.))
        .flex_shrink_0()
        .overflow_y_scroll()
        .overflow_x_scroll()
        .px(px(12.))
        .py(px(10.))
        .child(header)
        .child(content)
}

fn analysis_sample(
    history: &crate::analysis::ProcessHistory,
    last_seen_cpu: Option<f32>,
    current_cpu: f32,
    logical_cpus: usize,
    scale: crate::palette::CpuScale,
) -> (&'static str, String) {
    match last_seen_cpu {
        Some(cpu) => (
            "LAST SEEN",
            crate::analysis::sample_sentence(
                "Last seen",
                cpu,
                history.busy_average,
                logical_cpus,
                scale,
            ),
        ),
        None => (
            "NOW",
            crate::analysis::now_sentence(current_cpu, history.busy_average, logical_cpus, scale),
        ),
    }
}

fn detail_header(
    pid: u32,
    user: &str,
    title: &str,
    exit_marker: Option<&str>,
    t: &crate::palette::Tokens,
) -> Stateful<Div> {
    let mut header = div()
        .id("detail-header")
        .debug_selector(|| "detail-panel-header".into())
        .flex()
        .flex_col()
        .flex_shrink_0();
    if let Some(exit_marker) = exit_marker {
        header = header.child(
            div()
                .id("detail-exit-marker")
                .px(px(12.))
                .py(px(10.))
                .border_b_1()
                .border_color(rgb(t.rule))
                .child(
                    crate::rack::label(exit_marker.to_string(), t)
                        .debug_selector(|| "detail-exit-marker".into()),
                ),
        );
    }
    let full_title = title.to_string();
    header.child(
        div()
            .flex_shrink_0()
            .px(px(12.))
            .py(px(10.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                div()
                    .id("detail-identity")
                    .debug_selector(|| "detail-identity".into())
                    .min_w_0()
                    .whitespace_nowrap()
                    .truncate()
                    .child(
                        crate::rack::label(format!("PID {pid} · {user}"), t)
                            .min_w_0()
                            .whitespace_nowrap()
                            .truncate(),
                    ),
            )
            .child(
                div()
                    .id("detail-switch-hint")
                    .debug_selector(|| "detail-switch-hint".into())
                    .min_w_0()
                    .whitespace_nowrap()
                    .truncate()
                    .child(
                        crate::rack::label("CLICK ANOTHER ROW TO SWITCH", t)
                            .min_w_0()
                            .whitespace_nowrap()
                            .truncate(),
                    ),
            )
            .child(
                div()
                    .id("detail-process-title")
                    .debug_selector(|| "detail-process-title".into())
                    .min_w_0()
                    .whitespace_nowrap()
                    .truncate()
                    .font_family("Archivo Display")
                    .font_weight(FontWeight::EXTRA_BOLD)
                    .text_size(px(30.))
                    .child(full_title.to_uppercase())
                    .tooltip(move |window, cx| Tooltip::new(full_title.clone()).build(window, cx)),
            ),
    )
}

fn analysis_panel(
    analysis: Option<&crate::analysis::ProcessAnalysis>,
    name: &str,
    last_seen_cpu: Option<f32>,
    current_cpu: f32,
    cores: usize,
    scale: crate::palette::CpuScale,
    t: &crate::palette::Tokens,
) -> Div {
    let mut panel = div()
        .px(px(12.))
        .py(px(10.))
        .border_b_1()
        .border_color(rgb(t.rule));
    let Some(analysis) = analysis else {
        return panel.child(crate::rack::win(t).child("Reading process analysis…"));
    };
    panel = panel.child(
        crate::rack::win(t)
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .justify_between()
                    .gap(px(8.))
                    .child(crate::rack::label("WHAT IT IS", t).whitespace_nowrap())
                    .child(
                        crate::rack::label(analysis.identity.source, t)
                            .min_w_0()
                            .whitespace_nowrap()
                            .truncate(),
                    ),
            )
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_nowrap()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(14.))
                            .text_color(rgb(t.base.silk))
                            .child(analysis.identity.what.clone()),
                    )
                    .child(
                        crate::rack::label(analysis.identity.kind.to_uppercase(), t)
                            .flex_shrink_0()
                            .whitespace_nowrap(),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(t.ink_row))
                    .child(analysis.identity.about.clone()),
            ),
    );
    let mut history_panel = crate::rack::win(t).child(
        div()
            .flex()
            .min_w_0()
            .gap(px(8.))
            .justify_between()
            .child(crate::rack::label("HISTORY · 24 H", t).whitespace_nowrap())
            .when(analysis.history.is_some(), |d| {
                d.child(
                    crate::rack::label(format!("ALL {name} PROCESSES"), t)
                        .min_w_0()
                        .whitespace_nowrap()
                        .truncate(),
                )
            }),
    );
    if let Some(history) = &analysis.history {
        let (sample_label, sample_text) =
            analysis_sample(history, last_seen_cpu, current_cpu, cores, scale);
        history_panel =
            history_panel.child(div().flex().items_end().gap(px(1.)).h(px(40.)).children(
                history.columns.iter().map(|value| match value {
                    None => {
                        crate::rack::hatch(crate::palette::mix(t.base.led, t.base.ground, 0.14))
                    }
                    Some(value) => {
                        let height = (value / (cores.max(1) as f32 * 50.) * 40.).clamp(2., 40.);
                        div().flex_1().min_w_0().h_full().flex().items_end().child(
                            div()
                                .w_full()
                                .h(px(height))
                                .bg(rgb(if *value > 400. {
                                    t.base.hot
                                } else {
                                    t.base.led
                                }))
                                .when(!t.light, |bar| {
                                    bar.shadow(vec![crate::glow::shadow(t.base.led, 3., 115)])
                                }),
                        )
                    }
                }),
            ));
        for (index, name) in ["SSD read", "SSD write"].into_iter().enumerate() {
            let columns = &history.disk_columns[index];
            let max = columns.iter().flatten().copied().fold(1., f64::max);
            history_panel = history_panel
                .child(detail_line(
                    name,
                    bytes(if index == 0 {
                        history.disk_read_bytes
                    } else {
                        history.disk_write_bytes
                    } as u64),
                ))
                .child(div().flex().items_end().gap(px(1.)).h(px(24.)).children(
                    columns.iter().map(|value| {
                        match value {
                            None => crate::rack::hatch(crate::palette::mix(
                                t.base.led,
                                t.base.ground,
                                0.14,
                            )),
                            Some(value) => div()
                                .flex_1()
                                .min_w_0()
                                .h(px((value / max * 24.).clamp(1., 24.) as f32))
                                .bg(rgb(t.base.led)),
                        }
                    }),
                ));
        }
        history_panel = history_panel.child(
            div()
                .flex()
                .justify_between()
                .child(crate::rack::label("24 H AGO", t))
                .child(crate::rack::label(sample_label, t)),
        );
        history_panel = history_panel.child(
            div()
                .text_size(px(11.))
                .text_color(rgb(t.ink_row))
                .child(format!("{} {}", history.pattern, sample_text)),
        );
        history_panel = history_panel
            .child(detail_line(
                "Core time",
                format!("{:.1} min", history.core_minutes),
            ))
            .child(detail_line(
                "Busy average",
                format!(
                    "{} %",
                    crate::model::format_cpu_share(history.busy_average, cores, scale)
                ),
            ))
            .child(detail_line(
                "Peak CPU",
                format!(
                    "{} % at {}",
                    crate::model::format_cpu_share(history.peak_cpu, cores, scale),
                    crate::rack::timestamp(history.peak_minute * 60, "%H:%M")
                ),
            ))
            .child(detail_line(
                "Longest busy run",
                format!(
                    "{} min over {} %",
                    history.longest_busy_minutes,
                    crate::model::format_cpu_share(50., cores, scale)
                ),
            ))
            .child(detail_line("Peak memory", bytes(history.peak_memory)));
    } else {
        history_panel = history_panel.child(
            div()
                .text_size(px(12.))
                .child("Not seen in the recorded history. gtop records only while it runs."),
        );
    }
    panel.child(history_panel)
}

fn selectable_content(
    window: &mut Window,
    id: &'static str,
    text: &str,
    tokens: &crate::palette::Tokens,
    copy_selection: Rc<DetailCopySelection>,
    cx: &mut App,
) -> Div {
    let font = font("JetBrains Mono");
    let font_size = px(12.);
    let width = text
        .lines()
        .map(|line| {
            let run = TextRun {
                len: line.len(),
                font: font.clone(),
                color: window.text_style().color,
                ..Default::default()
            };
            window
                .text_system()
                .layout_line(line, font_size, &[run], None)
                .width
        })
        .fold(px(0.), Pixels::max)
        + px(1.);
    div().w(width).child(selectable_styled_text(
        id,
        text.to_string(),
        SelectableTextConfig {
            base_color: tokens.cmd,
            selection_color: tokens.selection,
            copy: copy_selection,
            section: DetailTextSection::Environment,
        },
        [],
        window,
        cx,
    ))
}

#[derive(Clone, Copy)]
pub(super) enum DetailTextSection {
    Executable,
    Arguments,
    Command,
    Environment,
}

impl DetailTextSection {
    fn index(self) -> usize {
        match self {
            Self::Executable => 0,
            Self::Arguments => 1,
            Self::Command => 2,
            Self::Environment => 3,
        }
    }
}

struct DetailTextParticipant {
    handle: gpui_base::TextSelectionHandle,
    run: Option<gpui_base::TextSelectionRun>,
}

type DetailTextParticipantRef = Rc<RefCell<DetailTextParticipant>>;
type WeakDetailTextParticipant = std::rc::Weak<RefCell<DetailTextParticipant>>;
type DetailTextParticipants = [Option<WeakDetailTextParticipant>; 4];

#[derive(Clone, Default)]
pub(super) struct DetailCopySelection(Rc<RefCell<DetailTextParticipants>>);

impl DetailCopySelection {
    fn begin_frame(&self) {
        *self.0.borrow_mut() = std::array::from_fn(|_| None);
    }

    fn register(&self, section: DetailTextSection, participant: &DetailTextParticipantRef) {
        self.0.borrow_mut()[section.index()] = Some(Rc::downgrade(participant));
    }

    fn selected_text(&self, cx: &mut App) -> Option<String> {
        let participants = self
            .0
            .borrow()
            .iter()
            .flatten()
            .filter_map(std::rc::Weak::upgrade)
            .collect::<Vec<_>>();
        let mut selected = Vec::new();
        for participant in participants {
            let (handle, run) = {
                let participant = participant.borrow();
                (participant.handle.clone(), participant.run.clone())
            };
            let Some(run) = run else { continue };
            let projection = handle.update_runs(std::slice::from_ref(&run), cx);
            selected.extend(
                projection
                    .ranges()
                    .iter()
                    .flatten()
                    .filter(|range| !range.is_empty())
                    .map(|range| run.text()[range.clone()].to_string()),
            );
        }
        (!selected.is_empty()).then(|| selected.join("\n"))
    }

    #[cfg(test)]
    pub(super) fn participant_alive_check(
        &self,
        section: DetailTextSection,
    ) -> impl Fn() -> bool + 'static {
        let participant = self.0.borrow()[section.index()]
            .as_ref()
            .expect("detail text participant must be registered")
            .clone();
        move || participant.upgrade().is_some()
    }
}

struct SelectableTextConfig {
    base_color: u32,
    selection_color: u32,
    copy: Rc<DetailCopySelection>,
    section: DetailTextSection,
}

fn selectable_wrapped_content(
    window: &mut Window,
    id: impl Into<ElementId>,
    text: &str,
    tokens: &crate::palette::Tokens,
    copy: Rc<DetailCopySelection>,
    section: DetailTextSection,
    cx: &mut App,
) -> Stateful<Div> {
    selectable_styled_text(
        id,
        text.to_string(),
        SelectableTextConfig {
            base_color: tokens.cmd,
            selection_color: tokens.selection,
            copy,
            section,
        },
        [],
        window,
        cx,
    )
    .font_family("JetBrains Mono")
    .text_size(px(12.))
}

fn detail_section_header<T: 'static>(
    label: &str,
    button_id: &'static str,
    copy_text: String,
    tokens: &crate::palette::Tokens,
    cx: &mut Context<T>,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .child(crate::rack::label(label, tokens).whitespace_nowrap())
        .child(
            Button::new(button_id)
                .debug_selector(move || button_id.into())
                .label("COPY")
                .rack(tokens)
                .small()
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                    cx.notify();
                })),
        )
}

fn path_parts(path: &str) -> (&str, &str) {
    let path_without_trailing_slashes = path.trim_end_matches('/');
    let Some(separator) = path_without_trailing_slashes.rfind('/') else {
        return ("", path);
    };
    let filename = &path[separator + 1..];
    let directory = &path[..separator + 1];
    (directory, filename)
}

fn selectable_styled_text(
    id: impl Into<ElementId>,
    text: String,
    config: SelectableTextConfig,
    highlights: impl IntoIterator<Item = (Range<usize>, u32)>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = id.into();
    let focus = window
        .use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone();
    let action_copy = config.copy.clone();
    let highlights = highlights.into_iter().map(|(range, color)| {
        (
            range,
            HighlightStyle {
                color: Some(rgb(color).into()),
                ..Default::default()
            },
        )
    });
    div()
        .id(id.clone())
        .w_full()
        .min_w_0()
        .track_focus(&focus)
        .on_action(move |_: &gpui_base::input::Copy, _, cx| {
            if let Some(selected) = action_copy.selected_text(cx) {
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
                cx.stop_propagation();
            }
        })
        .child(DetailSelectableText {
            id,
            focus,
            text: text.clone().into(),
            styled_text: StyledText::new(text).with_highlights(highlights),
            copy_selection: config.copy,
            section: config.section,
            base_color: config.base_color,
            selection_color: config.selection_color,
        })
}

struct DetailSelectableText {
    id: ElementId,
    focus: FocusHandle,
    text: SharedString,
    styled_text: StyledText,
    copy_selection: Rc<DetailCopySelection>,
    section: DetailTextSection,
    base_color: u32,
    selection_color: u32,
}

impl Element for DetailSelectableText {
    type RequestLayoutState = Rc<RefCell<DetailTextParticipant>>;
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let participant = window.with_element_state(
            global_id.expect("DetailSelectableText must have a stable element id"),
            |retained: Option<Rc<RefCell<DetailTextParticipant>>>, window| {
                let participant = retained.unwrap_or_else(|| {
                    let handle = gpui_base::TextSelectionHandle::new(self.text.to_string(), cx);
                    handle.refresh_window_on_change(window, cx).detach();
                    let focus = self.focus.clone();
                    handle.focus_with(move |window, cx| focus.focus(window, cx), cx);
                    Rc::new(RefCell::new(DetailTextParticipant { handle, run: None }))
                });
                self.copy_selection.register(self.section, &participant);
                (participant.clone(), participant)
            },
        );
        let (layout_id, ()) = window.with_text_style(
            Some(TextStyleRefinement {
                color: Some(rgb(self.base_color).into()),
                ..Default::default()
            }),
            |window| {
                self.styled_text
                    .request_layout(global_id, inspector_id, window, cx)
            },
        );
        (layout_id, participant)
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        participant: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.styled_text
            .prepaint(global_id, inspector_id, bounds, &mut (), window, cx);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let handle = participant.borrow().handle.clone();
        let registration = gpui_base::TextSelectionRegistration::new(hitbox.clone(), bounds)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(&handle, window, cx);
        handle.register(registration, window, cx);
        hitbox
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        participant: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = self.styled_text.layout().clone();
        let selected_before = gpui_base::TextSelection::selected_text(window, cx);
        let run = gpui_base::TextSelectionRun::new(self.text.clone(), layout.clone(), bounds);
        let handle = {
            let mut participant = participant.borrow_mut();
            participant.run = Some(run.clone());
            participant.handle.clone()
        };
        let projection = handle.update_runs(&[run], cx);
        if selected_before != gpui_base::TextSelection::selected_text(window, cx) {
            window.refresh();
        }
        for range in projection.ranges().iter().flatten() {
            if let (Some(start), Some(end)) = (
                layout.position_for_index(range.start),
                layout.position_for_index(range.end),
            ) {
                let bounds = layout.bounds();
                for row in selection_row_bounds(start, end, bounds, layout.line_height()) {
                    window.paint_quad(PaintQuad {
                        bounds: row,
                        background: rgb(self.selection_color).into(),
                        corner_radii: Corners::default(),
                        border_widths: Edges::default(),
                        border_color: transparent_black(),
                        border_style: BorderStyle::default(),
                    });
                }
            }
        }
        self.styled_text.paint(
            global_id,
            inspector_id,
            bounds,
            &mut (),
            &mut (),
            window,
            cx,
        );
    }
}

fn selection_row_bounds(
    start: Point<Pixels>,
    end: Point<Pixels>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
) -> Vec<Bounds<Pixels>> {
    if start.y == end.y {
        return vec![Bounds::from_corners(
            start,
            Point::new(end.x, end.y + line_height),
        )];
    }
    let mut rows = vec![Bounds::from_corners(
        start,
        Point::new(bounds.right(), start.y + line_height),
    )];
    if end.y > start.y + line_height {
        rows.push(Bounds::from_corners(
            Point::new(bounds.left(), start.y + line_height),
            Point::new(bounds.right(), end.y),
        ));
    }
    rows.push(Bounds::from_corners(
        Point::new(bounds.left(), end.y),
        Point::new(end.x, end.y + line_height),
    ));
    rows
}

fn executable_value(
    executable: &str,
    key: ProcessKey,
    tokens: &crate::palette::Tokens,
    copy: Rc<DetailCopySelection>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let (directory, _) = path_parts(executable);
    let base_color = if directory.is_empty() {
        tokens.base.led
    } else {
        tokens.silk_dim
    };
    let highlights = if directory.is_empty() {
        Vec::new()
    } else {
        vec![(directory.len()..executable.len(), tokens.base.led)]
    };
    div()
        .id("executable-value")
        .debug_selector(|| "executable-value".into())
        .w_full()
        .min_w_0()
        .font_family("JetBrains Mono")
        .text_size(px(12.))
        .child(selectable_styled_text(
            format!("executable-{}-{}", key.pid, key.start_time),
            executable.to_string(),
            SelectableTextConfig {
                base_color,
                selection_color: tokens.selection,
                copy,
                section: DetailTextSection::Executable,
            },
            highlights,
            window,
            cx,
        ))
}

fn arguments_value(
    arguments: &[String],
    key: ProcessKey,
    tokens: &crate::palette::Tokens,
    copy: Rc<DetailCopySelection>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let text = if arguments.is_empty() {
        "none".to_string()
    } else {
        arguments.join("\n")
    };
    let mut offset = 0;
    let highlights = arguments.iter().filter_map(|argument| {
        let range = offset..offset + argument.len();
        offset = range.end + 1;
        is_flag_argument(argument).then_some((range, tokens.base.led))
    });
    div()
        .id("arguments-value")
        .debug_selector(|| "arguments-value".into())
        .w_full()
        .min_w_0()
        .font_family("JetBrains Mono")
        .text_size(px(12.))
        .child(selectable_styled_text(
            format!("arguments-{}-{}", key.pid, key.start_time),
            text,
            SelectableTextConfig {
                base_color: tokens.cmd,
                selection_color: tokens.selection,
                copy,
                section: DetailTextSection::Arguments,
            },
            highlights,
            window,
            cx,
        ))
}

fn detail_arguments<'a>(argv: &'a [String], executable: &str) -> &'a [String] {
    let executable_name = executable_name(executable);
    if argv.first().is_some_and(|first| {
        first == executable || (!executable_name.is_empty() && first == executable_name)
    }) {
        &argv[1..]
    } else {
        argv
    }
}

fn executable_name(executable: &str) -> &str {
    path_parts(executable).1.trim_end_matches('/')
}

fn is_flag_argument(argument: &str) -> bool {
    argument.starts_with('-')
}

fn shell_arguments(arguments: &[String]) -> String {
    arguments
        .iter()
        .map(|argument| {
            if !argument.is_empty()
                && argument
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_./:=,+-%@".contains(&byte))
            {
                argument.clone()
            } else {
                format!("'{}'", argument.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn command_is_duplicate(executable: &str, argv: &[String], command: &str) -> bool {
    let arguments = detail_arguments(argv, executable);
    let argv_starts_with_executable = argv.first().is_some_and(|first| {
        let executable_name = executable_name(executable);
        first == executable || (!executable_name.is_empty() && first == executable_name)
    });
    let executable_and_arguments = std::iter::once(executable)
        .chain(arguments.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    command == executable_and_arguments
        || (argv_starts_with_executable && command == argv.join(" "))
}
fn detail_readout(name: &'static str, value: String, t: &crate::palette::Tokens) -> Stateful<Div> {
    div()
        .id(name)
        .debug_selector(move || format!("detail-readout-{name}"))
        .flex_1()
        .min_w_0()
        .child(
            crate::rack::label(name.to_string(), t)
                .min_w_0()
                .whitespace_nowrap()
                .truncate(),
        )
        .child(
            div()
                .whitespace_nowrap()
                .child(if let Some(number) = value.strip_suffix('%') {
                    crate::rack::lit_unit(number.to_string(), '%', 22., false, t)
                } else {
                    crate::rack::lit(value, 22., false, t)
                }),
        )
}

fn disk_rate_readouts(read: String, write: String, t: &crate::palette::Tokens) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(detail_readout("DISK READ", read, t))
        .child(detail_readout("DISK WRITE", write, t))
}

fn detail_line(label: &str, value: String) -> Div {
    div()
        .flex()
        .items_baseline()
        .flex_shrink_0()
        .gap(px(8.))
        .py(px(4.))
        .child(
            div()
                .w(px(96.))
                .flex_shrink_0()
                .min_w_0()
                .whitespace_nowrap()
                .truncate()
                .font_family("Archivo Labels")
                .text_size(px(10.))
                .child(label.to_uppercase()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_nowrap()
                .truncate()
                .child(value),
        )
}

#[cfg(test)]
mod tests {
    use super::{
        arguments_value, command_is_duplicate, detail_arguments, detail_section_header,
        environment_content, environment_section, executable_value, is_flag_argument,
        kill_completed, path_parts, selectable_styled_text, shell_arguments, DetailCopySelection,
        DetailTextSection, Details, Environment, KillState, SelectableTextConfig,
    };
    use crate::model::ProcessKey;
    use crate::rack::RackButton;
    use gpui::{prelude::*, *};
    use gpui_component::Sizable;
    use std::prelude::v1::test;

    fn selected(key: ProcessKey) -> Details {
        let process = crate::test_data::process(key.pid, "builder", 42.);
        let mut process = process;
        process.start_time = key.start_time;
        Details {
            key,
            last_known: process,
            last_seen: 1_800_000_000,
            name: "builder".into(),
            executable: "/bin/builder".into(),
            analysis: None,
            environment: Environment::Unrequested,
            environment_open: false,
            body_scroll: ScrollHandle::new(),
            copy_selection: std::rc::Rc::new(DetailCopySelection::default()),
            kill: KillState::Ready,
        }
    }

    #[test]
    fn argument_rows_skip_only_an_executable_argv_zero() {
        let argv = vec![
            "/usr/local/bin/worker".to_string(),
            "--jobs".to_string(),
            "4".to_string(),
        ];
        assert_eq!(
            detail_arguments(&argv, "/usr/local/bin/worker"),
            &["--jobs", "4"]
        );
        assert!(is_flag_argument(&argv[1]));
        assert!(!is_flag_argument(&argv[2]));

        let argv = vec!["worker".to_string(), "--quiet".to_string()];
        assert_eq!(
            detail_arguments(&argv, "/usr/local/bin/worker"),
            &["--quiet"]
        );

        let argv = vec!["bin".to_string(), "--quiet".to_string()];
        assert_eq!(detail_arguments(&argv, "/usr/local/bin/"), &["--quiet"]);

        let argv = vec!["launch-wrapper".to_string(), "--quiet".to_string()];
        assert_eq!(
            detail_arguments(&argv, "/usr/local/bin/worker"),
            &["launch-wrapper", "--quiet"]
        );
        assert!(detail_arguments(&[], "/usr/local/bin/worker").is_empty());
    }

    #[test]
    fn arguments_copy_as_shell_safe_words() {
        let arguments = vec![
            "--color=always".to_string(),
            "two words".to_string(),
            "it's safe".to_string(),
            String::new(),
        ];
        assert_eq!(
            shell_arguments(&arguments),
            "--color=always 'two words' 'it'\\''s safe' ''"
        );
        assert_eq!(shell_arguments(&[]), "");
    }

    #[test]
    fn command_visibility_collapses_duplicate_process_strings() {
        let argv = vec!["worker".to_string(), "--jobs".to_string(), "4".to_string()];
        assert!(command_is_duplicate(
            "/usr/bin/worker",
            &argv,
            "worker --jobs 4"
        ));
        assert!(command_is_duplicate(
            "/usr/bin/worker",
            &argv,
            "/usr/bin/worker --jobs 4"
        ));
        assert!(!command_is_duplicate(
            "/usr/bin/worker",
            &argv,
            "renamed-process --jobs 4"
        ));
        let renamed_argv = vec![
            "renamed-process".to_string(),
            "--jobs".to_string(),
            "4".to_string(),
        ];
        assert!(!command_is_duplicate(
            "/usr/bin/worker",
            &renamed_argv,
            "renamed-process --jobs 4"
        ));
    }

    #[test]
    fn path_parts_preserve_all_source_text() {
        for path in ["/opt/a very long directory/bin/worker", "/usr/local/", "/"] {
            let (directory, filename) = path_parts(path);
            assert_eq!(format!("{directory}{filename}"), path);
        }
    }

    struct SelectableLayoutTest {
        environment_scroll: ScrollHandle,
    }

    impl Render for SelectableLayoutTest {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let token = format!(
                "{} END_OF_ENVIRONMENT",
                "some_long_project_name_".repeat(60)
            );
            let tokens = crate::palette::presets()[1].base.tokens();
            let copy_selection = std::rc::Rc::new(DetailCopySelection::default());
            let environment = Environment::Loaded(vec![
                format!("KEY={token}"),
                format!("NEXT={token} END_OF_ENVIRONMENT"),
            ]);
            div()
                .child(gpui_base::TextSelectionLayer)
                .w(px(220.))
                .flex()
                .flex_col()
                .font_family("JetBrains Mono")
                .text_size(px(12.))
                .child(
                    environment_section(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(crate::rack::label("ENVIRONMENT", &tokens))
                            .child(
                                gpui_component::button::Button::new("toggle-environment")
                                    .label("HIDE · E")
                                    .rack(&tokens)
                                    .small(),
                            ),
                        environment_content(
                            window,
                            &environment,
                            true,
                            &tokens,
                            copy_selection,
                            cx,
                        ),
                    )
                    .debug_selector(|| "environment-scroll".into())
                    .w_full()
                    .track_scroll(&self.environment_scroll),
                )
        }
    }

    #[gpui::test]
    async fn environment_values_keep_horizontal_scroll(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let environment_scroll = ScrollHandle::new();
        let (_, visual) = cx.add_window_view(|_, _| SelectableLayoutTest {
            environment_scroll: environment_scroll.clone(),
        });
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let environment = visual.debug_bounds("environment-scroll").unwrap();
        assert!(
            environment.size.height <= px(240.),
            "environment bounds: {environment:?}"
        );
        assert!(
            environment_scroll.max_offset().x > px(100.),
            "environment line end is not reachable: {:?}",
            environment_scroll.max_offset()
        );

        let position = environment.center();
        visual.update(|window, cx| {
            window.dispatch_event(
                MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers: Modifiers::default(),
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(
                ScrollEvent {
                    position,
                    delta: ScrollDelta::Pixels(point(px(-20_000.), px(0.))),
                    modifiers: Modifiers::default(),
                    touch_phase: TouchPhase::Moved,
                    source: ScrollSource::Pointer,
                }
                .to_platform_input(),
                cx,
            );
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(
            environment_scroll.offset().x,
            -environment_scroll.max_offset().x,
            "scroll input did not reach the end of {position:?}"
        );
    }

    struct WrappedDetailLayoutTest {
        palette: usize,
        width: f32,
        executable: String,
        arguments: Vec<String>,
    }

    impl Render for WrappedDetailLayoutTest {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let tokens = crate::palette::presets()[self.palette].base.tokens();
            let key = ProcessKey {
                pid: 1,
                start_time: 1,
            };
            let copy_selections = std::rc::Rc::new(DetailCopySelection::default());
            div()
                .key_context("Root")
                .w(px(self.width))
                .h_full()
                .child(gpui_base::TextSelectionLayer)
                .px(px(12.))
                .flex()
                .flex_col()
                .font_family("JetBrains Mono")
                .text_size(px(12.))
                .child(
                    div()
                        .id("minimum-detail-panel")
                        .debug_selector(|| "minimum-detail-panel".into())
                        .w_full()
                        .min_w_0()
                        .child(executable_value(
                            &self.executable,
                            key,
                            &tokens,
                            copy_selections.clone(),
                            window,
                            cx,
                        ))
                        .child(detail_section_header(
                            "ARGUMENTS",
                            "copy-arguments",
                            shell_arguments(&self.arguments),
                            &tokens,
                            cx,
                        ))
                        .child(arguments_value(
                            &self.arguments,
                            key,
                            &tokens,
                            copy_selections,
                            window,
                            cx,
                        )),
                )
        }
    }

    #[gpui::test]
    async fn long_paths_and_arguments_wrap_within_minimum_panel_in_both_palettes(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(gpui_component::init);
        let executable = format!("/opt/{}worker", "segment/".repeat(55));
        let argument = format!("https://example.invalid/{}", "token".repeat(80));
        let arguments = vec![argument.clone(), "--tail".to_string()];
        for palette in [0, 4] {
            for width in [280., 560.] {
                let (_, visual) = cx.add_window_view(|_, _| WrappedDetailLayoutTest {
                    palette,
                    width,
                    executable: executable.clone(),
                    arguments: arguments.clone(),
                });
                visual.run_until_parked();
                visual.update(|window, cx| window.draw(cx).clear(cx));
                let panel = visual.debug_bounds("minimum-detail-panel").unwrap();
                let path = visual.debug_bounds("executable-value").unwrap();
                let argument_bounds = visual.debug_bounds("arguments-value").unwrap();
                assert_eq!(panel.size.width, px(width - 24.));
                assert!(path.size.width <= panel.size.width, "path bounds: {path:?}");
                assert!(
                    argument_bounds.size.width <= panel.size.width,
                    "argument bounds: {argument_bounds:?}"
                );
                assert!(path.size.height >= px(64.), "path was truncated: {path:?}");
                assert!(
                    argument_bounds.size.height >= px(64.),
                    "argument was truncated: {argument_bounds:?}"
                );

                let path_start = path.origin + point(px(2.), px(2.));
                let path_end = path.bottom_right() - point(px(2.), px(2.));
                visual.simulate_mouse_down(path_start, MouseButton::Left, Modifiers::default());
                visual.simulate_mouse_move(path_end, Some(MouseButton::Left), Modifiers::default());
                visual.simulate_mouse_up(path_end, MouseButton::Left, Modifiers::default());
                visual.update(|window, cx| {
                    window.draw(cx).clear(cx);
                    assert_eq!(
                        gpui_base::TextSelection::selected_text(window, cx),
                        executable
                    );
                });

                let arguments_start = argument_bounds.origin + point(px(2.), px(2.));
                let arguments_end = argument_bounds.bottom_right() - point(px(2.), px(2.));
                visual.simulate_mouse_down(
                    arguments_start,
                    MouseButton::Left,
                    Modifiers::default(),
                );
                visual.simulate_mouse_move(
                    arguments_end,
                    Some(MouseButton::Left),
                    Modifiers::default(),
                );
                visual.simulate_mouse_up(arguments_end, MouseButton::Left, Modifiers::default());
                visual.update(|window, cx| {
                    window.draw(cx).clear(cx);
                    assert_eq!(
                        gpui_base::TextSelection::selected_text(window, cx),
                        arguments.join("\n")
                    );
                });
            }
        }
    }

    #[gpui::test]
    async fn multibyte_paths_and_arguments_wrap_select_and_copy_exactly(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(gpui_component::init);
        let executable = format!("/Users/čšž/日本/{}/app", "segment/".repeat(12));
        let arguments = vec!["--label=😀".into(), executable.clone(), "two words".into()];
        let (_, visual) = cx.add_window_view(|_, _| WrappedDetailLayoutTest {
            palette: 0,
            width: 280.,
            executable: executable.clone(),
            arguments: arguments.clone(),
        });
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));

        let path = visual.debug_bounds("executable-value").unwrap();
        assert!(path.size.height > px(20.), "path did not wrap: {path:?}");
        let path_start = path.origin + point(px(1.), px(2.));
        let path_end = path.bottom_right() - point(px(1.), px(2.));
        visual.simulate_mouse_down(path_start, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(path_end, Some(MouseButton::Left), Modifiers::default());
        visual.simulate_mouse_up(path_end, MouseButton::Left, Modifiers::default());
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert_eq!(
                gpui_base::TextSelection::selected_text(window, cx),
                executable
            );
        });

        let arguments_bounds = visual.debug_bounds("arguments-value").unwrap();
        let start = arguments_bounds.origin + point(px(1.), px(2.));
        let end = arguments_bounds.bottom_right() - point(px(1.), px(2.));
        visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        visual.run_until_parked();
        visual.simulate_keystrokes("cmd-c");
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert_eq!(
                gpui_base::TextSelection::selected_text(window, cx),
                arguments.join("\n")
            );
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                arguments.join("\n")
            );
        });

        let copy_arguments = visual.debug_bounds("copy-arguments").unwrap();
        visual.simulate_click(copy_arguments.center(), Modifiers::default());
        visual.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                format!("'--label=😀' '{executable}' 'two words'")
            );
        });
    }

    #[gpui::test]
    async fn wrapped_text_selection_survives_resize(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (view, visual) = cx.add_window_view(|_, _| WrappedDetailLayoutTest {
            palette: 0,
            width: 280.,
            executable: "/Users/čšž/日本/app".into(),
            arguments: vec!["--label=😀 and a long value".into()],
        });
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = visual.debug_bounds("arguments-value").unwrap();
        let start = bounds.origin + point(px(1.), px(2.));
        let end = bounds.origin + point(px(72.), px(2.));
        visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        let before = visual.update(gpui_base::TextSelection::selected_text);
        assert!(!before.is_empty());

        view.update(visual, |view, cx| {
            view.width = 560.;
            cx.notify();
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.update(|window, cx| {
            assert_eq!(gpui_base::TextSelection::selected_text(window, cx), before);
        });
    }

    struct CopyDetailTest {
        search: Entity<gpui_component::input::InputState>,
        command: String,
    }

    impl Render for CopyDetailTest {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let tokens = crate::palette::presets()[0].base.tokens();
            let key = ProcessKey {
                pid: 9,
                start_time: 1,
            };
            let copy_selections = std::rc::Rc::new(DetailCopySelection::default());
            div()
                .key_context("Root")
                .w(px(400.))
                .flex()
                .flex_col()
                .child(gpui_base::TextSelectionLayer)
                .child(gpui_component::input::Input::new(&self.search))
                .child(super::detail_section_header(
                    "EXECUTABLE",
                    "copy-executable",
                    " /bin/worker ".into(),
                    &tokens,
                    cx,
                ))
                .child(executable_value(
                    " /bin/worker ",
                    key,
                    &tokens,
                    copy_selections.clone(),
                    window,
                    cx,
                ))
                .child(arguments_value(
                    &[" alpha beta ".into()],
                    key,
                    &tokens,
                    copy_selections.clone(),
                    window,
                    cx,
                ))
                .child(
                    div()
                        .id("command-test")
                        .debug_selector(|| "command-test".into())
                        .child(super::selectable_wrapped_content(
                            window,
                            "command",
                            &self.command,
                            &tokens,
                            copy_selections,
                            DetailTextSection::Command,
                            cx,
                        )),
                )
        }
    }

    struct CrossSectionCopyTest;

    impl Render for CrossSectionCopyTest {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let copy_selections = std::rc::Rc::new(DetailCopySelection::default());
            div()
                .key_context("Root")
                .w(px(400.))
                .flex()
                .flex_col()
                .text_size(px(12.))
                .child(gpui_base::TextSelectionLayer)
                .children(
                    ["A   ", "B", "C"]
                        .into_iter()
                        .enumerate()
                        .map(|(index, text)| {
                            div()
                                .id(("row", index))
                                .debug_selector(move || format!("row-{index}"))
                                .child(selectable_styled_text(
                                    format!("text-{index}"),
                                    text.to_string(),
                                    SelectableTextConfig {
                                        base_color: 0xffffff,
                                        selection_color: 0xaaaaaa,
                                        copy: copy_selections.clone(),
                                        section: match index {
                                            0 => DetailTextSection::Executable,
                                            1 => DetailTextSection::Arguments,
                                            _ => DetailTextSection::Environment,
                                        },
                                    },
                                    [],
                                    window,
                                    cx,
                                ))
                        }),
                )
        }
    }

    #[gpui::test]
    async fn detail_copy_keeps_whitespace_across_selected_sections(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (view, visual) = cx.add_window_view(|_, _| CrossSectionCopyTest);
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let first = visual.debug_bounds("row-0").unwrap();
        let second = visual.debug_bounds("row-1").unwrap();
        let start = first.origin + point(px(9.), px(5.));
        let end = second.bottom_right() - point(px(1.), px(2.));
        visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        visual.run_until_parked();
        view.update(visual, |_, cx| cx.notify());
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.simulate_keystrokes("cmd-c");
        visual.update(|_, cx| {
            assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "   \nB");
        });

        let first = visual.debug_bounds("row-0").unwrap();
        let third = visual.debug_bounds("row-2").unwrap();
        let start = third.bottom_right() - point(px(1.), px(2.));
        let end = first.origin + point(px(9.), px(5.));
        visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        visual.run_until_parked();
        visual.simulate_keystrokes("cmd-c");
        visual.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                "   \nB\nC"
            );
        });
    }

    #[gpui::test]
    async fn detail_selection_focus_refresh_and_exact_copy(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (view, visual) = cx.add_window_view(|window, cx| CopyDetailTest {
            search: cx.new(|cx| {
                gpui_component::input::InputState::new(window, cx).default_value("search text")
            }),
            command: "\nalpha beta".into(),
        });
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        for selector in ["executable-value", "arguments-value"] {
            let search_focus = visual.update(|window, cx| {
                let search = view.read(cx).search.clone();
                let focus = search.read(cx).focus_handle(cx);
                focus.focus(window, cx);
                focus
            });
            visual.simulate_keystrokes("cmd-a");
            let bounds = visual.debug_bounds(selector).unwrap();
            let start = bounds.origin + point(px(1.), px(5.));
            let end = bounds.origin + point(px(46.), px(5.));
            visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
            visual.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
            visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
            visual.update(|window, cx| assert_ne!(window.focused(cx), Some(search_focus)));
            visual.run_until_parked();
            visual.simulate_keystrokes("cmd-c");
            visual.update(|window, cx| {
                let selected = gpui_base::TextSelection::selected_text(window, cx);
                assert!(!selected.is_empty());
                assert!(selected.len() < 12, "partial selection: {selected:?}");
                assert!(selected.starts_with(' '), "leading space: {selected:?}");
                assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), selected);
            });
        }
    }

    #[gpui::test]
    async fn detail_partial_selection_refreshes_without_forced_draw(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (_, visual) = cx.add_window_view(|window, cx| CopyDetailTest {
            search: cx.new(|cx| gpui_component::input::InputState::new(window, cx)),
            command: "\nalpha beta".into(),
        });
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = visual.debug_bounds("executable-value").unwrap();
        let start = bounds.origin + point(px(1.), px(5.));
        let end = bounds.origin + point(px(46.), px(5.));
        visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        visual.run_until_parked();
        visual.update(|window, cx| {
            let selected = gpui_base::TextSelection::selected_text(window, cx);
            assert!(!selected.is_empty());
            assert!(selected.len() < 12, "partial selection: {selected:?}");
        });
    }

    #[gpui::test]
    async fn detail_command_preserves_leading_newline(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (_, visual) = cx.add_window_view(|window, cx| CopyDetailTest {
            search: cx.new(|cx| gpui_component::input::InputState::new(window, cx)),
            command: "\nalpha beta".into(),
        });
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = visual.debug_bounds("command-test").unwrap();
        let start = bounds.origin + point(px(1.), px(1.));
        let end = bounds.bottom_right() - point(px(1.), px(1.));
        visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        visual.run_until_parked();
        visual.update(|window, cx| {
            assert_eq!(
                gpui_base::TextSelection::selected_text(window, cx),
                "\nalpha beta"
            )
        });
    }

    #[gpui::test]
    async fn detail_copy_preserves_a_selection_of_only_the_leading_newline(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(gpui_component::init);
        let (_, visual) = cx.add_window_view(|window, cx| CopyDetailTest {
            search: cx.new(|cx| gpui_component::input::InputState::new(window, cx)),
            command: "\nalpha beta".into(),
        });
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = visual.debug_bounds("command-test").unwrap();
        let start = bounds.origin + point(px(1.), px(1.));
        let end = bounds.origin + point(px(1.), px(22.));
        visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        visual.run_until_parked();
        visual.simulate_keystrokes("cmd-c");
        visual.update(|window, cx| {
            assert!(gpui_base::TextSelection::has_selection(window, cx));
            assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "\n");
        });
    }

    #[gpui::test]
    async fn detail_copy_keeps_whitespace_and_does_not_replace_clipboard_for_empty_selection(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(gpui_component::init);
        let (_, visual) = cx.add_window_view(|window, cx| CopyDetailTest {
            search: cx.new(|cx| gpui_component::input::InputState::new(window, cx)),
            command: "A   B".into(),
        });
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));

        let bounds = visual.debug_bounds("command-test").unwrap();
        visual.update(|_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string("previous".into()));
        });
        let start = bounds.origin + point(px(9.), bounds.size.height / 2.);
        let end = bounds.origin + point(px(28.), bounds.size.height / 2.);
        visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        visual.update(|window, cx| {
            assert!(gpui_base::TextSelection::has_selection(window, cx));
        });
        visual.simulate_keystrokes("cmd-c");
        visual.update(|_, cx| {
            assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "   ");
            cx.write_to_clipboard(ClipboardItem::new_string("keep this".into()));
        });

        let command = visual.debug_bounds("command-test").unwrap();
        visual.simulate_click(command.center(), Modifiers::default());
        visual.simulate_keystrokes("cmd-c");
        visual.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                "keep this"
            );
        });
    }

    #[gpui::test]
    async fn detail_copy_does_not_replace_clipboard_for_empty_drag(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (_, visual) = cx.add_window_view(|window, cx| CopyDetailTest {
            search: cx.new(|cx| gpui_component::input::InputState::new(window, cx)),
            command: "A   B".into(),
        });
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = visual.debug_bounds("command-test").unwrap();
        let selection_start = bounds.origin + point(px(1.), px(5.));
        let selection_end = bounds.origin + point(px(7.), px(5.));
        visual.simulate_mouse_down(selection_start, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(selection_end, Some(MouseButton::Left), Modifiers::default());
        visual.simulate_mouse_up(selection_end, MouseButton::Left, Modifiers::default());
        visual.run_until_parked();
        visual.simulate_keystrokes("cmd-c");
        visual.update(|_, cx| {
            assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "A");
        });
        visual.update(|_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string("keep this".into()));
        });
        let start = bounds.origin + point(px(1.), px(5.));
        let end = bounds.origin + point(px(2.), px(5.));
        visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        visual.simulate_keystrokes("cmd-c");
        visual.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                "keep this"
            );
        });
    }

    #[gpui::test]
    async fn detail_copy_button_writes_source_text(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (_, visual) = cx.add_window_view(|window, cx| CopyDetailTest {
            search: cx.new(|cx| gpui_component::input::InputState::new(window, cx)),
            command: "\nalpha beta".into(),
        });
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let position = visual.debug_bounds("copy-executable").unwrap().center();
        visual.simulate_mouse_down(position, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());
        visual.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                " /bin/worker "
            )
        });
    }

    #[test]
    fn stale_selection_uses_the_last_collection_time() {
        let mut snapshot = crate::test_data::snapshot();
        snapshot.process_observed_at = 6003;
        snapshot.process_data = gtop_core::ProcessData::Stale {
            since: std::time::Instant::now(),
            reason: "unavailable".into(),
        };
        let process = snapshot.processes[0].clone();
        let details = Details::new(process, snapshot.process_observed_at);
        assert_eq!(details.last_seen, 6003);
        assert!(details
            .exit_marker()
            .ends_with(&crate::rack::timestamp(6003, "%H:%M:%S")));
    }

    #[test]
    fn analysis_uses_last_sample_wording_after_exit() {
        let key = ProcessKey {
            pid: 1,
            start_time: 1,
        };
        let mut details = selected(key);
        let mut process = crate::test_data::process(1, "builder", 814.);
        process.start_time = 1;
        details.observe(&process, 6003);
        let mut snapshot = crate::test_data::snapshot();
        snapshot.processes =
            std::sync::Arc::new(vec![crate::test_data::process(1, "builder", 140.)]);
        let mut history = crate::history::History::default();
        history.record(&snapshot, 6000., 3.).unwrap();
        history.record(&snapshot, 6003., 3.).unwrap();
        let analysis = history.analyze_process("builder", "builder", 100).unwrap();
        let history = analysis.history.unwrap();
        let processes = vec![process];
        let live = super::analysis_sample(
            &history,
            details
                .exited(&processes)
                .then_some(details.process(&processes).cpu_usage),
            details.process(&processes).cpu_usage,
            4,
            crate::palette::CpuScale::Mac,
        );
        assert_eq!(live.0, "NOW");
        assert_eq!(live.1, "Now 203.5 %, 5.8× its usual busy load.");
        let exited = super::analysis_sample(
            &history,
            details
                .exited(&[])
                .then_some(details.process(&[]).cpu_usage),
            details.process(&[]).cpu_usage,
            4,
            crate::palette::CpuScale::Mac,
        );
        assert_eq!(exited.0, "LAST SEEN");
        assert_eq!(exited.1, "Last seen 203.5 %, 5.8× its usual busy load.");
        assert!(!exited.1.contains("Now"));
    }

    #[gpui::test]
    async fn detail_body_scrolls_to_lower_content(cx: &mut gpui::TestAppContext) {
        use gpui::{prelude::*, *};
        struct DetailLayoutTest(ScrollHandle);
        impl Render for DetailLayoutTest {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .w(px(380.))
                    .h(px(600.))
                    .flex()
                    .flex_col()
                    .child(div().h(px(80.)).flex_shrink_0())
                    .child(super::detail_body(
                        div().h(px(1200.)).flex_shrink_0(),
                        &self.0,
                    ))
                    .child(div().h(px(60.)).flex_shrink_0())
            }
        }
        let scroll = ScrollHandle::new();
        let window = cx.add_window(|_, _| DetailLayoutTest(scroll.clone()));
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert_eq!(scroll.bounds().size.height, px(460.));
        assert_eq!(scroll.offset().y, px(0.));
        scroll.scroll_to_bottom();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert_eq!(scroll.offset().y, px(-740.));
        detail_panel_layout::assert_minimum_width(cx);
        detail_panel_layout::assert_disk_rates_do_not_wrap(cx);
        detail_panel_layout::assert_window_resize_only_clamps_rendered_width(cx);
        detail_panel_layout::resize_state_clamps_resets_and_persists();
        detail_panel_layout::resize_interaction(cx);
    }

    mod detail_panel_layout {
        use super::super::{
            detail_header, disk_rate_readouts, DetailWidth, PanelResize, DETAIL_WIDTH_DEFAULT,
            DETAIL_WIDTH_MAX, DETAIL_WIDTH_MIN,
        };
        use gpui::{prelude::*, *};

        struct HeaderLayoutTest(crate::palette::Tokens);

        impl Render for HeaderLayoutTest {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .relative()
                    .w(px(280.))
                    .h(px(180.))
                    .child(crate::rack::screws(&self.0, "details"))
                    .child(detail_header(
                        74412,
                        "gabrielecegi",
                        "Rust test or build binary of mini_speed_is_a_long_process_name",
                        Some("EXITED · last seen 12:34:56"),
                        &self.0,
                    ))
            }
        }

        struct DiskReadoutLayoutTest(crate::palette::Tokens);

        impl Render for DiskReadoutLayoutTest {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().w(px(256.)).child(disk_rate_readouts(
                    "1500.0 MB/s".into(),
                    "3000.0 MB/s".into(),
                    &self.0,
                ))
            }
        }

        struct ResizeLayoutTest {
            width: DetailWidth,
            resize: PanelResize,
            persisted: Option<DetailWidth>,
        }

        struct WindowClampLayoutTest {
            saved: DetailWidth,
        }

        impl Render for WindowClampLayoutTest {
            fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let visible = self.saved.for_window(f32::from(window.bounds().size.width));
                div()
                    .id("responsive-detail-panel")
                    .debug_selector(|| "responsive-detail-panel".into())
                    .w(px(visible.pixels()))
                    .h(px(100.))
            }
        }

        impl Render for ResizeLayoutTest {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let handle = crate::column_widths::handle_left().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _, cx| {
                        if let Some(width) = this.resize.begin(
                            event.click_count == 2,
                            event.position.x.into(),
                            this.width,
                        ) {
                            this.width = width;
                            this.persisted = Some(width);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }),
                );
                let events = crate::column_widths::events(
                    cx,
                    self.resize.is_dragging(),
                    |_, _, _, _| {},
                    |this, event, _, cx| {
                        if let Some(width) = this.resize.width_at(event.position.x.into()) {
                            this.width = width;
                            cx.stop_propagation();
                            cx.notify();
                        }
                    },
                    |this, _, _, cx| {
                        if this.resize.finish() {
                            let stored: crate::palette::Settings = serde_json::from_value(
                                serde_json::to_value(crate::palette::Settings {
                                    detail_width: this.width,
                                    ..Default::default()
                                })
                                .unwrap(),
                            )
                            .unwrap();
                            this.persisted = Some(stored.detail_width);
                            cx.stop_propagation();
                            cx.notify();
                        }
                    },
                );
                div()
                    .id("resize-test-panel")
                    .relative()
                    .w(px(self.width.pixels()))
                    .h(px(120.))
                    .child(handle)
                    .child(events)
            }
        }

        pub(super) fn assert_minimum_width(cx: &mut TestAppContext) {
            let tokens = crate::palette::presets()[0].base.tokens();
            let (_, visual) = cx.add_window_view(|_, _| HeaderLayoutTest(tokens));
            visual.update(|window, cx| window.draw(cx).clear(cx));

            let panel = visual.debug_bounds("detail-panel-header").unwrap();
            let exit = visual.debug_bounds("detail-exit-marker").unwrap();
            let screw = visual.debug_bounds("details-screw-top-left").unwrap();
            let identity = visual.debug_bounds("detail-identity").unwrap();
            let hint = visual.debug_bounds("detail-switch-hint").unwrap();
            let title = visual.debug_bounds("detail-process-title").unwrap();
            for line in [exit, identity, hint, title] {
                assert!(line.origin.x >= panel.origin.x + px(12.));
                assert!(
                    line.origin.x + line.size.width <= panel.origin.x + panel.size.width - px(12.)
                );
            }
            assert!(identity.size.height <= px(16.));
            assert!(hint.size.height <= px(16.));
            assert!(title.size.height <= px(50.));
            assert!(exit.origin.x >= screw.origin.x + screw.size.width + px(2.));
        }

        pub(super) fn assert_disk_rates_do_not_wrap(cx: &mut TestAppContext) {
            let tokens = crate::palette::presets()[0].base.tokens();
            let (_, visual) = cx.add_window_view(|_, _| DiskReadoutLayoutTest(tokens));
            visual.update(|window, cx| window.draw(cx).clear(cx));
            for readout in ["DISK READ", "DISK WRITE"] {
                let selector = match readout {
                    "DISK READ" => "detail-readout-DISK READ",
                    _ => "detail-readout-DISK WRITE",
                };
                let bounds = visual.debug_bounds(selector).unwrap();
                assert!(
                    bounds.size.width >= px(250.),
                    "{readout} bounds: {bounds:?}"
                );
            }
        }

        pub(super) fn assert_window_resize_only_clamps_rendered_width(cx: &mut TestAppContext) {
            let (panel, visual) = cx.add_window_view(|_, _| WindowClampLayoutTest {
                saved: DetailWidth::new(560.),
            });
            for (window_width, panel_width) in [(1480., 560.), (1200., 380.), (1480., 560.)] {
                visual.simulate_resize(size(px(window_width), px(400.)));
                visual.update(|window, cx| window.draw(cx).clear(cx));
                let bounds = visual.debug_bounds("responsive-detail-panel").unwrap();
                assert_eq!(bounds.size.width, px(panel_width));
                assert_eq!(
                    panel.read_with(visual, |panel, _| panel.saved.pixels()),
                    560.
                );
            }
        }

        pub(super) fn resize_state_clamps_resets_and_persists() {
            let mut resize = PanelResize::default();
            let initial = DetailWidth::default();
            assert!(resize.begin(false, 100., initial).is_none());
            assert!(resize.is_dragging());
            assert_eq!(resize.width_at(1000.).unwrap().pixels(), DETAIL_WIDTH_MIN);
            assert_eq!(resize.width_at(-1000.).unwrap().pixels(), DETAIL_WIDTH_MAX);
            assert!(resize.finish());
            assert!(!resize.is_dragging());

            assert_eq!(
                resize.begin(true, 100., DetailWidth::new(500.)).unwrap(),
                initial
            );
            assert!(!resize.is_dragging());
            assert!(!resize.finish());

            let stored: crate::palette::Settings = serde_json::from_value(
                serde_json::to_value(crate::palette::Settings {
                    detail_width: DetailWidth::new(455.),
                    ..Default::default()
                })
                .unwrap(),
            )
            .unwrap();
            assert_eq!(stored.detail_width.pixels(), 455.);
            assert_eq!(initial.pixels(), DETAIL_WIDTH_DEFAULT);

            let saved = DetailWidth::new(560.);
            assert_eq!(saved.for_window(1200.).pixels(), 380.);
            assert_eq!(saved.for_window(1480.).pixels(), 560.);
            assert_eq!(saved.pixels(), 560.);
        }

        pub(super) fn resize_interaction(cx: &mut TestAppContext) {
            let (panel, visual) = cx.add_window_view(|_, _| ResizeLayoutTest {
                width: DetailWidth::default(),
                resize: PanelResize::default(),
                persisted: None,
            });
            visual.simulate_resize(size(px(800.), px(400.)));
            visual.update(|window, cx| window.draw(cx).clear(cx));
            visual.update(|window, cx| window.draw(cx).clear(cx));

            for end_x in [1000., -1000.] {
                dispatch_drag(visual, end_x);
            }
            let (width, persisted, _) = panel_state(&panel, visual);
            assert_eq!(width.pixels(), DETAIL_WIDTH_MAX);
            assert_eq!(persisted.unwrap().pixels(), DETAIL_WIDTH_MAX);

            dispatch_click(visual, 2);
            let (width, persisted, _) = panel_state(&panel, visual);
            assert_eq!(width.pixels(), DETAIL_WIDTH_DEFAULT);
            assert_eq!(persisted.unwrap().pixels(), DETAIL_WIDTH_DEFAULT);

            dispatch_click(visual, 1);
            let (_, _, is_dragging) = panel_state(&panel, visual);
            assert!(!is_dragging);

            dispatch_right_release_after_left_down(visual);
            let (width, _, is_dragging) = panel_state(&panel, visual);
            assert_eq!(width.pixels(), DETAIL_WIDTH_DEFAULT);
            assert!(!is_dragging);
        }

        fn panel_state(
            panel: &Entity<ResizeLayoutTest>,
            cx: &mut VisualTestContext,
        ) -> (DetailWidth, Option<DetailWidth>, bool) {
            cx.update(|_, cx| {
                let panel = panel.read(cx);
                (panel.width, panel.persisted, panel.resize.is_dragging())
            })
        }

        fn dispatch_drag(cx: &mut VisualTestContext, end_x: f32) {
            let start = point(px(3.), px(20.));
            let end = point(px(end_x), px(20.));
            cx.update(|window, cx| {
                window.dispatch_event(
                    MouseDownEvent {
                        position: start,
                        button: MouseButton::Left,
                        click_count: 1,
                        modifiers: Modifiers::default(),
                        first_mouse: false,
                    }
                    .to_platform_input(),
                    cx,
                );
                window.dispatch_event(
                    MouseMoveEvent {
                        position: end,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::default(),
                    }
                    .to_platform_input(),
                    cx,
                );
                window.dispatch_event(
                    MouseUpEvent {
                        position: end,
                        button: MouseButton::Left,
                        click_count: 1,
                        modifiers: Modifiers::default(),
                    }
                    .to_platform_input(),
                    cx,
                );
            });
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }

        fn dispatch_click(cx: &mut VisualTestContext, click_count: usize) {
            let position = point(px(3.), px(20.));
            cx.update(|window, cx| {
                window.dispatch_event(
                    MouseDownEvent {
                        position,
                        button: MouseButton::Left,
                        click_count,
                        modifiers: Modifiers::default(),
                        first_mouse: false,
                    }
                    .to_platform_input(),
                    cx,
                );
                window.dispatch_event(
                    MouseUpEvent {
                        position,
                        button: MouseButton::Left,
                        click_count,
                        modifiers: Modifiers::default(),
                    }
                    .to_platform_input(),
                    cx,
                );
            });
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }

        fn dispatch_right_release_after_left_down(cx: &mut VisualTestContext) {
            let position = point(px(3.), px(20.));
            cx.update(|window, cx| {
                window.dispatch_event(
                    MouseDownEvent {
                        position,
                        button: MouseButton::Left,
                        click_count: 1,
                        modifiers: Modifiers::default(),
                        first_mouse: false,
                    }
                    .to_platform_input(),
                    cx,
                );
                window.dispatch_event(
                    MouseUpEvent {
                        position,
                        button: MouseButton::Right,
                        click_count: 1,
                        modifiers: Modifiers::default(),
                    }
                    .to_platform_input(),
                    cx,
                );
            });
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }
    }

    #[test]
    fn kill_completion_accepts_exit_zombie_and_reused_pid() {
        let mut snapshot = crate::test_data::snapshot();
        let key = ProcessKey::from(&snapshot.processes[0]);
        assert!(!kill_completed(key, &snapshot.processes));
        std::sync::Arc::make_mut(&mut snapshot.processes)[0].status = "Zombie".into();
        assert!(kill_completed(key, &snapshot.processes));
        std::sync::Arc::make_mut(&mut snapshot.processes)[0].status = "Running".into();
        std::sync::Arc::make_mut(&mut snapshot.processes)[0].start_time += 1;
        assert!(kill_completed(key, &snapshot.processes));
        std::sync::Arc::make_mut(&mut snapshot.processes).clear();
        assert!(kill_completed(key, &snapshot.processes));
    }

    #[test]
    fn detail_keeps_its_last_sample_after_exit_and_pid_reuse() {
        let mut process = crate::test_data::process(42, "builder", 42.);
        process.start_time = 100;
        process.command = "builder --release".into();
        process.argv = vec!["builder".into(), "--release".into()];
        process.ports = vec![8080];
        process.environ = vec!["MODE=release".into()];
        let key = ProcessKey::from(&process);
        let mut details = selected(key);
        details.observe(&process, 1_800_000_123);
        details.environment = Environment::Loaded(process.environ.clone());

        let mut replacement = process.clone();
        replacement.start_time = 200;
        replacement.name = "replacement".into();
        replacement.cpu_usage = 99.;

        assert_eq!(details.process(&[]).name, "builder");
        assert_eq!(details.process(&[]).command, "builder --release");
        assert_eq!(details.process(&[]).argv, ["builder", "--release"]);
        assert_eq!(details.process(&[]).ports, [8080]);
        assert_eq!(details.process(&[]).user, "test");
        assert!(matches!(
            &details.environment,
            Environment::Loaded(values) if values == &["MODE=release"]
        ));
        let replacement_snapshot = [replacement];
        assert_eq!(details.process(&replacement_snapshot).name, "builder");
        assert!(details.exited(&[]));
        assert!(details.exited(&replacement_snapshot));
        let marker = details.exit_marker();
        let time = marker.strip_prefix("EXITED · last seen ").unwrap();
        assert_eq!(time.len(), 8);
        assert_eq!(
            time.chars().filter(|character| *character == ':').count(),
            2
        );
        assert!(!details.can_load_environment(&[]));
        assert!(details.can_load_environment(&[process]));
    }

    #[test]
    fn matching_process_updates_the_last_known_values() {
        let key = ProcessKey {
            pid: 42,
            start_time: 100,
        };
        let mut details = selected(key);
        let mut latest = crate::test_data::process(key.pid, "builder", 88.);
        latest.start_time = key.start_time;
        latest.memory_usage = 4096;
        details.observe(&latest, 1_800_000_321);
        assert_eq!(details.process(&[]).cpu_usage, 88.);
        assert_eq!(details.process(&[]).memory_usage, 4096);
        assert_eq!(details.last_seen, 1_800_000_321);
    }

    #[test]
    fn close_clears_the_open_detail() {
        let mut details = Some(selected(ProcessKey {
            pid: 42,
            start_time: 100,
        }));
        super::close_details(&mut details);
        assert!(details.is_none());
    }

    #[test]
    fn pending_kill_confirmation_clears_on_exit_or_pid_reuse() {
        let key = ProcessKey {
            pid: 42,
            start_time: 100,
        };
        let mut details = selected(key);
        details.request_kill(key, true);
        details.cancel_kill_if_exited(&[details.last_known.clone()]);
        assert!(details.kill == KillState::Confirming);
        details.cancel_kill_if_exited(&[]);
        assert!(details.kill == KillState::Ready);
        details.request_kill(key, true);
        let mut replacement = details.last_known.clone();
        replacement.start_time += 1;
        details.cancel_kill_if_exited(&[replacement]);
        assert!(details.kill == KillState::Ready);
        assert!(details.take_kill_confirmation(key).is_none());
    }

    #[test]
    fn exited_process_cannot_request_kill() {
        let mut details = selected(ProcessKey {
            pid: 42,
            start_time: 100,
        });
        details.request_kill(details.key, false);
        assert!(matches!(details.kill, KillState::Ready));
    }

    #[test]
    fn confirmation_must_match_the_drawn_process() {
        let drawn = ProcessKey {
            pid: 42,
            start_time: 100,
        };
        for current in [
            ProcessKey {
                pid: 43,
                start_time: 100,
            },
            ProcessKey {
                pid: 42,
                start_time: 200,
            },
        ] {
            let mut details = selected(current);
            details.request_kill(current, true);
            assert_eq!(details.take_kill_confirmation(drawn), None);
        }
    }

    #[test]
    fn confirmation_is_required_and_can_only_be_consumed_once() {
        let key = ProcessKey {
            pid: 42,
            start_time: 100,
        };
        let mut details = selected(key);
        assert_eq!(details.take_kill_confirmation(key), None);
        details.request_kill(key, true);
        assert_eq!(details.take_kill_confirmation(key), Some(key));
        assert_eq!(details.take_kill_confirmation(key), None);
    }

    #[test]
    fn canceled_and_stale_requests_do_not_authorize_a_kill() {
        let key = ProcessKey {
            pid: 42,
            start_time: 100,
        };
        let stale = ProcessKey {
            pid: 43,
            start_time: 100,
        };
        let mut details = selected(key);
        details.request_kill(stale, true);
        assert_eq!(details.take_kill_confirmation(key), None);
        details.request_kill(key, true);
        details.cancel_kill(key);
        assert_eq!(details.take_kill_confirmation(key), None);
        details.request_kill(key, true);
        details.cancel_kill(stale);
        assert_eq!(details.take_kill_confirmation(key), Some(key));
    }
}

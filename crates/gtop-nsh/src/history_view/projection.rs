//! What `History.tsx` reads and does. Each read is one memo, compared by value,
//! and the part that is not on screen computes nothing.

use super::*;
use crate::{
    keys::Keys,
    palette_panel::format_hex,
    tsx::{self, HistoryPart},
};

/// The colors of the active palette the history view draws with.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct HistoryColors {
    pub plate: String,
    pub plate2: String,
    pub readout: String,
    pub rule: String,
    pub rule_hi: String,
    pub well_rule: String,
    pub silk: String,
    pub silk_dim: String,
    pub led: String,
    pub on_led: String,
    pub ok: String,
    pub hot: String,
    pub seg_off: String,
    pub light: bool,
}

fn colors(t: &Tokens) -> HistoryColors {
    HistoryColors {
        plate: format_hex(t.base.plate),
        plate2: format_hex(t.plate2),
        readout: format_hex(t.readout),
        rule: format_hex(t.rule),
        rule_hi: format_hex(t.rule_hi),
        well_rule: format_hex(t.well_rule),
        silk: format_hex(t.base.silk),
        silk_dim: format_hex(t.silk_dim),
        led: format_hex(t.base.led),
        on_led: format_hex(t.on_led),
        ok: format_hex(t.base.ok),
        hot: format_hex(t.base.hot),
        seg_off: format_hex(t.seg_off),
        light: t.light,
    }
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct MetricTab {
    pub id: String,
    /// The mark of the shown metric, then its name.
    pub label: String,
}

/// The nav row and the metric tabs.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ControlsView {
    /// The span in hours; null is LIVE.
    pub span: Option<u32>,
    pub tabs: Vec<MetricTab>,
    pub paused: bool,
    pub colors: HistoryColors,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct Leader {
    pub name: String,
    pub figure: String,
    pub unit: Option<String>,
}

/// The LAST HOUR strip of LIVE.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct LiveView {
    pub leaders: Vec<Leader>,
    pub readout: String,
    pub colors: HistoryColors,
}

/// The texts of a span's readout panel.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SpanView {
    pub heading: String,
    pub recorded: String,
    pub readout: String,
    /// The labels under the tape; none before the span's read.
    pub axis: Vec<String>,
    pub colors: HistoryColors,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct Reading {
    pub label: String,
    pub value: String,
    pub peak: Option<String>,
}

/// The moment panel.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct MomentView {
    pub line: String,
    pub time: String,
    /// With `step`, names the moment for the buttons.
    pub start: u32,
    pub step: u32,
    pub readings: Vec<Reading>,
    /// The store holds no record of the moment.
    pub empty: bool,
    pub full_hour: bool,
    /// The title of the ranking; null while no ranking shows.
    pub ranking: Option<String>,
    pub colors: HistoryColors,
}

fn controls(keys: &Keys) -> Option<ControlsView> {
    let (model, state) = (&keys.model, keys.history);
    let active = state.metric.get();
    Some(ControlsView {
        span: state.span.get().map(|hours| hours as u32),
        tabs: Metric::ALL
            .into_iter()
            .map(|metric| {
                let mark = if metric == active { "■" } else { "□" };
                MetricTab {
                    id: metric.label().to_owned(),
                    label: format!("{mark} {}", metric.label().to_uppercase()),
                }
            })
            .collect(),
        paused: model.paused.get(),
        colors: colors(&model.tokens.get()),
    })
}

fn live(keys: &Keys) -> Option<LiveView> {
    let state = keys.history;
    if state.span.get().is_some() {
        return None;
    }
    let (metric, loaded) = (state.metric.get(), state.live.get());
    let leaders = loaded.as_deref().map_or_else(Vec::new, |loaded| {
        loaded
            .leaders(metric)
            .into_iter()
            .map(|(name, value)| {
                let (figure, unit) = match metric {
                    Metric::Temperature => (format!("{value:3.0}"), Some("°".to_owned())),
                    Metric::Cpu | Metric::Gpu => (format!("{:.1}m", value / 60.0), None),
                    _ => (bytes(value as u64), None),
                };
                Leader { name, figure, unit }
            })
            .collect()
    });
    Some(LiveView {
        leaders,
        readout: io_readout(metric, loaded.as_deref()),
        colors: colors(&keys.model.tokens.get()),
    })
}

/// Five time labels: the first minute, the quarters and the last minute of the span.
fn time_axis(loaded: &HistoryView) -> Vec<String> {
    let end = loaded
        .columns
        .iter()
        .rev()
        .flatten()
        .next()
        .map_or_else(|| format::now() as u64 / 60, |column| column.minute);
    let back = loaded.columns.len().saturating_sub(1) as f64;
    [0.0, 0.25, 0.5, 0.75, 1.0]
        .into_iter()
        .map(|fraction| {
            let at = end.saturating_sub((back * (1.0 - fraction)) as u64);
            format::timestamp(at * 60, "%H:%M")
        })
        .collect()
}

fn span(keys: &Keys) -> Option<SpanView> {
    let state = keys.history;
    let hours = state.span.get()?;
    let (metric, loaded) = (state.metric.get(), state.loaded.get());
    let covered = loaded.as_ref().map_or(0, |loaded| loaded.covered);
    Some(SpanView {
        heading: format!(
            "{} · LAST {hours} H · ONE COLUMN PER {} MIN",
            metric.label().to_uppercase(),
            step_for(hours * 60)
        ),
        recorded: format!("RECORDED {covered} OF {} MIN", hours * 60),
        readout: io_readout(metric, loaded.as_deref()),
        axis: loaded.as_deref().map_or_else(Vec::new, time_axis),
        colors: colors(&keys.model.tokens.get()),
    })
}

fn readings(detail: &MomentDetail) -> Vec<Reading> {
    let percent = |value: Option<f64>| match value {
        Some(v) => format!("{v:.1}"),
        None => "·".into(),
    };
    let dot = |value: Option<f64>| value.map_or_else(|| "·".into(), |v| bytes(v as u64));
    let averages = [
        (
            "CPU %",
            percent(detail.cpu_average),
            percent(detail.cpu_peak),
        ),
        (
            "MEMORY",
            dot(detail.memory_average),
            dot(detail.memory_peak),
        ),
        (
            "GPU %",
            percent(detail.gpu_average),
            percent(detail.gpu_peak),
        ),
        (
            "CPU °C",
            percent(detail.temperature_average),
            percent(detail.temperature_peak),
        ),
    ]
    .map(|(label, value, peak)| Reading {
        label: label.to_owned(),
        value,
        peak: Some(peak),
    });
    let io = [
        Metric::NetworkRx,
        Metric::NetworkTx,
        Metric::DiskRead,
        Metric::DiskWrite,
    ]
    .map(|metric| Reading {
        label: metric.label().to_uppercase(),
        value: detail
            .io
            .value(metric)
            .map_or_else(|| "·".into(), |v| format!("{}/s", bytes(v as u64))),
        peak: None,
    });
    averages.into_iter().chain(io).collect()
}

fn ranking_title(metric: Metric) -> String {
    let ranking = match metric {
        Metric::Cpu | Metric::Temperature => "CORE TIME",
        Metric::Memory => "PEAK MEMORY",
        Metric::Gpu => "GPU TIME",
        Metric::DiskRead => "SSD READ",
        Metric::DiskWrite => "SSD WRITE",
        _ => "NO PROCESS ATTRIBUTION",
    };
    format!("TOP PROCESSES · {ranking}")
}

fn moment(keys: &Keys) -> Option<MomentView> {
    let state = keys.history;
    let selection = state.moment.get()?;
    let step = selection.step as u64;
    let start = selection.start_minute * 60;
    let end = (selection.start_minute + step) * 60;
    let time = if step == 1 {
        format::timestamp(start, "%H:%M")
    } else {
        format!(
            "{}–{}",
            format::timestamp(start, "%H:%M"),
            format::timestamp(end, "%H:%M")
        )
    };
    let detail = state.detail.get().filter(|d| d.selection == selection);
    let recorded = detail.as_ref().map_or(0, |d| d.recorded_minutes);
    let shown = detail.as_deref().filter(|_| recorded != 0);
    Some(MomentView {
        line: format!(
            "{} · {step} MIN · {recorded} RECORDED · ← → STEP",
            format::timestamp(start, "%x")
        ),
        time,
        start: selection.start_minute as u32,
        step: selection.step as u32,
        readings: shown.map_or_else(Vec::new, readings),
        empty: detail.is_some() && recorded == 0,
        full_hour: state.span.get().is_none(),
        ranking: shown.map(|_| ranking_title(state.metric.get())),
        colors: colors(&keys.model.tokens.get()),
    })
}

/// Whether the moment a press showed is still the picked one.
fn still_picked(state: HistoryState, start: u32, step: u32) -> bool {
    state.moment.get_untracked()
        == Some(MomentSelection {
            start_minute: start.into(),
            step: step as usize,
        })
}

/// The values and actions of the history view.
#[module]
pub struct History;

#[module]
impl History {
    /// The nav row and the metric tabs.
    pub fn controls(_cx: &mut ModuleCx) -> Memo<Option<ControlsView>> {
        tsx::history_memo(HistoryPart::Controls, controls)
    }

    /// The LAST HOUR strip; null in a span.
    pub fn live(_cx: &mut ModuleCx) -> Memo<Option<LiveView>> {
        tsx::history_memo(HistoryPart::Live, live)
    }

    /// The span's readout panel; null in LIVE.
    pub fn span(_cx: &mut ModuleCx) -> Memo<Option<SpanView>> {
        tsx::history_memo(HistoryPart::Span, span)
    }

    /// The moment panel; null without a moment.
    pub fn moment(_cx: &mut ModuleCx) -> Memo<Option<MomentView>> {
        tsx::history_memo(HistoryPart::Moment, moment)
    }

    /// Shows LIVE (null) or a span of 1, 8 or 24 hours.
    pub fn set_span(hours: Option<u32>, _cx: &mut ModuleCx) {
        let hours = hours.map(|hours| hours as usize);
        if hours.is_none_or(|hours| SPANS.contains(&hours)) {
            tsx::keys().history.span.set(hours);
        }
    }

    /// Draws the metric a tab names.
    pub fn set_metric(id: String, _cx: &mut ModuleCx) {
        if let Some(metric) = Metric::ALL.into_iter().find(|m| m.label() == id) {
            tsx::keys().history.metric.set(metric);
        }
    }

    /// Closes the moment the press showed.
    pub fn close_moment(start: u32, step: u32, _cx: &mut ModuleCx) {
        let keys = tsx::keys();
        if still_picked(keys.history, start, step) {
            keys.model.moment.set(None);
        }
    }

    /// Opens the 1 h span from the moment the press showed.
    pub fn full_hour(start: u32, step: u32, _cx: &mut ModuleCx) {
        let state = tsx::keys().history;
        if still_picked(state, start, step) {
            state.moment.set(None);
            state.span.set(Some(1));
        }
    }

    /// Pauses the samples or runs them again.
    pub fn toggle_pause(_cx: &mut ModuleCx) {
        let model = tsx::keys().model;
        model.paused.update(|paused| *paused = !*paused);
        model.wake();
    }

    /// Shows or hides the settings panel.
    pub fn toggle_settings(_cx: &mut ModuleCx) {
        tsx::keys().model.toggle_palette();
    }
}

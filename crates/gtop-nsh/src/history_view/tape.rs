//! The history tape painter.

use super::*;
use crate::glow::{Glow, glowing};

/// The tape: one bar per tape column, the moment selected drawn lit. A press
/// selects the moment under it.
pub(super) fn tape(
    model: &AppModel,
    state: HistoryState,
    source: Signal<Option<Arc<HistoryView>>>,
    height: f32,
    test_id: &str,
    t: &Tokens,
) -> impl IntoElement {
    let area = signal(Size::<Points>::default());
    // The one thing the tape reads of a sample, so that a sample builds none.
    let snapshot = model.snapshot;
    let memory_total =
        computed(move || snapshot.with(|s| s.as_ref().map_or(0, |s| s.stats.memory_total)));
    let t_paint = *t;
    let chart = canvas(move || {
        let loaded = source.get();
        let mem_total = memory_total.get();
        tape_painter(
            loaded.as_deref(),
            state.metric.get(),
            state.moment.get(),
            area.get(),
            mem_total,
            &t_paint,
        )
    })
    .on_layout(move |frame: &Bounds<Points>| area.set(frame.size))
    .h(px(height))
    .w_full()
    .test_id(test_id);
    chart.on_press(move |event: &PressEvent| {
        let Some(loaded) = source.get_untracked() else {
            return;
        };
        let width = area.get_untracked().width.0;
        let step = step_for(loaded.columns.len());
        let groups = loaded.columns.len().div_ceil(step);
        if width <= 0.0 || groups == 0 {
            return;
        }
        let index = ((event.position.x.0 / width * groups as f32) as usize).min(groups - 1);
        state.moment.set(Some(MomentSelection {
            start_minute: loaded.start_minute + (index * step) as u64,
            step,
        }));
    })
}

pub(super) const SPAN_TAPE_HEIGHT: f32 = 150.0;
pub(super) const LIVE_TAPE_HEIGHT: f32 = 54.0;

/// The bars of `view` for `metric`, drawn bottom up; the moment's group in silk.
/// A group with no column at all is hatched, as GPUI draws it. In the dark
/// palettes each bar glows: led, or silk in the moment's group.
pub(super) fn tape_painter(
    view: Option<&HistoryView>,
    metric: Metric,
    moment: Option<MomentSelection>,
    size: Size<Points>,
    mem_total: u64,
    t: &Tokens,
) -> Painter {
    vfd::drawn();
    let mut painter = Painter::new();
    let Some(view) = view else {
        return painter;
    };
    let (width, height) = (size.width.0, size.height.0.max(0.0));
    let step = step_for(view.columns.len());
    let groups: Vec<_> = view.columns.chunks(step).collect();
    if groups.is_empty() || width <= 0.0 {
        return painter;
    }
    let maximum = view
        .columns
        .iter()
        .flatten()
        .filter_map(|b| b.value(metric))
        .fold(1.0, f64::max);
    let slot = width / groups.len() as f32;
    let bar = (slot - 1.0).max(1.0);
    let (mut lit, mut hot, mut idle, mut chosen) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut idle_picked = Vec::new();
    let (mut lit_picked, mut hot_picked) = (Vec::new(), Vec::new());
    let mut hatched = Vec::new();
    for (index, group) in groups.iter().enumerate() {
        let x = index as f32 * slot;
        let start = view.start_minute + (index * step) as u64;
        let picked = moment.is_some_and(|m| m.start_minute == start && m.step == step);
        if group.iter().all(Option::is_none) {
            // As GPUI: a group with no column is the hatch, on silk when picked.
            if picked {
                chosen.push(rect(x, 0.0, bar, height));
            }
            hatched.push(x);
            continue;
        }
        let values: Vec<(f64, f64)> = group
            .iter()
            .flatten()
            .filter_map(|b| b.value(metric).map(|v| (v, b.weight(metric))))
            .collect();
        let Some(value) = history::weighted_average(values) else {
            let line = rect(x, height - 1.0, bar, 1.0);
            if picked {
                idle_picked.push(line);
            } else {
                idle.push(line);
            }
            continue;
        };
        let percent = match metric {
            Metric::Cpu | Metric::Gpu => value,
            Metric::Memory => value / mem_total.max(1) as f64 * 100.0,
            Metric::Temperature => (value - 30.0) / 80.0 * 100.0,
            _ => value / maximum * 100.0,
        };
        let top = (percent as f32 / 100.0 * height).clamp(2.0, height.max(2.0));
        let shape = rect(x, height - top, bar, top);
        match (is_hot(metric, value, mem_total), picked) {
            (true, true) => hot_picked.push(shape),
            (true, false) => hot.push(shape),
            (false, true) => lit_picked.push(shape),
            (false, false) => lit.push(shape),
        }
    }
    let led = bar_glow(t.base.led, 3.0, 0.45, t);
    let silk = bar_glow(t.base.silk, 8.0, 0.6, t);
    painter = fill(painter, t.base.silk, chosen);
    painter = fill(painter, t.led_off, idle);
    painter = fill(painter, t.base.silk, idle_picked);
    painter = glowing(painter, led, |p| fill(p, t.base.led, lit));
    // The picked column itself is silk, as GPUI paints it, whatever its value.
    painter = glowing(painter, silk, |p| fill(p, t.base.silk, lit_picked));
    painter = glowing(painter, led, |p| fill(p, t.base.hot, hot));
    painter = glowing(painter, silk, |p| fill(p, t.base.silk, hot_picked));
    let hatch_color = gtop_model::palette::mix(t.base.led, t.base.ground, 0.14);
    hatch_columns(painter, hatch_color, &hatched, bar, height)
}

/// The halo of a bar in `color`; none in a light palette.
fn bar_glow(color: u32, radius: f32, opacity: f32, t: &Tokens) -> Option<Glow> {
    (!t.light).then_some(Glow {
        color,
        radius,
        opacity,
    })
}

/// Hatches the boxes that start at each x of `xs`, `bar` wide and `height` high, with
/// the diagonal lines of `vfd::hatch`.
fn hatch_columns(painter: Painter, color: u32, xs: &[f32], bar: f32, height: f32) -> Painter {
    if xs.is_empty() {
        return painter;
    }
    let mut painter = painter
        .stroke_style(solid(color))
        .line_width(vfd::HATCH_WIDTH)
        .begin_path();
    for &x in xs {
        for k in (0..(bar + height) as usize).step_by(vfd::HATCH_PITCH as usize) {
            let k = k as f32;
            painter = painter
                .move_to(x + (k - height).max(0.), k.min(height))
                .line_to(x + k.min(bar), (k - bar).max(0.));
        }
    }
    painter.stroke()
}

pub(super) fn is_hot(metric: Metric, value: f64, mem_total: u64) -> bool {
    match metric {
        Metric::Memory => value > mem_total as f64 * 0.92,
        Metric::Temperature => value > 90.0,
        Metric::Cpu | Metric::Gpu => value > 70.0,
        _ => false,
    }
}

/// Fills `rects` in `color` (0xRRGGBB) as one path.
pub(super) fn fill(painter: Painter, color: u32, rects: Vec<Bounds<Points>>) -> Painter {
    if rects.is_empty() {
        return painter;
    }
    rects
        .into_iter()
        .fold(painter.fill_style(solid(color)).begin_path(), Painter::rect)
        .fill()
}

pub(super) fn solid(color: u32) -> Color {
    Color((color << 8) | 0xff)
}

pub(super) fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Points> {
    Bounds::new(
        Point::new(Points(x), Points(y)),
        Size::new(Points(width), Points(height)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtop_model::{history::Column, palette::presets};
    use nsh_core::canvas::{CanvasOp, Paint};

    fn column(minute: u64, cpu: f64) -> Column {
        Column {
            io: Default::default(),
            minute,
            seconds: 60.0,
            cpu,
            memory: 0.0,
            gpu: None,
            temperature: None,
            peak_temperature: None,
            gpu_seconds: 60.0,
            temperature_seconds: 60.0,
        }
    }

    fn fills_in(painter: Painter, color: u32) -> usize {
        painter
            .finish()
            .ops
            .iter()
            .filter(|op| matches!(op, CanvasOp::FillStyle(Paint::Color(c)) if *c == solid(color)))
            .count()
    }

    #[test]
    fn the_picked_column_itself_is_silk_and_the_others_keep_their_value_color() {
        let t = presets()[0].base.tokens();
        let view = HistoryView {
            start_minute: 100,
            columns: (0..3).map(|i| Some(column(100 + i, 30.0))).collect(),
            ..Default::default()
        };
        let size = Size::new(Points(30.0), Points(54.0));
        let picked = Some(MomentSelection {
            start_minute: 101,
            step: 1,
        });
        let paint = |moment| tape_painter(Some(&view), Metric::Cpu, moment, size, 0, &t);
        // Nothing picked: all three columns in one led fill.
        assert_eq!(fills_in(paint(None), t.base.led), 1);
        assert_eq!(fills_in(paint(None), t.base.silk), 0);
        // The middle one picked: it is silk (no silk box behind a led column), the
        // other two stay led.
        assert_eq!(fills_in(paint(picked), t.base.silk), 1);
        assert_eq!(fills_in(paint(picked), t.base.led), 1);
    }
}

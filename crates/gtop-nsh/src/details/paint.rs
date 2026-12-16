//! Bar and column painters of the details charts.

use super::*;

pub(super) fn solid(color: u32) -> Color {
    Color((color << 8) | 0xff)
}

pub(super) fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Points> {
    Bounds::new(
        nsh_core::Point::new(Points(x), Points(y)),
        Size::new(Points(width), Points(height)),
    )
}

/// The glow of a lit bar: the led color, 3 points, 45 percent. None in a light palette.
pub(super) fn bar_glow(t: &Tokens) -> Option<Glow> {
    (!t.light).then_some(Glow {
        color: t.base.led,
        radius: 3.0,
        opacity: 0.45,
    })
}

pub(super) fn fill_rects(
    painter: Painter,
    color: u32,
    rects: Vec<Bounds<Points>>,
    glow: Option<Glow>,
) -> Painter {
    if rects.is_empty() {
        return painter;
    }
    glow::glowing(painter.fill_style(solid(color)), glow, |painter| {
        rects
            .into_iter()
            .fold(painter.begin_path(), Painter::rect)
            .fill()
    })
}

/// The last 90 s of CPU: `values` bars `width` wide with 1 point between them, lit in the
/// led color (hot above 400 percent, with the led glow in the dark palettes) and
/// a 1 point stub in the unlit color where the trace has no point.
pub fn cpu_bars_painter(
    values: &[Option<f32>],
    top: f32,
    width: f32,
    height: f32,
    t: &Tokens,
) -> Painter {
    let count = values.len();
    if count == 0 {
        return Painter::new();
    }
    let bar = ((width - (count - 1) as f32) / count as f32).max(0.0);
    let place = |(i, value): (usize, &Option<f32>)| {
        let h = bar_height(*value, top, height);
        rect(i as f32 * (bar + 1.0), height - h, bar, h)
    };
    let pick = |keep: &dyn Fn(Option<f32>) -> bool| -> Vec<Bounds<Points>> {
        values
            .iter()
            .enumerate()
            .filter(|(_, v)| keep(**v))
            .map(place)
            .collect()
    };
    let glow = bar_glow(t);
    let painter = fill_rects(Painter::new(), t.led_off, pick(&|v| v.is_none()), None);
    let painter = fill_rects(
        painter,
        t.base.led,
        pick(&|v| v.is_some_and(|v| v <= HOT_CPU)),
        glow,
    );
    fill_rects(
        painter,
        t.base.hot,
        pick(&|v| v.is_some_and(|v| v > HOT_CPU)),
        glow,
    )
}

/// A small history chart: a bar per column from the bottom, hot ones in the hot
/// color, and a diagonal stroke in the hatch color where nothing was recorded.
pub fn columns_painter(
    columns: &[Option<Column>],
    width: f32,
    height: f32,
    glow: bool,
    t: &Tokens,
) -> Painter {
    let count = columns.len();
    if count == 0 {
        return Painter::new();
    }
    let bar = ((width - (count - 1) as f32) / count as f32).max(0.0);
    let x = |i: usize| i as f32 * (bar + 1.0);
    let rects = |hot: bool| -> Vec<Bounds<Points>> {
        columns
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                c.filter(|c| c.hot == hot)
                    .map(|c| rect(x(i), height - c.height, bar, c.height))
            })
            .collect()
    };
    let glow = glow.then(|| bar_glow(t)).flatten();
    let painter = fill_rects(Painter::new(), t.base.led, rects(false), glow);
    let painter = fill_rects(painter, t.base.hot, rects(true), glow);
    let missing: Vec<usize> = columns
        .iter()
        .enumerate()
        .filter(|(_, c)| c.is_none())
        .map(|(i, _)| i)
        .collect();
    if missing.is_empty() {
        return painter;
    }
    missing
        .into_iter()
        .fold(
            painter
                .stroke_style(solid(mix(t.base.led, t.base.ground, 0.14)))
                .line_width(1.0)
                .begin_path(),
            |painter, i| {
                painter
                    .move_to(x(i), height)
                    .line_to(x(i) + bar.max(1.0), 0.0)
            },
        )
        .stroke()
}

/// A canvas that draws `draw` for the size layout gives it.
pub(super) fn sized_canvas(draw: impl Fn(Size<Points>) -> Painter + 'static) -> CanvasView {
    let area = signal(Size::<Points>::default());
    canvas(move || draw(area.get())).on_layout(move |frame: &Bounds<Points>| area.set(frame.size))
}

// --- Views -------------------------------------------------------------------

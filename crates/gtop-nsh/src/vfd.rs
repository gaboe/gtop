//! The VFD primitives of the rack: lit text, unit glyphs, meter segments, lamps,
//! screws, hatch, readout wells, rack buttons and labels.
//!
//! Each canvas widget has a pure `*_painter` function that records its drawing,
//! so tests read the draw commands (`Painter::finish`) without a window. The
//! element functions around them place the canvas and give it its size.
//! Glow comes from [`crate::glow`]; light palettes get none and no ghost digits.
//!
//! The unit glyph geometry and the segment arithmetic come from
//! `gtop_model::rack_model`.

use std::{
    f32::consts::TAU,
    sync::atomic::{AtomicU64, Ordering},
};

use gtop_model::{
    format::tracked,
    palette::{Tokens, mix},
    rack_model::{
        CORE_CELL_GAP, CPU_OVERFLOW_GAP, CPU_OVERFLOW_WIDTH, CPU_SEGMENT_GAP, UNIT_GLYPHS,
        cpu_segment_count, segment_fill, unit_glyph_bounds, vfd_digit_width,
    },
};
use nsh_core::{Bounds, Color, Point, Points, Size, element::CanvasView, prelude::*};

use crate::{
    glow::{self, Face, Glow},
    theme::{ARCHIVO_LABELS, DOTO_DISPLAY},
};

/// The meter, bar, tape and decoration drawings made, which `engine_cost` reads:
/// NSH drops one equal to what its canvas shows.
pub static DRAWINGS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn drawn() {
    DRAWINGS.fetch_add(1, Ordering::Relaxed);
}

/// Overflow ticks a CPU meter has.
pub const OVERFLOW_TICKS: usize = 4;
/// The pitch of the dot mesh behind a readout, in points.
pub const DOT_PITCH: f32 = 3.0;
/// The side of one mesh dot, in points.
pub const DOT_SIZE: f32 = 0.8;
/// The space between two hatch lines along an axis, in points.
pub const HATCH_PITCH: f32 = 5.0;
/// The width of a hatch line, in points.
pub const HATCH_WIDTH: f32 = 2.0;

fn unit_rows(unit: char) -> Option<&'static [&'static str; 7]> {
    UNIT_GLYPHS
        .iter()
        .find_map(|(glyph, rows)| (*glyph == unit).then_some(rows))
}

/// How many overflow ticks a CPU `value` above 100 percent lights: one per
/// further 100, at most four.
pub fn cpu_overflow(value: f32) -> usize {
    if value.is_finite() && value > 100. {
        ((value / 100.).ceil() as usize)
            .saturating_sub(1)
            .min(OVERFLOW_TICKS)
    } else {
        0
    }
}

/// The value that draws a CPU meter of `n` segments as `value` does: the one of
/// its lit segments, or of its overflow ticks above 100 percent.
pub fn cpu_shown(value: f32, n: usize) -> f32 {
    match cpu_overflow(value) {
        0 => segment_fill(value, n) as f32 * 100. / n.max(1) as f32,
        ticks => (ticks + 1) as f32 * 100.,
    }
}

/// The ghost of a reading: every digit is an 8, the unlit pattern of the display.
/// With `blanks` a space is one too.
pub fn ghost_text(content: &str, blanks: bool) -> String {
    content
        .chars()
        .map(|c| {
            if c.is_ascii_digit() || (blanks && c.is_whitespace()) {
                '8'
            } else {
                c
            }
        })
        .collect()
}

/// The color of the ghost digits and of the unlit unit-glyph dots.
pub fn ghost_color(t: &Tokens) -> u32 {
    mix(t.base.led, t.base.ground, 0.18)
}

/// The color of an unlit meter segment.
pub fn segment_off_color(t: &Tokens) -> u32 {
    mix(t.base.led, t.base.ground, 0.12)
}

/// The color of the dot mesh behind a readout.
pub fn dot_mesh_color(t: &Tokens) -> u32 {
    mix(t.base.led, t.readout, 0.07)
}

/// An opaque canvas color from an `0xRRGGBB` value.
fn solid(color: u32) -> Color {
    Color((color << 8) | 0xff)
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Points> {
    Bounds::new(
        Point::new(Points(x), Points(y)),
        Size::new(Points(width), Points(height)),
    )
}

/// A canvas that draws `draw` for the size layout gives it.
fn sized_canvas(draw: impl Fn(Size<Points>) -> Painter + 'static) -> CanvasView {
    let area = signal(Size::<Points>::default());
    canvas(move || draw(area.get())).on_layout(move |frame: &Bounds<Points>| area.set(frame.size))
}

/// Fills `rects` as one path, with `glow` behind it.
fn fill_rects(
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

/// The Doto Display style of a reading.
fn display(content: Text, size: f32, color: u32) -> Text {
    content
        .font_family(DOTO_DISPLAY)
        .font_weight(FontWeight::BLACK)
        .text_size(px(size))
        .line_height(px(size))
        .text_color(rgb(color))
}

/// A reading: the ghost value behind sharp Doto text, with glow in the dark
/// palettes. A light palette has the same width and neither ghost nor glow.
pub fn lit(content: impl Into<String>, size: f32, hot: bool, t: &Tokens) -> View {
    let content = content.into();
    let mut readout = view().relative();
    if !t.light {
        readout = readout.child(
            display(text(ghost_text(&content, false)), size, ghost_color(t))
                .absolute()
                .top_0()
                .left_0(),
        );
    }
    readout.child(display(
        glow::text(content, Face::Display, hot, t),
        size,
        glow::lit_color(hot, t),
    ))
}

/// A reading with its unit glyph on the same baseline: `value` right-aligned in
/// a box of at least three digits, then the glyph canvas.
pub fn lit_unit(value: impl Into<String>, unit: char, size: f32, hot: bool, t: &Tokens) -> View {
    let value = value.into();
    let characters = value.chars().count().max(3);
    let value = format!("{value:>characters$}");
    let mut digits = view()
        .relative()
        .w(px(vfd_digit_width(size, characters)))
        .h(px(size))
        .flex_none();
    if !t.light {
        digits = digits.child(
            display(text(ghost_text(&value, true)), size, ghost_color(t))
                .whitespace_nowrap()
                .absolute()
                .top_0()
                .left_0(),
        );
    }
    let digits = digits.child(
        display(
            glow::text(value, Face::Display, hot, t),
            size,
            glow::lit_color(hot, t),
        )
        .whitespace_nowrap()
        .text_right()
        .w_full(),
    );
    view()
        .flex_row()
        .items_start()
        .flex_none()
        .child(digits)
        .child(unit_glyph(unit, size, hot, t))
}

/// The unit glyph canvas of a readout of `size`.
pub fn unit_glyph(unit: char, size: f32, hot: bool, t: &Tokens) -> CanvasView {
    let bounds = unit_glyph_bounds(size);
    canvas(unit_glyph_painter(unit, size, hot, t))
        .ml(px(size * 0.12))
        .mt(px(bounds.top))
        .w(px(bounds.width))
        .h(px(bounds.height))
        .flex_none()
}

/// The dots of a unit glyph: the unlit ones in the ghost color (dark palettes
/// only), then the lit ones with the unit glow behind them.
pub fn unit_glyph_painter(unit: char, size: f32, hot: bool, t: &Tokens) -> Painter {
    drawn();
    let Some(rows) = unit_rows(unit) else {
        return Painter::new();
    };
    let scale = unit_glyph_bounds(size).height / 14.;
    let radius = scale * 0.82;
    let dots = |lit: bool| -> Vec<(f32, f32)> {
        rows.iter()
            .enumerate()
            .flat_map(|(y, row)| {
                row.bytes().enumerate().filter_map(move |(x, bit)| {
                    ((bit == b'1') == lit)
                        .then_some(((x as f32 * 2. + 1.) * scale, (y as f32 * 2. + 1.) * scale))
                })
            })
            .collect()
    };
    let mut painter = Painter::new();
    if !t.light {
        painter = fill_dots(painter, ghost_color(t), &dots(false), radius, None);
    }
    fill_dots(
        painter,
        glow::lit_color(hot, t),
        &dots(true),
        radius,
        glow::unit_glow(hot, t),
    )
}

/// Fills the circles at `centres` as one path.
fn fill_dots(
    painter: Painter,
    color: u32,
    centres: &[(f32, f32)],
    radius: f32,
    glow: Option<Glow>,
) -> Painter {
    if centres.is_empty() {
        return painter;
    }
    glow::glowing(painter.fill_style(solid(color)), glow, |painter| {
        centres
            .iter()
            .fold(painter.begin_path(), |painter, &(x, y)| {
                painter.move_to(x + radius, y).arc(x, y, radius, 0.0, TAU)
            })
            .fill()
    })
}

/// A meter of `n` segments over the whole width: the unlit ones, then the lit
/// ones, the last 15 percent in the hot color. Active segments glow in the dark
/// palettes, always in the led color as in the GPUI app.
pub fn segments(value: f32, n: usize, height: f32, t: &Tokens) -> CanvasView {
    let t = *t;
    segments_of(move || value, n, height, move || t)
}

/// A meter like [`segments`] that draws again when what `value` or `tokens` read
/// changes: made once, it follows its reading.
pub fn segments_of(
    value: impl Fn() -> f32 + 'static,
    n: usize,
    height: f32,
    tokens: impl Fn() -> Tokens + 'static,
) -> CanvasView {
    let area = signal(Size::<Points>::default());
    // A new value that lights the same segments draws nothing again.
    let lit = computed(move || segment_fill(value(), n));
    canvas(move || {
        let value = lit.get() as f32 * 100. / n.max(1) as f32;
        segments_painter(value, n, area.get().width.0, height, &tokens())
    })
    .on_layout(move |frame: &Bounds<Points>| area.set(frame.size))
    .w_full()
    .h(px(height))
}

/// A bar that fills its share of the width (`0..=1`) over a track, as the GPUI
/// app's memory breakdown draws it: the track in the unlit color, the fill in
/// the led color mixed 32 percent to the ground. It draws again when what
/// `share` or `tokens` read changes.
pub fn bar_of(
    share: impl Fn() -> f32 + 'static,
    height: f32,
    tokens: impl Fn() -> Tokens + 'static,
) -> CanvasView {
    let area = signal(Size::<Points>::default());
    canvas(move || bar_painter(share(), area.get().width.0, height, &tokens()))
        .on_layout(move |frame: &Bounds<Points>| area.set(frame.size))
        .w_full()
        .h(px(height))
}

/// The drawing of [`bar_of`] for a bar `width` points wide.
pub fn bar_painter(share: f32, width: f32, height: f32, t: &Tokens) -> Painter {
    drawn();
    let track = fill_rects(
        Painter::new(),
        t.seg_off,
        vec![rect(0., 0., width, height)],
        None,
    );
    let filled = width * share.clamp(0., 1.);
    fill_rects(
        track,
        mix(t.base.led, t.base.ground, 0.32),
        vec![rect(0., 0., filled, height)],
        None,
    )
}

/// The drawing of [`segments`] for a meter `width` points wide.
pub fn segments_painter(value: f32, n: usize, width: f32, height: f32, t: &Tokens) -> Painter {
    drawn();
    let painter = Painter::new();
    if n == 0 {
        return painter;
    }
    let active = segment_fill(value, n);
    let segment = ((width - CPU_SEGMENT_GAP * (n - 1) as f32) / n as f32).max(0.);
    let place = |i: usize| rect(i as f32 * (segment + CPU_SEGMENT_GAP), 0., segment, height);
    let hot_from = n as f32 * 0.85;
    let is_hot = |i: &usize| *i as f32 >= hot_from;
    let glow = glow::segment_glow(t.base.led, t);
    let painter = fill_rects(
        painter,
        segment_off_color(t),
        (active..n).map(place).collect(),
        None,
    );
    let painter = fill_rects(
        painter,
        t.base.led,
        (0..active).filter(|i| !is_hot(i)).map(place).collect(),
        glow,
    );
    fill_rects(
        painter,
        t.base.hot,
        (0..active).filter(is_hot).map(place).collect(),
        glow,
    )
}

/// A CPU meter `width` points wide: its segments, and four overflow ticks beside
/// them when `value` is above 100 percent.
pub fn cpu_segments(value: f32, n: usize, width: f32, height: f32, t: &Tokens) -> CanvasView {
    canvas(cpu_segments_painter(value, n, width, height, t))
        .w(px(width))
        .h(px(height))
        .flex_none()
}

/// The drawing of [`cpu_segments`].
pub fn cpu_segments_painter(value: f32, n: usize, width: f32, height: f32, t: &Tokens) -> Painter {
    let overflow = cpu_overflow(value);
    let count = cpu_segment_count(n, width, overflow > 0);
    let reserved = if overflow > 0 {
        CPU_OVERFLOW_WIDTH + CPU_OVERFLOW_GAP
    } else {
        0.
    };
    let painter = segments_painter(value, count, (width - reserved).max(0.), height, t);
    if overflow == 0 {
        return painter;
    }
    let left = width - CPU_OVERFLOW_WIDTH;
    let tick = |i: usize| rect(left + i as f32 * 3., 0., 2., height);
    let painter = fill_rects(
        painter,
        t.seg_off,
        (overflow..OVERFLOW_TICKS).map(tick).collect(),
        None,
    );
    fill_rects(
        painter,
        t.base.hot,
        (0..overflow).map(tick).collect(),
        glow::segment_glow(t.base.hot, t),
    )
}

/// Steps of a core bar, from the bottom.
pub const CORE_STEPS: usize = 12;
/// The space between two steps of a core bar, in points.
pub const CORE_STEP_GAP: f32 = 1.0;
/// The height of a core bank's bars, in points.
pub const CORE_BAR_HEIGHT: f32 = 36.0;

/// The value that draws a core bar as `value` does: the one of its lit steps,
/// or 100 for a core above 90 percent, whose top steps are hot.
pub fn core_shown(value: f32) -> f32 {
    if value > 90. {
        return 100.;
    }
    let lit = segment_fill(value, CORE_STEPS) as f32;
    (lit * 100. / CORE_STEPS as f32).min(90.)
}

/// The core bars of one bank on one canvas: a column of [`CORE_STEPS`] lit steps
/// for each of `values` (percent), side by side over `width` points with
/// [`CORE_CELL_GAP`] between them. A step below the value is lit, the top three
/// of a core above 90 percent are hot, the rest are unlit. Lit and hot steps
/// glow in the dark palettes.
pub fn core_bank_painter(values: &[f32], width: f32, height: f32, t: &Tokens) -> Painter {
    drawn();
    let painter = Painter::new();
    if values.is_empty() {
        return painter;
    }
    let cell = ((width - CORE_CELL_GAP * (values.len() - 1) as f32) / values.len() as f32).max(0.);
    let step = ((height - CORE_STEP_GAP * (CORE_STEPS - 1) as f32) / CORE_STEPS as f32).max(0.);
    let (mut off, mut lit, mut hot) = (Vec::new(), Vec::new(), Vec::new());
    for (core, &value) in values.iter().enumerate() {
        let active = (value.clamp(0., 100.) / 100. * CORE_STEPS as f32).round() as usize;
        for segment in 0..CORE_STEPS {
            let bounds = rect(
                core as f32 * (cell + CORE_CELL_GAP),
                (CORE_STEPS - 1 - segment) as f32 * (step + CORE_STEP_GAP),
                cell,
                step,
            );
            if value > 90. && segment >= 9 {
                hot.push(bounds);
            } else if segment < active {
                lit.push(bounds);
            } else {
                off.push(bounds);
            }
        }
    }
    let painter = fill_rects(painter, segment_off_color(t), off, None);
    let painter = fill_rects(painter, t.base.led, lit, glow::segment_glow(t.base.led, t));
    fill_rects(painter, t.base.hot, hot, glow::segment_glow(t.base.hot, t))
}

/// The canvas of one core bank, `width` points wide. It draws again when what
/// `values` or `tokens` read changes.
pub fn core_bank(
    values: impl Fn() -> Vec<f32> + 'static,
    width: f32,
    tokens: impl Fn() -> Tokens + 'static,
) -> CanvasView {
    // New values that light the same steps draw nothing again.
    let shown = computed(move || values().into_iter().map(core_shown).collect::<Vec<_>>());
    canvas(move || {
        shown.with(|values| core_bank_painter(values, width, CORE_BAR_HEIGHT, &tokens()))
    })
    .w(px(width))
    .h(px(CORE_BAR_HEIGHT))
    .flex_none()
}

/// A 6 point lamp: lit in `color` with a halo in the dark palettes, else the
/// unlit segment color.
pub fn lamp(color: u32, active: bool, t: &Tokens) -> View {
    let lamp =
        view()
            .w(px(6.))
            .h(px(6.))
            .flex_none()
            .bg(rgb(if active { color } else { t.seg_off }));
    if active && !t.light {
        lamp.shadow([BoxShadow {
            offset_x: Points::ZERO,
            offset_y: Points::ZERO,
            blur: px(6.),
            spread: px(1.),
            color: Color((color << 8) | 0x88),
            inset: false,
        }])
    } else {
        lamp
    }
}

/// The four corner screws of a panel, over its whole box. `section` names it in
/// tests (`<section>-screws`).
pub fn screws(t: &Tokens, section: &str) -> CanvasView {
    let t = *t;
    sized_canvas(move |size| screws_painter(size.width.0, size.height.0, &t))
        .test_id(&format!("{section}-screws"))
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::None)
}

/// The drawing of [`screws`] for a panel `width` by `height` points: a 7 point
/// ring and a 4 point slash in each corner (2 and 5 points from the left and
/// right edges, 5 from the top and bottom).
pub fn screws_painter(width: f32, height: f32, t: &Tokens) -> Painter {
    drawn();
    let corners =
        [(false, false), (true, false), (false, true), (true, true)].map(|(right, bottom)| {
            (
                if right { width - 5. - 7. } else { 2. },
                if bottom { height - 5. - 7. } else { 5. },
            )
        });
    let mut painter = Painter::new()
        .stroke_style(solid(t.rule_hi))
        .line_width(1.0)
        .begin_path();
    for (x, y) in corners {
        painter = painter
            .move_to(x + 6.5, y + 3.5)
            .arc(x + 3.5, y + 3.5, 3.0, 0.0, TAU);
    }
    painter = painter.stroke().fill_style(solid(t.rule_hi));
    for (x, y) in corners {
        for i in 0..4 {
            // The slash sits inside the ring's border: 1 + 1 points from its corner.
            painter = painter.fill_rect(x + 2. + i as f32, y + 2. + 3. - i as f32, 1., 1.);
        }
    }
    painter
}

/// Diagonal lines over the whole box, as a hatched fill.
pub fn hatch(color: u32) -> CanvasView {
    sized_canvas(move |size| hatch_painter(size.width.0, size.height.0, color))
        .flex_1()
        .h_full()
}

/// The drawing of [`hatch`] for a box `width` by `height` points.
pub fn hatch_painter(width: f32, height: f32, color: u32) -> Painter {
    drawn();
    let mut painter = Painter::new()
        .stroke_style(solid(color))
        .line_width(HATCH_WIDTH)
        .begin_path();
    for k in (0..(width + height) as usize).step_by(HATCH_PITCH as usize) {
        let k = k as f32;
        painter = painter
            .move_to((k - height).max(0.), k.min(height))
            .line_to(k.min(width), (k - width).max(0.));
    }
    painter.stroke()
}

/// A readout well: the recessed dark box behind readings, ground mixed with black
/// at 0.8, a 1 point black border, and in the dark palettes a dot mesh on a 3
/// point pitch behind its children.
pub fn well(t: &Tokens) -> View {
    let well = view()
        .relative()
        .overflow_hidden()
        .flex_col()
        .flex_none()
        .gap(px(6.))
        .px(px(12.))
        .py(px(10.))
        .bg(rgb(t.readout))
        .border_1()
        .border_color(rgb(t.well_rule));
    if t.light {
        return well;
    }
    well.child(well_dots(t))
}

/// The dot mesh over the whole box of a well. Only the dark palettes have it.
pub fn well_dots(t: &Tokens) -> CanvasView {
    let color = dot_mesh_color(t);
    sized_canvas(move |size| dot_mesh_painter(size.width.0, size.height.0, color))
        .test_id("well-dots")
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::None)
}

/// The dot mesh for a well `width` by `height` points, as dashed lines: one
/// stroke of a 0.8 point line with 0.8 point dashes 2.2 points apart for each row,
/// where the GPUI app fills one square per dot.
pub fn dot_mesh_painter(width: f32, height: f32, color: u32) -> Painter {
    drawn();
    let mut painter = Painter::new()
        .stroke_style(solid(color))
        .line_width(DOT_SIZE)
        .line_dash(&[Points(DOT_SIZE), Points(DOT_PITCH - DOT_SIZE)])
        .begin_path();
    for y in (0..height as usize).step_by(DOT_PITCH as usize) {
        let y = y as f32 + DOT_SIZE / 2.;
        painter = painter.move_to(0., y).line_to(width, y);
    }
    painter.stroke()
}

/// An outlined rack button: square, 1 point rule border, bold 10 point Archivo
/// Labels. Its colors read `tokens`, so a palette edit repaints it in place.
/// The caller adds `on_press` and its size when it needs one.
pub fn rack_button(label: impl Into<SharedString>, tokens: Signal<Tokens>) -> View {
    view()
        .flex_row()
        .items_center()
        .justify_center()
        .h(px(32.))
        .px(px(10.))
        .border_1()
        .border_color(move || rgb(tokens.get().rule_hi))
        .cursor(Cursor::Pointer)
        .hover(move |style| style.bg(move || rgb(tokens.get().plate2)))
        .child(
            text(label.into())
                .font_family(ARCHIVO_LABELS)
                .font_weight(FontWeight::BOLD)
                .text_size(px(10.))
                .text_color(move || rgb(tokens.get().base.silk))
                .whitespace_nowrap(),
        )
}

/// A tracked uppercase label in bold Archivo Labels. Its color reads `tokens`,
/// so a palette edit repaints it in place.
pub fn label(content: &str, tokens: Signal<Tokens>) -> Text {
    label_style(text(tracked(content)), tokens)
}

/// A tracked label that wraps at its spaces only. Tracking puts a hair space
/// between letters, and a line may break after one: a word joiner after each hair
/// space forbids that, so a line breaks at a real space or not at all.
pub fn label_wrapping(content: &str, tokens: Signal<Tokens>) -> Text {
    label_style(text(unbreakable(&tracked(content))), tokens)
}

/// `tracked` text with a word joiner after every hair space.
pub fn unbreakable(tracked: &str) -> String {
    tracked.replace('\u{200a}', "\u{200a}\u{2060}")
}

/// A label whose text follows what `content` reads.
pub fn label_of(content: impl Fn() -> String + 'static, tokens: Signal<Tokens>) -> Text {
    label_style(text(move || tracked(content())), tokens)
}

fn label_style(label: Text, tokens: Signal<Tokens>) -> Text {
    label
        .font_family(ARCHIVO_LABELS)
        .font_weight(FontWeight::BOLD)
        .text_size(px(10.))
        .text_color(move || rgb(tokens.get().silk_dim))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shown_cpu_draws_the_meter_as_the_value_does() {
        let t = gtop_model::palette::presets()[0].base.tokens();
        for (n, width) in [(18, 78.), (14, 69.)] {
            for tenth in 0..6000 {
                let value = tenth as f32 / 10.;
                let draw = |value| cpu_segments_painter(value, n, width, 12., &t).finish();
                let shown = cpu_shown(value, n);
                assert!(
                    draw(shown) == draw(value),
                    "{value} of {n} shows as {shown}"
                );
                assert_eq!(shown > 400., value > 400., "{value}");
            }
        }
    }

    #[test]
    fn the_shown_load_draws_a_core_bar_as_the_value_does() {
        let t = gtop_model::palette::presets()[0].base.tokens();
        for tenth in 0..1100 {
            let value = tenth as f32 / 10.;
            let draw = |value| core_bank_painter(&[value], 10., 36., &t).finish();
            assert!(draw(core_shown(value)) == draw(value), "{value}");
        }
    }

    #[test]
    fn a_wrapping_label_has_no_break_inside_a_word() {
        let shown = unbreakable(&tracked("OPEN IT"));
        let chars: Vec<char> = shown.chars().collect();
        for (at, c) in chars.iter().enumerate() {
            if *c == '\u{200a}' {
                assert_eq!(chars.get(at + 1), Some(&'\u{2060}'), "{shown:?} at {at}");
            }
        }
        assert!(shown.contains(' '), "the real space stays a break point");
    }

    #[test]
    fn segment_fill_uses_a_hundred_percent_as_full_scale() {
        assert_eq!(segment_fill(0., 18), 0);
        assert_eq!(segment_fill(54., 18), 10);
        assert_eq!(segment_fill(100., 18), 18);
        assert_eq!(segment_fill(104., 18), 18);
        assert_eq!(segment_fill(400., 18), 18);
        assert_eq!(segment_fill(f32::NAN, 18), 0);
        assert_eq!(segment_fill(-4., 18), 0);
        assert_eq!(segment_fill(50., 0), 0);
    }

    #[test]
    fn overflow_counts_each_further_hundred_up_to_four_ticks() {
        let ticks = [0., 100., 100.5, 200., 250., 400., 401., 1000.].map(cpu_overflow);
        assert_eq!(ticks, [0, 0, 1, 1, 2, 3, 4, 4]);
        assert_eq!(cpu_overflow(f32::NAN), 0);
        assert_eq!(cpu_overflow(f32::INFINITY), 0);
    }

    #[test]
    fn narrow_meters_keep_one_point_segments_and_the_overflow_room() {
        assert_eq!(cpu_segment_count(18, 200., false), 18);
        assert_eq!(cpu_segment_count(18, 40., true), 9);
        assert_eq!(cpu_segment_count(18, 5., true), 0);
        assert_eq!(cpu_segment_count(18, 0., false), 0);
    }

    #[test]
    fn the_unit_glyph_box_keeps_the_ten_to_fourteen_ratio() {
        let bounds = unit_glyph_bounds(42.);
        assert_eq!(bounds.top, 42. * 0.155);
        assert!((bounds.width / bounds.height - 10. / 14.).abs() < 1e-6);
        assert!((bounds.height - 42. * 0.69).abs() < 1e-4);
    }

    #[test]
    fn the_ghost_keeps_signs_and_turns_digits_into_eights() {
        assert_eq!(ghost_text("12.5 %", false), "88.8 %");
        assert_eq!(ghost_text(" 5", false), " 8");
        assert_eq!(ghost_text(" 5", true), "88");
    }

    #[test]
    fn digit_boxes_are_at_least_three_digits_wide() {
        assert!((vfd_digit_width(10., 1) - 21.6).abs() < 1e-4);
        assert!((vfd_digit_width(10., 4) - 28.8).abs() < 1e-4);
    }
}

//! The VFD primitives, proved without a window: the draw commands of each canvas
//! widget (`Painter::finish`), and the whole set mounted headless in the Amber
//! and Aluminium palettes. Glow is present in Amber and absent in Aluminium.
//!
//! What no headless run can show: how the blurred `text_shadow` and
//! `Painter::shadow` look and cost on AppKit (plan E1). The commands counted here
//! are what the platform gets; the windowed measurement is the user's step.

use gtop_model::palette::{Tokens, presets};
use gtop_nsh::{
    glow::{self, Face},
    vfd,
};
use nsh_core::{
    Color, Size,
    canvas::{CanvasOp, Num, PathOp},
    prelude::*,
};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

fn tokens(name: &str) -> Tokens {
    presets()
        .into_iter()
        .find(|p| p.name == name)
        .unwrap()
        .base
        .tokens()
}

fn ops(painter: Painter) -> Vec<CanvasOp> {
    painter.finish().ops
}

fn color(rgb: u32, alpha: u32) -> Color {
    Color((rgb << 8) | alpha)
}

fn fills(ops: &[CanvasOp]) -> usize {
    ops.iter()
        .filter(|op| matches!(op, CanvasOp::Fill(..) | CanvasOp::FillRect(_)))
        .count()
}

fn strokes(ops: &[CanvasOp]) -> usize {
    ops.iter()
        .filter(|op| matches!(op, CanvasOp::Stroke(_)))
        .count()
}

fn paths(ops: &[CanvasOp], is: impl Fn(&PathOp) -> bool) -> usize {
    ops.iter()
        .filter(|op| matches!(op, CanvasOp::Path(path) if is(path)))
        .count()
}

fn rects(ops: &[CanvasOp]) -> usize {
    paths(ops, |p| matches!(p, PathOp::Rect(_)))
}

fn arcs(ops: &[CanvasOp]) -> usize {
    paths(ops, |p| matches!(p, PathOp::Arc { .. }))
}

/// The fill colors in the order they are set.
fn fill_colors(ops: &[CanvasOp]) -> Vec<Color> {
    ops.iter()
        .filter_map(|op| match op {
            CanvasOp::FillStyle(nsh_core::canvas::Paint::Color(c)) => Some(*c),
            _ => None,
        })
        .collect()
}

/// The shadows the drawing turns on, as (color, blur): the ones that show.
fn shadows(ops: &[CanvasOp]) -> Vec<(Color, f32)> {
    let mut found = Vec::new();
    let mut last = Color::TRANSPARENT;
    for op in ops {
        match op {
            CanvasOp::ShadowColor(c) => last = *c,
            CanvasOp::ShadowBlur(blur) if !last.is_transparent() && blur.0 > 0.0 => {
                found.push((last, blur.0));
            }
            _ => {}
        }
    }
    found
}

fn has_shadow_ops(ops: &[CanvasOp]) -> bool {
    ops.iter().any(|op| {
        matches!(
            op,
            CanvasOp::ShadowColor(_) | CanvasOp::ShadowBlur(_) | CanvasOp::ShadowOffset(_)
        )
    })
}

#[test]
fn a_meter_is_one_fill_per_color_with_glow_in_amber_only() {
    let (amber, aluminium) = (tokens("Amber"), tokens("Aluminium"));
    let lit = ops(vfd::segments_painter(55., 18, 200., 8., &amber));
    // 10 of 18 lit (none hot), 8 unlit.
    assert_eq!(fills(&lit), 2);
    assert_eq!(rects(&lit), 18);
    let off = vfd::segment_off_color(&amber);
    assert_eq!(
        fill_colors(&lit),
        [color(off, 0xff), color(amber.base.led, 0xff)]
    );
    assert_eq!(shadows(&lit), [(color(amber.base.led, 153), 4.0)]);

    let plain = ops(vfd::segments_painter(55., 18, 200., 8., &aluminium));
    assert_eq!(fills(&plain), 2);
    assert_eq!(rects(&plain), 18);
    assert!(!has_shadow_ops(&plain), "{plain:?}");
    assert_ne!(
        fill_colors(&plain)[1],
        fill_colors(&lit)[1],
        "the palettes' led colors differ"
    );

    // Full: the last 15 percent (segments 16 and 17 of 18) are hot, and glow in led.
    let full = ops(vfd::segments_painter(100., 18, 200., 8., &amber));
    assert_eq!(fills(&full), 2);
    assert_eq!(
        fill_colors(&full),
        [color(amber.base.led, 0xff), color(amber.base.hot, 0xff)]
    );
    assert_eq!(shadows(&full).len(), 2);
    assert!(
        shadows(&full)
            .iter()
            .all(|&(c, blur)| c == color(amber.base.led, 153) && blur == 4.0)
    );
    println!(
        "E1 segments: amber {} ops ({} fills, {} shadows), aluminium {} ops (0 shadows)",
        lit.len(),
        fills(&lit),
        shadows(&lit).len(),
        plain.len()
    );
}

#[test]
fn an_empty_or_nan_meter_draws_only_the_unlit_segments() {
    let amber = tokens("Amber");
    assert!(ops(vfd::segments_painter(0., 0, 100., 8., &amber)).is_empty());
    for value in [0., f32::NAN, -3.] {
        let drawn = ops(vfd::segments_painter(value, 12, 100., 8., &amber));
        assert_eq!(fills(&drawn), 1, "{value}");
        assert_eq!(rects(&drawn), 12);
        assert!(shadows(&drawn).is_empty());
    }
}

#[test]
fn the_core_bars_of_a_bank_are_one_canvas_of_twelve_steps_a_core_in_three_fills() {
    let amber = tokens("Amber");
    // 0 percent: all unlit. 50: six lit. 100: nine lit and the top three hot.
    let drawn = ops(vfd::core_bank_painter(
        &[0., 50., 100.],
        100.,
        vfd::CORE_BAR_HEIGHT,
        &amber,
    ));
    assert_eq!(rects(&drawn), 3 * vfd::CORE_STEPS);
    // The unlit steps, the lit ones and the hot ones: a fill each. The lit and the
    // hot fills glow in a dark palette; the unlit fill never does.
    assert_eq!(fills(&drawn), 3);
    assert_eq!(shadows(&drawn).len(), 2);
    let aluminium = tokens("Aluminium");
    let light = ops(vfd::core_bank_painter(
        &[0., 50., 100.],
        100.,
        vfd::CORE_BAR_HEIGHT,
        &aluminium,
    ));
    assert!(shadows(&light).is_empty());
    assert_eq!(
        fill_colors(&drawn),
        [
            color(vfd::segment_off_color(&amber), 0xff),
            color(amber.base.led, 0xff),
            color(amber.base.hot, 0xff)
        ]
    );
    assert!(
        ops(vfd::core_bank_painter(
            &[],
            100.,
            vfd::CORE_BAR_HEIGHT,
            &amber
        ))
        .is_empty()
    );
}

#[test]
fn a_cpu_meter_over_a_hundred_percent_adds_hot_overflow_ticks() {
    let amber = tokens("Amber");
    let aluminium = tokens("Aluminium");
    // 250 percent: all 18 segments lit, two of the four ticks lit.
    let over = ops(vfd::cpu_segments_painter(250., 18, 120., 8., &amber));
    // lit segments, hot segments, unlit ticks, lit ticks.
    assert_eq!(fills(&over), 4);
    assert_eq!(rects(&over), 18 + 4);
    let shadows = shadows(&over);
    assert_eq!(shadows.len(), 3);
    assert_eq!(
        shadows.last().copied(),
        Some((color(amber.base.hot, 153), 4.0)),
        "the lit ticks glow in hot"
    );
    assert_eq!(
        fill_colors(&over)[2..],
        [color(amber.seg_off, 0xff), color(amber.base.hot, 0xff)]
    );
    let plain = ops(vfd::cpu_segments_painter(250., 18, 120., 8., &aluminium));
    assert_eq!(fills(&plain), 4);
    assert!(!has_shadow_ops(&plain));

    // At or under a hundred percent there are no ticks: the same drawing as segments.
    for value in [0., 50., 100.] {
        assert_eq!(
            vfd::cpu_segments_painter(value, 18, 120., 8., &amber).finish(),
            vfd::segments_painter(value, 18, 120., 8., &amber).finish(),
            "{value}"
        );
    }
    // Narrow: the segments give way to the ticks' room (27 points hold 9 segments).
    let narrow = ops(vfd::cpu_segments_painter(150., 18, 40., 8., &amber));
    assert_eq!(rects(&narrow), 9 + 4);
}

#[test]
fn a_unit_glyph_is_its_authored_dots_and_the_ghost_of_the_rest_in_amber_only() {
    let (amber, aluminium) = (tokens("Amber"), tokens("Aluminium"));
    let percent = ops(vfd::unit_glyph_painter('%', 40., false, &amber));
    // 13 of the 35 dots of '%' are lit.
    assert_eq!(arcs(&percent), 35);
    assert_eq!(fills(&percent), 2);
    assert_eq!(
        fill_colors(&percent),
        [
            color(vfd::ghost_color(&amber), 0xff),
            color(amber.base.led, 0xff)
        ]
    );
    assert_eq!(shadows(&percent), [(color(amber.base.led, 153), 8.0)]);

    let hot = ops(vfd::unit_glyph_painter('%', 40., true, &amber));
    assert_eq!(shadows(&hot), [(color(amber.base.hot, 166), 8.0)]);

    let plain = ops(vfd::unit_glyph_painter('%', 40., false, &aluminium));
    assert_eq!(arcs(&plain), 13);
    assert_eq!(fills(&plain), 1);
    assert!(!has_shadow_ops(&plain));

    // The degree sign lights dots in its first four rows only.
    let degree = ops(vfd::unit_glyph_painter('°', 40., false, &aluminium));
    assert_eq!(arcs(&degree), 8);
    assert!(ops(vfd::unit_glyph_painter('x', 40., false, &amber)).is_empty());
    println!(
        "E1 unit glyph '%': amber {} ops (1 shadow fill of 13 dots), aluminium {} ops",
        percent.len(),
        plain.len()
    );
}

#[test]
fn the_dot_mesh_is_one_dashed_stroke_with_a_row_per_three_points() {
    let amber = tokens("Amber");
    let mesh = vfd::dot_mesh_color(&amber);
    let drawn = ops(vfd::dot_mesh_painter(300., 30., mesh));
    assert_eq!(strokes(&drawn), 1);
    assert_eq!(paths(&drawn, |p| matches!(p, PathOp::MoveTo(..))), 10);
    assert_eq!(paths(&drawn, |p| matches!(p, PathOp::LineTo(..))), 10);
    assert!(drawn.iter().any(
        |op| matches!(op, CanvasOp::LineDash(dash) if dash.as_ref() == [Points(0.8), Points(2.2)])
    ));
    // One square per dot would be 100 per row, 1000 rects, as the GPUI app builds it.
    println!(
        "E1 dot mesh 300x30: {} ops as dashed rows, 1000 squares as dots",
        drawn.len()
    );
    assert!(drawn.len() < 30);
}

#[test]
fn hatch_lines_run_every_five_points_along_the_diagonal() {
    let drawn = ops(vfd::hatch_painter(20., 10., 0xff00ff));
    // k = 0, 5, ... 25 for a 30 point diagonal sum.
    assert_eq!(paths(&drawn, |p| matches!(p, PathOp::MoveTo(..))), 6);
    assert_eq!(strokes(&drawn), 1);
    let moves: Vec<_> = drawn
        .iter()
        .filter_map(|op| match op {
            CanvasOp::Path(PathOp::MoveTo(x, y)) => Some((*x, *y)),
            _ => None,
        })
        .collect();
    assert_eq!(moves[1], (Num::Const(0.), Num::Const(5.)));
    assert_eq!(moves[3], (Num::Const(5.), Num::Const(10.)));
    assert!(drawn.contains(&CanvasOp::LineWidth(Num::Const(2.))));
}

#[test]
fn screws_are_four_rings_and_four_slashes_inside_the_panel_corners() {
    let t = tokens("Amber");
    let drawn = ops(vfd::screws_painter(100., 80., &t));
    assert_eq!(arcs(&drawn), 4);
    assert_eq!(strokes(&drawn), 1);
    assert_eq!(fills(&drawn), 16);
    let first = drawn.iter().find_map(|op| match op {
        CanvasOp::Path(PathOp::Arc { x, y, radius, .. }) => Some((*x, *y, *radius)),
        _ => None,
    });
    assert_eq!(
        first,
        Some((Num::Const(5.5), Num::Const(8.5), Num::Const(3.)))
    );
    let last_arc = drawn.iter().rev().find_map(|op| match op {
        CanvasOp::Path(PathOp::Arc { x, y, .. }) => Some((*x, *y)),
        _ => None,
    });
    // Bottom right: 5 points from both edges, 7 points wide.
    assert_eq!(last_arc, Some((Num::Const(91.5), Num::Const(71.5))));
}

#[test]
fn the_text_glow_follows_the_lit_color_and_is_off_in_light_palettes() {
    let (amber, aluminium) = (tokens("Amber"), tokens("Aluminium"));
    let shadow = glow::text_glow(Face::Display, true, &amber)
        .unwrap()
        .text_shadow();
    assert_eq!(shadow.color, color(amber.base.hot, 166));
    assert_eq!(
        (shadow.offset_x, shadow.offset_y),
        (Points::ZERO, Points::ZERO)
    );
    assert_eq!(shadow.radius, Points(8.0));
    assert!(glow::text_glow(Face::Mono, false, &aluminium).is_none());
}

// The whole set, mounted headless.

fn gallery(t: Tokens) -> impl IntoElement {
    let live = signal_with(t, SignalEquals::Never);
    view()
        .flex_col()
        .items_start()
        .w(px(600.))
        .gap(px(6.))
        .bg(rgb(t.base.ground))
        .child(vfd::lit("1234", 42., false, &t).test_id("lit"))
        .child(vfd::lit("98", 22., true, &t).test_id("lit-hot"))
        .child(vfd::lit_unit("5", '%', 40., false, &t).test_id("lit-unit"))
        .child(vfd::lit_unit("72", '°', 40., true, &t).test_id("lit-degree"))
        .child(vfd::segments(55., 18, 8., &t).test_id("segments"))
        .child(vfd::cpu_segments(250., 18, 120., 8., &t).test_id("cpu-segments"))
        .child(
            view()
                .flex_row()
                .gap(px(6.))
                .child(vfd::lamp(t.base.ok, true, &t).test_id("lamp-on"))
                .child(vfd::lamp(t.base.ok, false, &t).test_id("lamp-off")),
        )
        .child(vfd::keycap("ESC", "close", &t))
        .child(vfd::label("CPU", live))
        .child(vfd::rack_button("KILL · X", live).test_id("button"))
        .child(
            vfd::well(&t)
                .test_id("well")
                .child(vfd::lit("42", 22., false, &t).test_id("in-well")),
        )
        .child(
            view()
                .relative()
                .w(px(120.))
                .h(px(60.))
                .child(vfd::screws(&t, "panel")),
        )
        .child(
            view()
                .w(px(80.))
                .h(px(20.))
                .flex_row()
                .child(vfd::hatch(t.rule_hi)),
        )
}

#[component]
fn AmberGallery() -> impl IntoElement {
    gallery(tokens("Amber"))
}

#[component]
fn AluminiumGallery() -> impl IntoElement {
    gallery(tokens("Aluminium"))
}

fn mount<C: Component + 'static>() -> Headless
where
    C::Props: Default,
{
    let engine = EngineConfig {
        viewport: Size::new(px(600.0), px(700.0)),
        ..EngineConfig::new(windowed_root::<C>())
    };
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    app
}

fn texts(app: &Headless) -> Vec<String> {
    app.screen().texts().into_iter().map(String::from).collect()
}

#[test]
fn amber_shows_the_ghost_digits_and_aluminium_does_not() {
    let amber = texts(&mount::<AmberGallery>());
    let aluminium = texts(&mount::<AluminiumGallery>());
    for shown in ["1234", "98", "72", "42", "ESC", "close", "KILL · X"] {
        assert!(
            amber.iter().any(|t| t.trim() == shown),
            "amber lacks {shown}: {amber:?}"
        );
        assert!(
            aluminium.iter().any(|t| t.trim() == shown),
            "aluminium lacks {shown}: {aluminium:?}"
        );
    }
    // The ghost is every digit as an 8; a blank in a unit readout is one too.
    for ghost in ["8888", "88", "888"] {
        assert!(
            amber.iter().any(|t| t == ghost),
            "amber lacks ghost {ghost}: {amber:?}"
        );
        assert!(
            !aluminium.iter().any(|t| t == ghost),
            "aluminium has ghost {ghost}"
        );
    }
    // Five readings, five ghosts: lit, lit-hot, two unit readouts and the one in the well.
    assert_eq!(amber.len() - aluminium.len(), 5);
}

#[test]
fn the_lit_text_has_the_doto_style_and_the_led_color() {
    let amber = tokens("Amber");
    let app = mount::<AmberGallery>();
    let screen = app.screen();
    let lit = screen.span_style("text:1234").unwrap();
    assert_eq!(lit.color.0, (amber.base.led << 8) | 0xff);
    assert_eq!(lit.font_size.0, 42.0);
    assert_eq!(lit.font_weight, 900);
    assert_eq!(lit.line_height.0, 42.0);
    assert_eq!(
        lit.font_family.as_ref().map(|f| f.name().to_string()),
        Some("Doto Display".to_string())
    );
    let hot = screen.span_style("text:98").unwrap();
    assert_eq!(hot.color.0, (amber.base.hot << 8) | 0xff);
}

#[test]
fn the_unit_readout_is_three_digit_boxes_plus_the_glyph_canvas_in_both_palettes() {
    let bounds = |app: &Headless, id: &str| {
        app.screen()
            .layout(&format!("id:{id}"))
            .unwrap()
            .unwrap()
            .bounds
    };
    let (amber, aluminium) = (mount::<AmberGallery>(), mount::<AluminiumGallery>());
    let glyph = gtop_model::rack_model::unit_glyph_bounds(40.);
    // 3 digits at 0.72 em, the glyph's 0.12 em margin, the glyph canvas; 40 points high.
    let width = gtop_model::rack_model::vfd_digit_width(40., 3) + 40. * 0.12 + glyph.width;
    for app in [&amber, &aluminium] {
        let unit = bounds(app, "lit-unit");
        // Layout rounds to whole points: 110.9 shows as 111.
        assert!((unit.size.width.0 - width).abs() < 0.5, "{:?}", unit.size);
        assert_eq!(unit.size.height.0, 40.0);
    }
    for id in [
        "lit",
        "lit-hot",
        "lit-degree",
        "segments",
        "cpu-segments",
        "button",
    ] {
        assert_eq!(
            bounds(&amber, id).size,
            bounds(&aluminium, id).size,
            "{id}: the palettes keep the same geometry"
        );
    }
    let cpu = bounds(&amber, "cpu-segments");
    assert_eq!((cpu.size.width.0, cpu.size.height.0), (120.0, 8.0));
    let lamp = bounds(&amber, "lamp-on");
    assert_eq!((lamp.size.width.0, lamp.size.height.0), (6.0, 6.0));
    let button = bounds(&amber, "button");
    assert_eq!(button.size.height.0, 32.0);
}

#[test]
fn only_the_dark_well_has_a_dot_mesh() {
    let amber = mount::<AmberGallery>();
    let aluminium = mount::<AluminiumGallery>();
    assert_eq!(amber.screen().count("id:well-dots").unwrap(), 1);
    assert_eq!(aluminium.screen().count("id:well-dots").unwrap(), 0);
    for app in [&amber, &aluminium] {
        assert_eq!(app.screen().count("id:panel-screws").unwrap(), 1);
        let well = app.screen().layout("id:well").unwrap().unwrap().bounds;
        let content = app.screen().layout("id:in-well").unwrap().unwrap().bounds;
        // 12 points of side padding and a 1 point border.
        assert_eq!(content.origin.x.0 - well.origin.x.0, 13.0);
    }
}

/// A label and a button that read a tokens signal, and a view that changes it.
#[component]
fn LiveSet() -> impl IntoElement {
    let live = signal_with(tokens("Amber"), SignalEquals::Never);
    view()
        .flex_col()
        .child(vfd::label("CPU", live))
        .child(vfd::rack_button("KILL", live).test_id("button"))
        .child(
            view()
                .test_id("switch")
                .w(px(20.))
                .h(px(20.))
                .on_press(move || live.set(tokens("Aluminium"))),
        )
}

#[test]
fn the_label_and_the_rack_button_follow_the_tokens_signal() {
    let (amber, aluminium) = (tokens("Amber"), tokens("Aluminium"));
    let mut app = mount::<LiveSet>();
    let label = format!("text:{}", gtop_model::format::tracked("CPU"));
    let colors = |app: &Headless| {
        let screen = app.screen();
        (
            screen.span_style(&label).unwrap().color.0 >> 8,
            screen.span_style("text:KILL").unwrap().color.0 >> 8,
        )
    };
    assert_eq!(colors(&app), (amber.silk_dim, amber.base.silk));

    app.press("id:switch").unwrap();
    app.wait(std::time::Duration::from_millis(100)).unwrap();
    assert_eq!(colors(&app), (aluminium.silk_dim, aluminium.base.silk));
}

//! Glow, the halo of the VFD world, with the radii and opacities of DESIGN.md.
//!
//! GPUI had no text shadow, so the GPUI app rasterizes and caches blurred font
//! outlines (`crates/gtop/src/glow.rs`). NSH has the native effect, so none of
//! that cache exists here. Text takes `text_shadow`, canvases take
//! `Painter::shadow` (plan E1: the windowed cost and look are the user's step).
//!
//! Light palettes have no glow at all: every function answers `None` or the
//! plain element for them.

use gtop_model::palette::Tokens;
use nsh_core::{Color, Point, Points, TextShadow, prelude::*};

/// Display glow (Doto) blur radius, in points.
pub const DISPLAY_RADIUS: f32 = 8.0;
/// Display glow opacity.
pub const DISPLAY_OPACITY: f32 = 0.60;
/// Display glow opacity of a hot reading.
pub const DISPLAY_HOT_OPACITY: f32 = 0.65;
/// Mono glow (JetBrains Mono) blur radius, in points.
pub const MONO_RADIUS: f32 = 6.0;
/// Mono glow opacity.
pub const MONO_OPACITY: f32 = 0.45;
/// Glow radius of the canvas unit glyphs, in points.
pub const UNIT_RADIUS: f32 = 8.0;
/// Glow radius of an active meter segment, in points.
pub const SEGMENT_RADIUS: f32 = 4.0;
/// Glow opacity of an active meter segment.
pub const SEGMENT_OPACITY: f32 = 0.60;

/// The font face a text glow is for: the display face and the mono face have
/// their own radius and opacity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    Display,
    Mono,
}

/// A halo: an `0xRRGGBB` color, a blur radius in points and an opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glow {
    pub color: u32,
    pub radius: f32,
    pub opacity: f32,
}

impl Glow {
    /// The color with its opacity as alpha, as the GPUI app's `glow::shadow`
    /// byte: 0.60 is 153, 0.65 is 166 and 0.45 is 115.
    pub fn rgba(self) -> Color {
        let alpha = (self.opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
        Color((self.color << 8) | alpha)
    }

    /// The same halo behind text.
    pub fn text_shadow(self) -> TextShadow {
        TextShadow {
            color: self.rgba(),
            offset_x: Points::ZERO,
            offset_y: Points::ZERO,
            radius: Points(self.radius),
        }
    }
}

/// The halo of a text in `face`, in the lit color or the hot one. `None` in a
/// light palette.
pub fn text_glow(face: Face, hot: bool, t: &Tokens) -> Option<Glow> {
    if t.light {
        return None;
    }
    let color = lit_color(hot, t);
    Some(match face {
        Face::Display => Glow {
            color,
            radius: DISPLAY_RADIUS,
            opacity: if hot {
                DISPLAY_HOT_OPACITY
            } else {
                DISPLAY_OPACITY
            },
        },
        Face::Mono => Glow {
            color,
            radius: MONO_RADIUS,
            opacity: MONO_OPACITY,
        },
    })
}

/// The halo of the canvas unit glyphs. `None` in a light palette.
pub fn unit_glow(hot: bool, t: &Tokens) -> Option<Glow> {
    (!t.light).then(|| Glow {
        color: lit_color(hot, t),
        radius: UNIT_RADIUS,
        opacity: if hot {
            DISPLAY_HOT_OPACITY
        } else {
            DISPLAY_OPACITY
        },
    })
}

/// The halo of an active meter segment in `color`. `None` in a light palette.
pub fn segment_glow(color: u32, t: &Tokens) -> Option<Glow> {
    (!t.light).then_some(Glow {
        color,
        radius: SEGMENT_RADIUS,
        opacity: SEGMENT_OPACITY,
    })
}

/// The lit ink of a reading: the hot color or the led one.
pub fn lit_color(hot: bool, t: &Tokens) -> u32 {
    if hot { t.base.hot } else { t.base.led }
}

/// `content` with its halo, for the caller to style: the font, size and color
/// stay the caller's. The glow follows the lit color of `hot`, not the color
/// the caller gives the text.
pub fn text(content: impl Into<SharedString>, face: Face, hot: bool, t: &Tokens) -> Text {
    let text = nsh_core::prelude::text(content.into());
    match text_glow(face, hot, t) {
        Some(glow) => text.text_shadow([glow.text_shadow()]),
        None => text,
    }
}

/// Paints what `draw` adds with `glow` behind it, and leaves the painter's
/// shadow state as it was. No glow: `draw` alone.
pub fn glowing(
    painter: Painter,
    glow: Option<Glow>,
    draw: impl FnOnce(Painter) -> Painter,
) -> Painter {
    match glow {
        Some(glow) => draw(painter.save().shadow(
            glow.rgba(),
            Points(glow.radius),
            Point::new(Points::ZERO, Points::ZERO),
        ))
        .restore(),
        None => draw(painter),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtop_model::palette::presets;

    fn tokens(name: &str) -> Tokens {
        presets()
            .into_iter()
            .find(|p| p.name == name)
            .unwrap()
            .base
            .tokens()
    }

    #[test]
    fn the_radii_and_opacities_are_those_of_design_md() {
        let amber = tokens("Amber");
        let display = text_glow(Face::Display, false, &amber).unwrap();
        assert_eq!((display.radius, display.opacity), (8.0, 0.60));
        assert_eq!(display.rgba(), Color(0xffb0_0099));
        let hot = text_glow(Face::Display, true, &amber).unwrap();
        assert_eq!((hot.radius, hot.opacity), (8.0, 0.65));
        assert_eq!(hot.rgba(), Color(0xff3b_1fa6));
        let mono = text_glow(Face::Mono, false, &amber).unwrap();
        assert_eq!((mono.radius, mono.opacity), (6.0, 0.45));
        assert_eq!(mono.rgba(), Color(0xffb0_0073));
        assert_eq!(unit_glow(false, &amber).unwrap().radius, 8.0);
        assert_eq!(segment_glow(amber.base.led, &amber).unwrap().radius, 4.0);
    }

    #[test]
    fn light_palettes_have_no_glow() {
        let light = tokens("Aluminium");
        assert!(light.light);
        assert_eq!(text_glow(Face::Display, false, &light), None);
        assert_eq!(text_glow(Face::Mono, true, &light), None);
        assert_eq!(unit_glow(true, &light), None);
        assert_eq!(segment_glow(light.base.led, &light), None);
    }
}

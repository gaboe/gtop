//! Theme tokens, the appearance they ask for, and the five bundled fonts.

use gtop_model::palette::{Base, Tokens, presets};
use nsh_core::{
    element::{register_font, set_color_scheme},
    platform::Appearance,
};

pub const DOTO_DISPLAY: &str = "Doto Display";
pub const ARCHIVO_DISPLAY: &str = "Archivo Display";
pub const JETBRAINS_MONO: &str = "JetBrains Mono";
pub const ARCHIVO_LABELS: &str = "Archivo Labels";
pub const SILKSCREEN: &str = "Silkscreen";

/// The bundled faces, the same files the GPUI app registers.
const FONTS: [&[u8]; 5] = [
    include_bytes!("../../gtop/assets/fonts/DotoDisplay.ttf"),
    include_bytes!("../../gtop/assets/fonts/ArchivoDisplay.ttf"),
    include_bytes!("../../gtop/assets/fonts/JetBrainsMono.ttf"),
    include_bytes!("../../gtop/assets/fonts/ArchivoLabels.ttf"),
    include_bytes!("../../gtop/assets/fonts/Silkscreen.ttf"),
];

/// The palette a fresh install starts with.
pub fn default_base() -> Base {
    presets()[0].base
}

/// The appearance a palette asks for: light grounds get the light one.
pub fn appearance(tokens: &Tokens) -> Appearance {
    if tokens.light {
        Appearance::Light
    } else {
        Appearance::Dark
    }
}

/// Shows the running app in the appearance of `tokens`.
pub fn apply_appearance(tokens: &Tokens) {
    set_color_scheme(appearance(tokens));
}

/// Registers the five faces one after the other and gives the family names the
/// engine answers, or the first refusal.
pub async fn register_fonts() -> Result<Vec<String>, String> {
    let mut families = Vec::with_capacity(FONTS.len());
    for bytes in FONTS {
        families.push(register_font(bytes.to_vec()).await?);
    }
    Ok(families)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_palettes_ask_for_the_light_appearance() {
        for palette in presets() {
            let tokens = palette.base.tokens();
            assert_eq!(
                appearance(&tokens),
                if tokens.light {
                    Appearance::Light
                } else {
                    Appearance::Dark
                },
                "{}",
                palette.name
            );
        }
        assert_eq!(appearance(&default_base().tokens()), Appearance::Dark);
    }
}

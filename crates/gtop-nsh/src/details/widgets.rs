//! Small widgets of the details panel.

use super::*;

pub(super) fn label(tokens: Signal<Tokens>, content: impl IntoReactive<SharedString>) -> Text {
    text(content)
        .font_family(ARCHIVO_LABELS)
        .font_weight(FontWeight::BOLD)
        .text_size(px(10.0))
        .text_color(move || rgb(tokens.get().silk_dim))
}

/// A section with no rule under it.
pub(super) fn section_body() -> View {
    view().flex_col().flex_none().px(px(12.0)).py(px(10.0))
}

/// A section with a rule under it.
pub(super) fn section(tokens: Signal<Tokens>) -> View {
    section_body()
        .border_b_1()
        .border_color(move || rgb(tokens.get().rule))
}

/// A readout: its name above its lit value; a value ending in a percent sign
/// gets the unit glyph.
pub(super) fn readout(
    name: &'static str,
    value: impl Fn() -> String + 'static,
    tokens: Signal<Tokens>,
) -> View {
    let value = computed(value);
    let lit = dynamic(move || {
        let (value, t) = (value.get(), &tokens.get());
        match value.strip_suffix('%') {
            Some(number) => vfd::lit_unit(number, '%', 22.0, false, t),
            None => vfd::lit(value, 22.0, false, t),
        }
    });
    view()
        .test_id(&format!(
            "readout-{}",
            name.to_lowercase().replace(' ', "-")
        ))
        .flex_col()
        .flex_1()
        .min_w(px(0.0))
        .child(vfd::label(name, tokens).whitespace_nowrap().truncate())
        .child(view().child(lit))
}

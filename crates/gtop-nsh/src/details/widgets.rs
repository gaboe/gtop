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

/// An outlined rack button: the label in the silk color, a rule border, the
/// plate2 fill on hover (the GPUI app's button hover).
pub(super) fn button(tokens: Signal<Tokens>, face: &'static str) -> View {
    rack_button(tokens, face, false)
}

/// The Kill button: filled with the danger color, its label in the on-led
/// color, as the GPUI app's `danger()` button.
pub(super) fn danger_button(tokens: Signal<Tokens>, face: &'static str) -> View {
    rack_button(tokens, face, true)
}

fn rack_button(tokens: Signal<Tokens>, face: &'static str, danger: bool) -> View {
    let label_color = move || {
        let t = tokens.get();
        rgb(if danger { t.on_led } else { t.base.silk })
    };
    view()
        .flex_row()
        .items_center()
        .justify_center()
        .h(px(32.0))
        .px(px(10.0))
        .border_1()
        .border_color(move || rgb(tokens.get().rule_hi))
        .map(|v| {
            if danger {
                v.bg(move || rgb(tokens.get().base.hot))
            } else {
                v.hover(move |style| style.bg(move || rgb(tokens.get().plate2)))
            }
        })
        .cursor(Cursor::Pointer)
        .role(AccessibilityRole::Button)
        .label(face)
        .child(
            text(face)
                .font_family(ARCHIVO_LABELS)
                .font_weight(FontWeight::BOLD)
                .text_size(px(10.0))
                .whitespace_nowrap()
                .text_color(label_color),
        )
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

pub(super) fn copy_button(
    tokens: Signal<Tokens>,
    id: &'static str,
    copy: impl Fn() -> String + 'static,
) -> View {
    button(tokens, "COPY")
        .test_id(id)
        .h(px(24.0))
        .px(px(8.0))
        .on_press(move || {
            drop(set_clipboard_text(copy()));
        })
}

pub(super) fn section_header(
    tokens: Signal<Tokens>,
    name: impl IntoReactive<SharedString>,
    id: &'static str,
    copy: impl Fn() -> String + 'static,
) -> View {
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(label(tokens, name).whitespace_nowrap())
        .child(copy_button(tokens, id, copy))
}

/// A value the selection reaches: monospace 12, wrapping, over the full width.
pub(super) fn value_text(content: impl IntoReactive<SharedString>) -> Text {
    text(content)
        .w_full()
        .min_w(px(0.0))
        .font_family(JETBRAINS_MONO)
        .text_size(px(12.0))
        .select_text()
}

/// The executable: the directory dim, the file name in the led color.
pub(super) fn executable_value(tokens: Signal<Tokens>, executable: &str) -> Text {
    let (directory, file) = path_parts(executable);
    if directory.is_empty() {
        return value_text(executable.to_owned()).text_color(move || rgb(tokens.get().base.led));
    }
    value_text(directory.to_owned())
        .test_id("executable-value")
        .text_color(move || rgb(tokens.get().silk_dim))
        .child(text(file.to_owned()).text_color(move || rgb(tokens.get().base.led)))
}

/// The arguments one to a line, flags in the led color; "none" without any.
pub(super) fn arguments_value(tokens: Signal<Tokens>, arguments: &[String]) -> Text {
    if arguments.is_empty() {
        return value_text("none").text_color(move || rgb(tokens.get().cmd));
    }
    let mut value = value_text(String::new()).text_color(move || rgb(tokens.get().cmd));
    for (i, argument) in arguments.iter().enumerate() {
        let line = if i + 1 < arguments.len() {
            format!("{argument}\n")
        } else {
            argument.clone()
        };
        let span = text(line);
        value = value.child(if is_flag_argument(argument) {
            span.text_color(move || rgb(tokens.get().base.led))
        } else {
            span
        });
    }
    value
}

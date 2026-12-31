//! The explorer's overlay and the small views the folder rows use.

use super::*;

/// The explorer's overlay: it takes the whole window, and `children` fill it.
pub(super) fn workspace(
    model: AppModel,
    explorer: Explorer,
    children: Prop<Children>,
) -> impl IntoElement {
    let tokens = model.tokens;
    let window = explorer.0.window;
    let leave = explorer.clone();
    overlay()
        .test_id("disk")
        .absolute()
        .inset_0()
        .flex_col()
        .p(px(10.0))
        .font_family(JETBRAINS_MONO)
        .text_size(px(12.0))
        .bg(move || rgb(tokens.get().base.ground))
        .text_color(move || rgb(tokens.get().base.silk))
        .on_layout(move |bounds: &Bounds<Points>| window.set(bounds.size.width.0))
        .on_press_down(move || leave.leave_findings())
        .child(children)
}

pub(super) fn button(
    id: &str,
    label: impl Into<SharedString>,
    tokens: Signal<Tokens>,
    press: impl Fn() + 'static,
) -> View {
    vfd::rack_button(label, tokens).test_id(id).on_press(press)
}

pub(super) fn small(content: impl Into<String>, t: &Tokens) -> Text {
    text(content.into())
        .text_size(px(10.0))
        .text_color(rgb(t.silk_dim))
}

/// A region of one view, made again when what it reads changes.
pub(super) fn dynamic_view(build: impl Fn() -> View + 'static) -> View {
    view().flex_col().child(dynamic(build))
}

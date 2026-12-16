//! The in-window confirmation strip of the kill and of the move to Trash, as the
//! GPUI app draws them: one bordered strip with the question and two buttons,
//! not the system's alert. The caller owns the keys (`y` and Enter confirm,
//! `n` and Escape keep: `keys.rs`, and the explorer's own key map) and adds the
//! buttons ([`answer`]) as children.

use gtop_model::palette::Tokens;
use nsh_core::prelude::*;

use crate::vfd;

/// The red of the kill confirmation's border (the GPUI app's `theme::RED`).
pub const RED: u32 = 0xff3b1f;

/// The strip `id` with `message` and no buttons yet: a row, on the
/// confirmation surface, with a red border.
pub fn strip(id: &str, message: String, tokens: Signal<Tokens>) -> View {
    let t = tokens.get();
    view()
        .test_id(id)
        .role(AccessibilityRole::AlertDialog)
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(12.0))
        .p(px(8.0))
        .bg(rgb(t.confirmation_surface))
        .border_1()
        .border_color(rgb(RED))
        .text_color(rgb(t.base.silk))
        .child(view().flex_1().min_w(px(0.0)).child(text(message)))
}

/// A small button of the strip: red when `danger`.
pub fn answer(
    id: &str,
    label: &'static str,
    danger: bool,
    tokens: Signal<Tokens>,
    press: impl Fn() + 'static,
) -> View {
    // The answer that destroys is filled with the danger color, as GPUI's `danger()`.
    let button = if danger {
        vfd::danger_button(label, tokens).border_color(rgb(RED))
    } else {
        vfd::rack_button(label, tokens)
    };
    button.test_id(id).h(px(24.0)).flex_none().on_press(press)
}

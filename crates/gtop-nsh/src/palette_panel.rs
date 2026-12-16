//! S10: the settings and palette panel (GPUI: `palette_panel` in rack.rs).
//!
//! A 380 pt scroll panel: CPU scale, presets and saved mixes, six roles with a
//! color picker and a six-digit hex input each, a contrast line per role, the
//! mix draft with Save, Rename and Discard, the refresh interval and Close.
//! Every edit applies at once: the model's tokens follow, and the saved
//! settings go to the coalescing writer of `palette.json` (`AppModel::edit_settings`).
//! A random mix is a draft: live, never written, until it is saved.
//!
//! The panel does not rebuild when the palette changes: that would close the
//! open picker and drop the focus of the hex input being typed in. Every color
//! here is a closure that reads the tokens signal, so the pieces repaint in
//! place. Only the list of presets is a `dynamic` region (it holds no picker and
//! no input).
//!
//! The panel shows while `AppModel::palette_open` holds (key S, Esc, Close).
//! `PaletteState` is shared with S11: `random()` is key R, and `picker_open()`
//! tells the key map that a picker owns the keyboard.

use std::time::Duration;

use gtop_model::{
    format::{self, tracked},
    palette::{self, Base, ColorField, CpuScale, MemoryMetric, Palette, Tokens},
};
use nsh_base::{
    ColorChannel, ColorPickerEvent, ColorSpace, PopoverEvent, color_area, color_field,
    color_picker, color_slider, popover,
};
use nsh_core::{
    Color,
    element::{Text, input},
    prelude::*,
};

use crate::{
    app::AppModel,
    theme::{self, ARCHIVO_LABELS, JETBRAINS_MONO},
};

/// Width of the panel, in points.
pub const PANEL_WIDTH: f32 = 380.0;
/// The refresh intervals the panel offers, in seconds.
const REFRESH_SECONDS: [u64; 5] = [1, 2, 3, 5, 10];
/// The test id of each role's parts: `picker-<id>`, `hex-<id>`, `contrast-<id>`.
pub const ROLE_IDS: [&str; 6] = ["ground", "plate", "silk", "led", "hot", "ok"];
/// The least contrast the panel calls "AA" for text.
const AA: f64 = 4.5;

/// A color as the hex input shows it.
pub fn format_hex(value: u32) -> String {
    format!("#{value:06x}")
}

/// A `#rrggbb` text; `None` for anything else (so a half-typed color changes nothing).
pub fn parse_hex(text: &str) -> Option<u32> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

/// The contrast line of a role: "AA 7.2:1", or "Below AA 3.9:1" under 4.5:1.
pub fn contrast_status(ratio: f64) -> String {
    let status = if ratio >= AA { "AA" } else { "Below AA" };
    format!("{status} {ratio:.1}:1")
}

/// Five numbers in [0, 1) from a seed (the same generator as the GPUI app).
pub fn random_unit(seed: u64) -> [f64; 5] {
    let mut state = seed;
    std::array::from_fn(|_| {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 11) as f64 / (1u64 << 53) as f64
    })
}

/// What the panel and the key map share. Cloning it copies handles.
#[derive(Clone)]
pub struct PaletteState {
    model: AppModel,
    /// The random mix being tried: live in the tokens, not in the settings.
    pub draft: Signal<Option<Base>>,
    /// The role whose picker is open (index into `ColorField::ALL`).
    pub picker: Signal<Option<usize>>,
    /// The mix name input's text.
    mix_name: Signal<String>,
    /// The hex input text of each role.
    hex: [Signal<String>; 6],
    hex_inputs: [ElementRef; 6],
}

impl PaletteState {
    /// Makes the state for `model`. Call it in a component: it starts one effect
    /// per role that keeps the hex texts in step with the palette.
    pub fn new(model: &AppModel) -> Self {
        let base = model.settings.get_untracked().base();
        let state = Self {
            model: model.clone(),
            draft: signal(None),
            picker: signal(None),
            mix_name: signal(String::new()),
            hex: ColorField::ALL.map(|field| signal(format_hex(field.get(base)))),
            hex_inputs: std::array::from_fn(|_| element_ref()),
        };
        for field in ColorField::ALL {
            let state = state.clone();
            effect(move || {
                let value = field.get(state.base());
                let hex = state.hex[field as usize];
                // A hex typed in capitals, or half typed, stays as typed.
                if parse_hex(&hex.get_untracked()) != Some(value) {
                    hex.set(format_hex(value));
                }
            });
        }
        state
    }

    /// The palette in use: the draft, else the active one (tracked).
    pub fn base(&self) -> Base {
        self.draft
            .get()
            .unwrap_or_else(|| self.model.settings.get().base())
    }

    fn current(&self) -> Base {
        self.draft
            .get_untracked()
            .unwrap_or_else(|| self.model.settings.get_untracked().base())
    }

    /// Tab with the panel open and no input focused: the keyboard goes to the first
    /// role's hex input, or the last one's with Shift (GPUI `colors[0]`/`colors[5]`).
    pub fn focus_hex(&self, last: bool) {
        self.hex_inputs[if last { 5 } else { 0 }].focus();
    }

    /// Whether a picker is open: it owns the keyboard.
    pub fn picker_open(&self) -> bool {
        self.picker.get_untracked().is_some()
    }

    /// Shows the colors of `base` in the whole app.
    fn apply(&self, base: Base) {
        let tokens = base.tokens();
        theme::apply_appearance(&tokens);
        self.model.tokens.set(tokens);
    }

    /// Sets one role. On a draft it stays a draft; on a saved palette it saves
    /// at once; on a preset it makes a custom copy first.
    pub fn edit_color(&self, field: ColorField, value: u32) {
        let mut base = self.current();
        if field.get(base) == value {
            return;
        }
        field.set(&mut base, value);
        if self.draft.get_untracked().is_some() {
            self.draft.set(Some(base));
            self.apply(base);
        } else {
            self.model.edit_settings(|settings| {
                settings.edit_base(base);
            });
        }
    }

    /// Uses the palette at `index` and drops the draft.
    pub fn use_palette(&self, index: usize) {
        let had_draft = self.draft.get_untracked().is_some();
        if self.model.settings.get_untracked().active == index && !had_draft {
            return;
        }
        self.draft.set(None);
        self.model.edit_settings(|settings| settings.active = index);
        if had_draft {
            self.apply(self.model.settings.get_untracked().base());
        }
    }

    /// Deletes the saved mix at `index` (a saved mix has an index past the presets).
    pub fn delete_palette(&self, index: usize) {
        let first_saved = palette::presets().len();
        if index < first_saved {
            return;
        }
        let had_draft = self.draft.get_untracked().is_some();
        self.draft.set(None);
        self.model.edit_settings(|settings| {
            if index - first_saved < settings.saved.len() {
                settings.saved.remove(index - first_saved);
            }
            settings.active = 0;
        });
        if had_draft {
            self.apply(self.model.settings.get_untracked().base());
        }
    }

    /// Tries a random mix: live, not saved.
    pub fn random(&self) {
        let base = palette::random_base(random_unit(format::now().to_bits()));
        self.draft.set(Some(base));
        self.apply(base);
    }

    /// Save on a draft adds it as a named mix and uses it; Rename on a saved mix
    /// renames it. A preset cannot be renamed, and an empty name renames nothing.
    pub fn save_or_rename(&self) {
        let name = self.mix_name.get_untracked().trim().to_string();
        let first_saved = palette::presets().len();
        if let Some(base) = self.draft.get_untracked() {
            self.draft.set(None);
            self.model.edit_settings(|settings| {
                let name = if name.is_empty() {
                    format!("Mix {}", settings.saved.len() + 1)
                } else {
                    name
                };
                settings.saved.push(Palette { name, base });
                settings.active = settings.palettes().len() - 1;
            });
            return;
        }
        let active = self.model.settings.get_untracked().active;
        if name.is_empty() || active < first_saved {
            return;
        }
        self.model.edit_settings(|settings| {
            if let Some(saved) = settings.saved.get_mut(active - first_saved) {
                saved.name = name;
            }
        });
    }

    /// Drops the draft and goes back to the active palette.
    pub fn discard(&self) {
        let active = self.model.settings.get_untracked().active;
        self.use_palette(active);
    }

    /// Whether Save, or Rename, has nothing to act on (tracked).
    fn save_disabled(&self) -> bool {
        self.draft.get().is_none() && self.model.settings.get().active < palette::presets().len()
    }

    /// Sets the CPU scale of the process table.
    pub fn set_cpu_scale(&self, scale: CpuScale) {
        if self.model.settings.get_untracked().cpu_scale != scale {
            self.model
                .edit_settings(|settings| settings.cpu_scale = scale);
        }
    }

    /// Sets the memory figure the process table and the details show.
    pub fn set_memory(&self, memory: MemoryMetric) {
        if self.model.settings.get_untracked().memory != memory {
            self.model
                .edit_settings(|settings| settings.memory = memory);
        }
    }

    /// Sets the sample interval and wakes the refresh loop.
    pub fn set_interval(&self, seconds: u64) {
        let interval = Duration::from_secs(seconds);
        if self.model.interval.get_untracked() != interval {
            self.model.interval.set(interval);
            self.model.wake();
        }
    }
}

/// A tracked uppercase label in bold Archivo Labels, following the palette.
fn label(tokens: Signal<Tokens>, content: &str) -> Text {
    text(tracked(content))
        .font_family(ARCHIVO_LABELS)
        .font_weight(FontWeight::BOLD)
        .text_size(px(10.))
        .text_color(move || rgb(tokens.get().silk_dim))
}

/// A rack button that follows the palette: `active` fills it with the accent.
fn button(
    tokens: Signal<Tokens>,
    face: Text,
    height: f32,
    active: impl Fn() -> bool + Clone + 'static,
) -> View {
    let lit = active.clone();
    view()
        .flex_row()
        .items_center()
        .justify_center()
        .h(px(height))
        .px(px(10.))
        .border_1()
        .border_color(move || rgb(tokens.get().rule_hi))
        .bg(move || {
            let t = tokens.get();
            rgb(if lit() { t.base.led } else { t.base.plate })
        })
        .text_color(move || {
            let t = tokens.get();
            rgb(if active() { t.on_led } else { t.base.silk })
        })
        .cursor(Cursor::Pointer)
        .hover(move |style| style.bg(move || rgb(tokens.get().plate2)))
        .role(AccessibilityRole::Button)
        .child(
            face.font_family(ARCHIVO_LABELS)
                .font_weight(FontWeight::BOLD)
                .text_size(px(10.))
                .whitespace_nowrap(),
        )
}

/// The panel: shows while `AppModel::palette_open` holds.
pub fn palette_panel(state: PaletteState) -> impl IntoElement {
    let open = state.model.palette_open;
    when(move || open.get(), move || panel(&state))
}

fn panel(state: &PaletteState) -> impl IntoElement + use<> {
    let tokens = state.model.tokens;
    let content = view()
        .flex_col()
        .gap(px(12.))
        .p(px(18.))
        .child(label(tokens, "SETTINGS · S"))
        .child(
            text("PALETTE")
                .font_family(ARCHIVO_LABELS)
                .text_size(px(30.))
                .text_color(move || rgb(tokens.get().base.silk)),
        )
        .child(label(
            tokens,
            "PRESETS AND SAVED MIXES                         T CYCLES",
        ))
        .child(cpu_scale_row(state))
        .child(memory_row(state))
        .child(preset_list(state))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(label(tokens, "MIX YOUR OWN"))
                .child(
                    button(tokens, text("Random · R"), 32., || false)
                        .test_id("random")
                        .on_press({
                            let state = state.clone();
                            move || state.random()
                        }),
                ),
        )
        .children(ColorField::ALL.map(|field| role_row(state, field)))
        .child(status_line(state))
        .child(mix_row(state))
        .child(refresh_row(state))
        .child(
            button(tokens, text("Close · Esc"), 32., || false)
                .test_id("close-settings")
                .on_press({
                    let open = state.model.palette_open;
                    move || open.set(false)
                }),
        );
    scroll()
        .test_id("palette-panel")
        .w(px(PANEL_WIDTH))
        .flex_none()
        .min_h(px(0.))
        .border_1()
        .border_color(move || rgb(tokens.get().rule_hi))
        .bg(move || rgb(tokens.get().base.plate))
        .child(content)
}

fn cpu_scale_row(state: &PaletteState) -> View {
    let tokens = state.model.tokens;
    let settings = state.model.settings;
    let scale_button = |scale: CpuScale, face: &'static str, id: &'static str| {
        button(tokens, text(face), 24., move || {
            settings.get().cpu_scale == scale
        })
        .test_id(id)
        .on_press({
            let state = state.clone();
            move || state.set_cpu_scale(scale)
        })
    };
    view()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(label(tokens, "CPU SCALE"))
        .child(view().flex_1())
        .child(scale_button(CpuScale::Mac, "% OF MAC", "cpu-scale-mac"))
        .child(scale_button(CpuScale::Core, "% OF CORE", "cpu-scale-core"))
}

fn memory_row(state: &PaletteState) -> View {
    let tokens = state.model.tokens;
    let settings = state.model.settings;
    let memory_button = |memory: MemoryMetric, face: &'static str, id: &'static str| {
        button(tokens, text(face), 24., move || {
            settings.get().memory == memory
        })
        .test_id(id)
        .on_press({
            let state = state.clone();
            move || state.set_memory(memory)
        })
    };
    view()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(label(tokens, "MEMORY"))
        .child(view().flex_1())
        .child(memory_button(
            MemoryMetric::Footprint,
            "FOOTPRINT",
            "memory-footprint",
        ))
        .child(memory_button(
            MemoryMetric::Resident,
            "RSS",
            "memory-resident",
        ))
}

/// One row per preset or saved mix. It is made again when the palette or the
/// settings change: it holds no picker and no input.
fn preset_list(state: &PaletteState) -> View {
    let state = state.clone();
    let list = dynamic(move || {
        let t = state.model.tokens.get();
        let settings = state.model.settings.get();
        let drafting = state.draft.get().is_some();
        let first_saved = palette::presets().len();
        settings
            .palettes()
            .into_iter()
            .enumerate()
            .map(|(index, p)| {
                let active = index == settings.active && !drafting;
                let row = view()
                    .test_id(&format!("palette-{index}"))
                    .role(AccessibilityRole::Button)
                    .cursor(Cursor::Pointer)
                    .flex_1()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .px(px(8.))
                    .py(px(6.))
                    .border_1()
                    .border_color(rgb(if active { t.base.silk } else { t.rule }))
                    .child(
                        view()
                            .flex_row()
                            .border_1()
                            .border_color(rgb(t.rule_hi))
                            .children(
                                [p.base.plate, p.base.led, p.base.hot, p.base.ok]
                                    .map(|color| view().w(px(12.)).h(px(12.)).bg(rgb(color))),
                            ),
                    )
                    .child(label(state.model.tokens, &p.name.to_uppercase()))
                    .on_press({
                        let state = state.clone();
                        move || state.use_palette(index)
                    });
                let mut line = view().flex_row().gap(px(4.)).child(row);
                if index >= first_saved {
                    let state = state.clone();
                    line = line.child(
                        button(state.model.tokens, text("Del"), 32., || false)
                            .test_id(&format!("delete-palette-{index}"))
                            .on_press(move || state.delete_palette(index)),
                    );
                }
                line
            })
            .collect::<Vec<_>>()
    });
    view().flex_col().gap(px(4.)).child(list)
}

/// A role: the picker's swatch, its name, its contrast line and its hex input.
fn role_row(state: &PaletteState, field: ColorField) -> View {
    let tokens = state.model.tokens;
    let i = field as usize;
    let id = ROLE_IDS[i];
    let hex = state.hex[i];
    let contrast_line = {
        let state = state.clone();
        text(move || contrast_status(state.base().text_contrast(field)))
            .test_id(&format!("contrast-{id}"))
            .text_size(px(10.))
            .text_color(move || {
                let plate = tokens.get().base.plate;
                rgb(
                    if palette::contrast(0, plate) > palette::contrast(0xffffff, plate) {
                        0
                    } else {
                        0xffffff
                    },
                )
            })
    };
    view()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(picker(state, field))
        .child(
            text(field.name())
                .flex_1()
                .text_size(px(12.))
                .text_color(move || rgb(tokens.get().base.silk)),
        )
        .child(contrast_line)
        .child(
            input()
                .test_id(&format!("hex-{id}"))
                .element_ref(&state.hex_inputs[i])
                .label(format!("{} hex", field.name()))
                .w(px(100.))
                .h(px(28.))
                .px(px(6.))
                .border_1()
                .border_color(move || rgb(tokens.get().rule_hi))
                .bg(move || rgb(tokens.get().well))
                .text_color(move || rgb(tokens.get().base.silk))
                .font_family(JETBRAINS_MONO)
                .text_size(px(12.))
                .value(move || hex.get())
                .on_change({
                    let state = state.clone();
                    move |typed: &str| {
                        hex.set(typed.to_string());
                        if let Some(value) = parse_hex(typed) {
                            state.edit_color(field, value);
                        }
                    }
                }),
        )
}

/// The role's color picker: a swatch that opens a popover with the nsh-base
/// `ColorPicker` (area, hue and a hex field) over the same color.
fn picker(state: &PaletteState, field: ColorField) -> impl IntoElement {
    let tokens = state.model.tokens;
    let i = field as usize;
    let id = ROLE_IDS[i];
    let name = field.name();
    let swatch = {
        let state = state.clone();
        view()
            .test_id(&format!("picker-{id}"))
            .label(format!("{name} color"))
            .w(px(14.))
            .h(px(14.))
            .flex_none()
            .border_1()
            .border_color(move || rgb(tokens.get().rule_hi))
            .bg(move || rgb(field.get(state.base())))
            .cursor(Cursor::Pointer)
    };
    let picker_state = state.picker;
    let state = state.clone();
    popover()
        .open(move || Some(picker_state.get() == Some(i)))
        .on_open_change(move |event: &PopoverEvent| {
            let PopoverEvent::OpenChange(open, _) = event else {
                return;
            };
            if *open {
                picker_state.set(Some(i));
            } else if picker_state.get_untracked() == Some(i) {
                picker_state.set(None);
            }
        })
        .placement(Placement::Left)
        .popup_style(move |s| {
            s.bg(move || rgb(tokens.get().plate2))
                .border_1()
                .border_color(move || rgb(tokens.get().rule_hi))
                .p(px(10.))
        })
        .trigger(swatch)
        .child(
            view()
                .test_id(&format!("picker-{id}-popup"))
                .flex_col()
                .gap(px(8.))
                .child(picker_body(&state, field)),
        )
}

/// The picker over the role's color: a change of it edits the role.
fn picker_body(state: &PaletteState, field: ColorField) -> impl IntoElement {
    let name = field.name();
    let value = {
        let state = state.clone();
        move || Some(Hsla::from(rgb(field.get(state.base()))))
    };
    let follow = {
        let state = state.clone();
        move |event: &ColorPickerEvent| {
            let (ColorPickerEvent::Change(color, _) | ColorPickerEvent::ChangeEnd(color, _)) =
                event;
            // Color is 0xRRGGBBAA; the roles have no alpha.
            state.edit_color(field, Color::from(*color).0 >> 8);
        }
    };
    color_picker()
        .value(value)
        .on_change(follow.clone())
        .on_change_end(follow)
        .child(
            color_area()
                .accessibility_label(format!("{name} color area"))
                .w(px(220.))
                .h(px(140.))
                .thumb_style(|s| s.size(px(12.))),
        )
        .child(
            color_slider()
                .color_space(ColorSpace::Hsb)
                .channel(ColorChannel::Hue)
                .accessibility_label(format!("{name} hue"))
                .w(px(220.))
                .h(px(20.))
                .justify_center()
                .track_style(|s| s.h(px(10.)))
                .thumb_style(|s| s.size(px(12.))),
        )
        .child(
            color_field()
                .accessibility_label(format!("{name} picker hex"))
                .w(px(220.))
                .h(px(28.)),
        )
}

fn status_line(state: &PaletteState) -> Text {
    let draft = state.draft;
    let tokens = state.model.tokens;
    text(move || {
        tracked(if draft.get().is_some() {
            "UNSAVED MIX, ALREADY LIVE"
        } else {
            "COLOR CHANGES SAVE AUTOMATICALLY"
        })
    })
    .test_id("palette-status")
    .font_family(ARCHIVO_LABELS)
    .font_weight(FontWeight::BOLD)
    .text_size(px(10.))
    .text_color(move || rgb(tokens.get().silk_dim))
}

/// The mix name input with Save (Rename on a saved mix) and Discard.
fn mix_row(state: &PaletteState) -> View {
    let tokens = state.model.tokens;
    let name = state.mix_name;
    let draft = state.draft;
    let save = {
        let faded = state.clone();
        let disabled = state.clone();
        button(
            tokens,
            text(move || {
                if draft.get().is_some() {
                    "Save"
                } else {
                    "Rename"
                }
            }),
            32.,
            || false,
        )
        .test_id("save-palette")
        .opacity(move || if faded.save_disabled() { 0.5_f32 } else { 1.0 })
        .disabled(move || disabled.save_disabled())
        .on_press({
            let state = state.clone();
            move || state.save_or_rename()
        })
    };
    let discard = button(tokens, text("Discard"), 32., || false)
        .test_id("discard-palette")
        .opacity(move || if draft.get().is_none() { 0.5_f32 } else { 1.0 })
        .disabled(move || draft.get().is_none())
        .on_press({
            let state = state.clone();
            move || state.discard()
        });
    view()
        .flex_row()
        .gap(px(8.))
        .child(
            input()
                .test_id("mix-name")
                .label("Mix name")
                .placeholder("Name this mix")
                .flex_1()
                .min_w(px(0.))
                .h(px(32.))
                .px(px(6.))
                .border_1()
                .border_color(move || rgb(tokens.get().rule_hi))
                .bg(move || rgb(tokens.get().well))
                .text_color(move || rgb(tokens.get().base.silk))
                .text_size(px(12.))
                .value(move || name.get())
                .on_change(move |typed: &str| name.set(typed.to_string())),
        )
        .child(save)
        .child(discard)
}

fn refresh_row(state: &PaletteState) -> View {
    let tokens = state.model.tokens;
    let interval = state.model.interval;
    view()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .child(label(tokens, "REFRESH"))
        .children(REFRESH_SECONDS.map(|seconds| {
            button(tokens, text(format!("{seconds}s")), 24., move || {
                interval.get() == Duration::from_secs(seconds)
            })
            .test_id(&format!("interval-{seconds}"))
            .on_press({
                let state = state.clone();
                move || state.set_interval(seconds)
            })
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_texts_parse_only_when_they_are_six_digits_after_a_hash() {
        assert_eq!(parse_hex("#ffb000"), Some(0xffb000));
        assert_eq!(parse_hex("#FFB000"), Some(0xffb000));
        for bad in [
            "", "#", "#ffb00", "#ffb0000", "ffb000", "#ffb00g", "#+fb000", "# fb000",
        ] {
            assert_eq!(parse_hex(bad), None, "{bad:?}");
        }
        assert_eq!(format_hex(0x0b0c0d), "#0b0c0d");
        assert_eq!(parse_hex(&format_hex(0x0b0c0d)), Some(0x0b0c0d));
    }

    #[test]
    fn the_contrast_line_says_below_aa_under_four_and_a_half() {
        assert_eq!(contrast_status(4.5), "AA 4.5:1");
        assert_eq!(contrast_status(4.49), "Below AA 4.5:1");
        assert_eq!(contrast_status(21.0), "AA 21.0:1");
        assert_eq!(contrast_status(1.0), "Below AA 1.0:1");
    }

    #[test]
    fn the_random_numbers_stay_in_the_unit_range_and_follow_the_seed() {
        for seed in [0, 1, 1_700_000_000.5_f64.to_bits(), u64::MAX] {
            for r in random_unit(seed) {
                assert!((0.0..1.0).contains(&r), "{seed}: {r}");
            }
        }
        assert_eq!(random_unit(7), random_unit(7));
        assert_ne!(random_unit(7), random_unit(8));
    }
}

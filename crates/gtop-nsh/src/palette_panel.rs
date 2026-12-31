//! Draft, saved palettes, and focus for the settings panel.

use std::time::Duration;

use gtop_model::{
    format,
    palette::{self, Base, ColorField, CpuScale, MemoryMetric, Palette},
};
use nsh_core::{element::input, prelude::*};

use crate::{
    app::AppModel,
    theme::{self, JETBRAINS_MONO},
};

/// The refresh intervals the panel offers, in seconds.
pub(crate) const REFRESH_SECONDS: [u64; 5] = [1, 2, 3, 5, 10];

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
    pub(crate) model: AppModel,
    /// The random mix being tried: live in the tokens, not in the settings.
    pub draft: Signal<Option<Base>>,
    /// The role whose picker is open (index into `ColorField::ALL`).
    pub picker: Signal<Option<usize>>,
    /// The mix name input's text.
    pub(crate) mix_name: Signal<String>,
    /// The hex input text of each role.
    hex: [Signal<String>; 6],
    hex_inputs: [ElementRef; 6],
    pub(crate) list_revision: Signal<u32>,
    /// Which random mix the draft is: a press on Save keeps the one it showed.
    pub(crate) draft_number: Signal<u32>,
}

impl PaletteState {
    /// Makes the state and the native focus handles for the hex fields.
    pub fn new(model: &AppModel) -> Self {
        let base = model.settings.get_untracked().base();
        Self {
            model: model.clone(),
            draft: signal(None),
            picker: signal(None),
            mix_name: signal(String::new()),
            hex: ColorField::ALL.map(|field| signal(format_hex(field.get(base)))),
            hex_inputs: std::array::from_fn(|_| element_ref()),
            list_revision: signal(0),
            draft_number: signal(0),
        }
    }

    fn sync_hex(&self, before: Base) {
        let after = self.current();
        for field in ColorField::ALL {
            if field.get(before) != field.get(after) {
                let hex = self.hex[field as usize];
                let value = field.get(after);
                if parse_hex(&hex.get_untracked()) != Some(value) {
                    hex.set(format_hex(value));
                }
            }
        }
    }

    fn list_changed(&self) {
        self.list_revision
            .update(|revision| *revision = revision.wrapping_add(1));
    }

    pub(crate) fn row_matches(&self, index: usize, name: &str, revision: u32) -> bool {
        revision == self.list_revision.get_untracked()
            && self.model.settings.with_untracked(|settings| {
                settings
                    .palettes()
                    .get(index)
                    .is_some_and(|palette| palette.name == name)
            })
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
        let before = base;
        if field.get(base) == value {
            return;
        }
        field.set(&mut base, value);
        if self.draft.get_untracked().is_some() {
            self.draft.set(Some(base));
            self.apply(base);
        } else {
            let saved = self
                .model
                .settings
                .with_untracked(|settings| settings.saved.len());
            self.model.edit_settings(|settings| {
                settings.edit_base(base);
            });
            if self
                .model
                .settings
                .with_untracked(|settings| settings.saved.len())
                != saved
            {
                self.list_changed();
            }
        }
        self.sync_hex(before);
    }

    /// Uses the palette at `index` and drops the draft.
    pub fn use_palette(&self, index: usize) {
        let before = self.current();
        let had_draft = self.draft.get_untracked().is_some();
        if self.model.settings.get_untracked().active == index && !had_draft {
            return;
        }
        self.draft.set(None);
        self.model.edit_settings(|settings| settings.active = index);
        if had_draft {
            self.apply(self.model.settings.get_untracked().base());
        }
        self.sync_hex(before);
    }

    /// Deletes the saved mix at `index` (a saved mix has an index past the presets).
    pub(crate) fn delete_palette(&self, index: usize) {
        let before = self.current();
        let first_saved = palette::presets().len();
        if index < first_saved
            || index - first_saved >= self.model.settings.get_untracked().saved.len()
        {
            return;
        }
        let had_draft = self.draft.get_untracked().is_some();
        self.draft.set(None);
        self.model.edit_settings(|settings| {
            settings.saved.remove(index - first_saved);
            settings.active = 0;
        });
        if had_draft {
            self.apply(self.model.settings.get_untracked().base());
        }
        self.list_changed();
        self.sync_hex(before);
    }

    /// Tries a random mix: live, not saved.
    pub fn random(&self) {
        let before = self.current();
        let base = palette::random_base(random_unit(format::now().to_bits()));
        self.draft_number
            .update(|number| *number = number.wrapping_add(1));
        self.draft.set(Some(base));
        self.apply(base);
        self.sync_hex(before);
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
            self.list_changed();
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
        self.list_changed();
    }

    /// Drops the draft and goes back to the active palette.
    pub fn discard(&self) {
        let active = self.model.settings.get_untracked().active;
        self.use_palette(active);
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

#[derive(Debug, Clone, PartialEq, Props)]
pub struct PaletteHexProps {
    /// The role whose hex text this field edits.
    pub role_id: String,
}

/// A hex input with the native focus handle used by the app's key map.
#[component]
pub fn PaletteHex(props: PaletteHexProps) -> impl IntoElement {
    let Some(i) = ROLE_IDS.iter().position(|id| *id == props.role_id) else {
        return view().hidden().into_element();
    };
    let field = ColorField::ALL[i];
    let state = crate::tsx::palette_state();
    let tokens = state.model.tokens;
    let id = ROLE_IDS[i];
    let hex = state.hex[i];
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
        })
        .into_element()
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

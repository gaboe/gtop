use gtop_model::{
    format::tracked,
    palette::{self, CpuScale, MemoryMetric},
};
use nsh_core::prelude::*;

use crate::{
    palette_panel::{PaletteState, ROLE_IDS, contrast_status, format_hex, parse_hex},
    tsx,
};

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct PaletteRole {
    pub id: String,
    pub name: String,
    pub color: String,
    pub contrast: String,
    pub open: bool,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct PaletteRow {
    pub index: u32,
    pub name: String,
    pub label: String,
    pub colors: Vec<String>,
    pub active: bool,
    pub saved: bool,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct RefreshChoice {
    pub seconds: u32,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct PaletteView {
    pub plate: String,
    pub plate2: String,
    pub well: String,
    pub silk: String,
    pub silk_dim: String,
    pub led: String,
    pub on_led: String,
    pub rule: String,
    pub rule_hi: String,
    pub contrast_ink: String,
    pub rows: Vec<PaletteRow>,
    pub roles: Vec<PaletteRole>,
    pub revision: u32,
    pub active: u32,
    pub mac_scale: bool,
    pub footprint: bool,
    pub interval: u32,
    pub intervals: Vec<RefreshChoice>,
    pub status: String,
    pub mix_name: String,
    pub save_label: String,
    pub save_disabled: bool,
    /// The number of the random mix on trial; none without a draft.
    pub draft: Option<u32>,
}

pub(crate) fn project(state: &PaletteState) -> PaletteView {
    let t = state.model.tokens.get();
    let settings = state.model.settings.get();
    let draft = state.draft.get();
    let base = draft.unwrap_or_else(|| settings.base());
    let picker = state.picker.get();
    let first_saved = palette::presets().len();
    let rows = settings
        .palettes()
        .into_iter()
        .enumerate()
        .map(|(index, p)| {
            let saved = index >= first_saved;
            PaletteRow {
                index: index as u32,
                label: tracked(p.name.to_uppercase()),
                name: p.name,
                colors: [p.base.plate, p.base.led, p.base.hot, p.base.ok]
                    .map(format_hex)
                    .to_vec(),
                active: index == settings.active && draft.is_none(),
                saved,
            }
        })
        .collect();

    PaletteView {
        plate: format_hex(t.base.plate),
        plate2: format_hex(t.plate2),
        well: format_hex(t.well),
        silk: format_hex(t.base.silk),
        silk_dim: format_hex(t.silk_dim),
        led: format_hex(t.base.led),
        on_led: format_hex(t.on_led),
        rule: format_hex(t.rule),
        rule_hi: format_hex(t.rule_hi),
        contrast_ink: format_hex(
            if palette::contrast(0, t.base.plate) > palette::contrast(0xffffff, t.base.plate) {
                0
            } else {
                0xffffff
            },
        ),
        rows,
        roles: palette::ColorField::ALL
            .into_iter()
            .map(|field| {
                let index = field as usize;
                PaletteRole {
                    id: ROLE_IDS[index].to_owned(),
                    name: field.name().to_owned(),
                    color: format_hex(field.get(base)),
                    contrast: contrast_status(base.text_contrast(field)),
                    open: picker == Some(index),
                }
            })
            .collect(),
        revision: state.list_revision.get(),
        active: settings.active as u32,
        mac_scale: settings.cpu_scale == CpuScale::Mac,
        footprint: settings.memory == MemoryMetric::Footprint,
        interval: state.model.interval.get().as_secs() as u32,
        intervals: crate::palette_panel::REFRESH_SECONDS
            .map(|seconds| RefreshChoice {
                seconds: seconds as u32,
                label: format!("{seconds}s"),
            })
            .to_vec(),
        status: tracked(if draft.is_some() {
            "UNSAVED MIX, ALREADY LIVE"
        } else {
            "COLOR CHANGES SAVE AUTOMATICALLY"
        }),
        mix_name: state.mix_name.get(),
        save_label: if draft.is_some() { "Save" } else { "Rename" }.to_owned(),
        save_disabled: draft.is_none() && settings.active < first_saved,
        draft: draft.map(|_| state.draft_number.get()),
    }
}

fn field(id: &str) -> Option<palette::ColorField> {
    ROLE_IDS
        .iter()
        .position(|role| *role == id)
        .map(|i| palette::ColorField::ALL[i])
}

/// The number of the draft on trial now; none without one.
fn draft_number(state: &PaletteState) -> Option<u32> {
    state
        .draft
        .get_untracked()
        .map(|_| state.draft_number.get_untracked())
}

/// Display values and commands for the settings panel.
#[module]
pub struct Settings;

#[module]
impl Settings {
    /// Reads the display values, or null while the panel is closed.
    pub fn view(_cx: &mut ModuleCx) -> Memo<Option<PaletteView>> {
        tsx::palette_view()
    }

    /// Applies the preset or mix that the pressed row showed, over the draft it
    /// showed.
    pub fn choose(index: u32, name: String, revision: u32, draft: Option<u32>, _cx: &mut ModuleCx) {
        let state = tsx::palette_state();
        if draft == draft_number(&state) && state.row_matches(index as usize, &name, revision) {
            state.use_palette(index as usize);
        }
    }

    /// Removes the saved mix if the list still matches the press.
    pub fn delete(index: u32, name: String, revision: u32, draft: Option<u32>, _cx: &mut ModuleCx) {
        let state = tsx::palette_state();
        if draft == draft_number(&state) && state.row_matches(index as usize, &name, revision) {
            state.delete_palette(index as usize);
        }
    }

    /// Sets the process table's CPU scale.
    pub fn cpu_scale(value: String, _cx: &mut ModuleCx) {
        let scale = match value.as_str() {
            "mac" => CpuScale::Mac,
            "core" => CpuScale::Core,
            _ => return,
        };
        tsx::palette_state().set_cpu_scale(scale);
    }

    /// Chooses the memory figure used in the processes and details.
    pub fn memory(value: String, _cx: &mut ModuleCx) {
        let memory = match value.as_str() {
            "footprint" => MemoryMetric::Footprint,
            "resident" => MemoryMetric::Resident,
            _ => return,
        };
        tsx::palette_state().set_memory(memory);
    }

    /// Sets the sample interval in seconds.
    pub fn interval(seconds: u32, _cx: &mut ModuleCx) {
        let seconds = u64::from(seconds);
        if crate::palette_panel::REFRESH_SECONDS.contains(&seconds) {
            tsx::palette_state().set_interval(seconds);
        }
    }

    /// Opens one role's picker or closes it if it is still the open picker.
    pub fn open_picker(id: String, open: bool, _cx: &mut ModuleCx) {
        let Some(field) = field(&id) else { return };
        let state = tsx::palette_state();
        if open && !state.model.palette_open.get_untracked() {
            return;
        }
        let picker = state.picker;
        if open {
            picker.set(Some(field as usize));
        } else if picker.get_untracked() == Some(field as usize) {
            picker.set(None);
        }
    }

    /// Applies a six-digit hex color from the open picker to its role.
    pub fn pick_color(id: String, hex: String, _cx: &mut ModuleCx) {
        let rgb = if hex.len() == 9 {
            hex.get(..7)
        } else {
            Some(hex.as_str())
        };
        if let (Some(field), Some(value)) = (field(&id), rgb.and_then(parse_hex)) {
            let state = tsx::palette_state();
            if state.picker.get_untracked() == Some(field as usize) {
                state.edit_color(field, value);
            }
        }
    }

    /// Applies a new draft without saving it.
    pub fn random(_cx: &mut ModuleCx) {
        tsx::palette_state().random();
    }

    /// Stores the entered mix name, including partial text.
    pub fn name(value: String, _cx: &mut ModuleCx) {
        tsx::palette_state().mix_name.set(value);
    }

    /// Saves the draft or renames the active saved mix.
    pub fn save(draft: Option<u32>, active: u32, revision: u32, _cx: &mut ModuleCx) {
        let state = tsx::palette_state();
        if draft == draft_number(&state)
            && active as usize
                == state
                    .model
                    .settings
                    .with_untracked(|settings| settings.active)
            && revision == state.list_revision.get_untracked()
        {
            state.save_or_rename();
        }
    }

    /// Restores the active palette after a draft.
    pub fn discard(_cx: &mut ModuleCx) {
        tsx::palette_state().discard();
    }

    /// Closes the settings panel and its picker.
    pub fn close(_cx: &mut ModuleCx) {
        let state = tsx::palette_state();
        state.picker.set(None);
        state.model.palette_open.set(false);
    }
}

//! S11: the key map. It ports `rack.rs` `key()` of the GPUI app: the same keys do the
//! same things in the same order.
//!
//! GPUI hands one handler every key that reaches the root. NSH has an app keymap
//! instead ([`on_key_with`]): one binding per keystroke. [`BINDINGS`] is the table
//! from a keymap keystroke to the GPUI name of the key (`"shift-tab"`, `"down"`),
//! and [`Keys::handle`] is the one handler, taking the GPUI name.
//!
//! No binding fires while a text input has the keyboard focus: the search, the
//! hex inputs and the mix name keep their keys (`When::NotEditing`). Escape and
//! Return in the search go through the input's own `on_key_press` (processes.rs).
//! The keys of the explorer go to [`Explorer::key`] while it is open.

use gtop_model::{
    model::{ProcessAction, action_target},
    rack_model::{settings_escape_closes, toggles_memory_breakdown},
};
use nsh_core::{
    element::{KeyOptions, on_key_char, on_key_with},
    keymap::When,
};

use nsh_core::prelude::*;

use crate::{
    app::AppModel, details::Details, disk, history_view::HistoryState, palette_panel::PaletteState,
    processes::ProcessTable, refresh::IDLE_STATUS, vfd,
};

/// The keystrokes of the keymap and the GPUI name each one stands for. The
/// letters also bind with Shift held, as GPUI reads `key` without it. `+` is
/// typed with Shift on the US layout, so it binds as `shift+=`.
pub const BINDINGS: [(&str, &str); 42] = [
    ("tab", "tab"),
    ("shift+tab", "shift-tab"),
    ("escape", "escape"),
    ("enter", "enter"),
    ("space", "space"),
    ("left", "left"),
    ("right", "right"),
    ("up", "up"),
    ("down", "down"),
    ("backspace", "backspace"),
    ("pageup", "pageup"),
    ("pagedown", "pagedown"),
    ("/", "/"),
    ("1", "1"),
    ("2", "2"),
    ("8", "8"),
    ("shift+=", "+"),
    ("=", "="),
    ("-", "-"),
    ("0", "0"),
    ("[", "["),
    ("]", "]"),
    ("b", "b"),
    ("c", "c"),
    ("d", "d"),
    ("e", "e"),
    ("f", "f"),
    ("g", "g"),
    ("h", "h"),
    ("j", "j"),
    ("k", "k"),
    ("l", "l"),
    ("m", "m"),
    ("p", "p"),
    ("r", "r"),
    ("s", "s"),
    ("t", "t"),
    ("v", "v"),
    ("w", "w"),
    ("x", "x"),
    ("y", "y"),
    ("n", "n"),
];

/// The keys a held key repeats: the ones that walk, and Backspace in the filter.
const REPEATING: [&str; 9] = [
    "left",
    "right",
    "up",
    "down",
    "h",
    "j",
    "k",
    "l",
    "backspace",
];

/// The bindings that stand while the app runs.
fn always_bound() -> impl Iterator<Item = (&'static str, &'static str)> {
    BINDINGS
        .into_iter()
        .filter(|(_, name)| !EXPLORER_ONLY.contains(name))
}

/// The bindings that stand while the explorer is open.
fn explorer_bound() -> impl Iterator<Item = (&'static str, &'static str)> {
    BINDINGS
        .into_iter()
        .filter(|(_, name)| EXPLORER_ONLY.contains(name))
}

/// Whether a held `name` key repeats.
pub fn repeats(name: &str) -> bool {
    REPEATING.contains(&name)
}

/// The keys only the disk explorer uses. They are bound while it is open: elsewhere
/// NSH scrolls its lists and views with them.
const EXPLORER_ONLY: [&str; 3] = ["backspace", "pageup", "pagedown"];

/// What the key map reads and writes: handles to the views' state.
#[derive(Clone)]
pub struct Keys {
    pub model: AppModel,
    pub table: ProcessTable,
    pub history: HistoryState,
    pub palette: PaletteState,
    pub details: Details,
}

/// Binds every key of [`BINDINGS`] to `keys`. Call it where a component is built:
/// the bindings live as long as its owner.
pub fn install(keys: &Keys) {
    for (stroke, name) in always_bound() {
        bind(keys, stroke, name, false);
    }
    // The explorer's own keys are bound while it is open, so NSH scrolls with them
    // everywhere else. The effect makes the bindings again when it opens or closes.
    let explorer_keys = keys.clone();
    effect(move || {
        if disk::explorer().is_open() {
            for (stroke, name) in explorer_bound() {
                bind(&explorer_keys, stroke, name, false);
            }
        }
    });
    // While a confirmation waits, Return answers it also when the keyboard focus is
    // on another button: that button would press itself on Return otherwise. A
    // binding `for_focus` takes Return before the focused control.
    let confirm_keys = keys.clone();
    effect(move || {
        if confirm_keys.details.confirming_kill_tracked() || disk::explorer().confirming() {
            bind(&confirm_keys, "enter", "enter", true);
        }
    });
    // The filter takes every character the keyboard types, not only the keys of
    // BINDINGS: the characters no binding names come here.
    let typing = keys.clone();
    on_key_char(
        KeyOptions {
            repeat: true,
            ..KeyOptions::default()
        },
        move |typed| typing.typed(typed),
    );
}

/// Binds `stroke` (and Shift with it, for a letter) to the key `name` of the handler.
fn bind(keys: &Keys, stroke: &str, name: &'static str, for_focus: bool) {
    let letter = stroke.len() == 1 && stroke.as_bytes()[0].is_ascii_lowercase();
    let strokes = if letter {
        vec![stroke.to_owned(), format!("shift+{stroke}")]
    } else {
        vec![stroke.to_owned()]
    };
    for stroke in strokes {
        let keys = keys.clone();
        let options = KeyOptions {
            when: When::NotEditing,
            repeat: REPEATING.contains(&name),
            for_focus,
            ..KeyOptions::default()
        };
        on_key_with(&stroke, options, move |_| keys.handle(name));
    }
}

impl Keys {
    /// A character typed that no binding names: the disk filter takes it, as GPUI
    /// reads the key (without Shift's case).
    fn typed(&self, typed: &str) {
        if self.palette.picker_open() {
            return;
        }
        let explorer = disk::explorer();
        let settings_open = self.model.palette_open.get_untracked();
        let moment_shown = self.model.moment.get_untracked().is_some()
            && self.history.span.get_untracked().is_some();
        if explorer.is_open()
            && !settings_open
            && !moment_shown
            && untracked(|| explorer.filtering())
        {
            explorer.key(&typed.to_lowercase());
        }
    }

    /// Does what the GPUI handler does for `key` (its name for the key). A key
    /// that does nothing there does nothing here.
    pub fn handle(&self, key: &str) {
        let model = &self.model;
        // A color picker owns the keyboard.
        if self.palette.picker_open() {
            return;
        }
        let explorer = disk::explorer();
        let settings_open = model.palette_open.get_untracked();
        let span = self.history.span.get_untracked();
        // The moment panel only shows in a span.
        let moment = model.moment.get_untracked().filter(|_| span.is_some());
        let disk_keys = explorer.is_open() && !settings_open && moment.is_none();

        if key == "tab" || key == "shift-tab" {
            if disk_keys {
                explorer.key(key);
            } else if settings_open {
                self.palette.focus_hex(key == "shift-tab");
            } else {
                self.history
                    .span
                    .set(if span.is_some() { None } else { Some(1) });
            }
            return;
        }
        if settings_escape_closes(key, settings_open, false) {
            model.palette_open.set(false);
            return;
        }
        if disk_keys && explorer.key(key) {
            return;
        }
        if moment.is_some() && self.moment_key(key) {
            return;
        }
        // A kill waits for its answer: Y or Enter kills, N or Escape keeps, and
        // no other key does anything.
        if self.details.confirming_kill() {
            match key {
                "y" | "enter" => self.details.confirm_kill(),
                "n" | "escape" => self.details.keep_process(),
                _ => {}
            }
            return;
        }
        let breakdown = model
            .snapshot
            .get_untracked()
            .is_some_and(|snapshot| snapshot.stats.memory_breakdown.is_some());
        if toggles_memory_breakdown(key) && breakdown {
            model.toggle_memory_breakdown();
            return;
        }
        match key {
            "left" | "right" if span.is_some() => self.history.select_newest(),
            "d" => disk::open_disk(model),
            "/" => self.table.focus_search(),
            "space" => {
                model.paused.update(|paused| *paused = !*paused);
                model.wake();
            }
            "1" => self.history.span.set(Some(1)),
            "8" => self.history.span.set(Some(8)),
            "2" => self.history.span.set(Some(24)),
            "v" => self.history.next_metric(model),
            "s" => model.toggle_palette(),
            "t" => {
                let settings = model.settings.get_untracked();
                self.palette
                    .use_palette((settings.active + 1) % settings.palettes().len());
            }
            "r" if settings_open => self.palette.random(),
            "r" => model.refresh_now(),
            "escape" => self.details.close(),
            "e" if model.selected.get_untracked().is_some() => self.details.toggle_environment(),
            "enter" | "x" if span.is_none() => {
                let action = if key == "x" {
                    ProcessAction::Kill
                } else {
                    ProcessAction::Detail
                };
                let target = action_target(
                    action,
                    model.selected.get_untracked(),
                    self.table.cursor.get_untracked(),
                    self.table.key_at(0),
                );
                if let Some(target) = target {
                    if key == "x" {
                        self.details.select_and_ask_to_kill(target);
                    } else {
                        model.selected.set(Some(target));
                    }
                }
            }
            "enter" => self.history.open_row(model),
            "c" => self.table.sort_to(gtop_model::model::ProcessColumn::Cpu),
            "m" => self.table.sort_to(gtop_model::model::ProcessColumn::Memory),
            "g" => self.table.sort_to(gtop_model::model::ProcessColumn::Gpu),
            "p" => self.table.sort_to(gtop_model::model::ProcessColumn::Pid),
            "j" | "k" | "down" | "up" if span.is_some() => {
                self.history.move_row(matches!(key, "j" | "down"));
            }
            "j" | "k" | "down" | "up" => self.table.move_cursor(matches!(key, "j" | "down")),
            _ => {}
        }
    }

    /// The keys of a shown moment: true when it took the key.
    fn moment_key(&self, key: &str) -> bool {
        match key {
            "left" | "h" | "right" | "l" => {
                if self
                    .history
                    .step_moment(if matches!(key, "left" | "h") { -1 } else { 1 })
                {
                    self.model.wake();
                }
            }
            "escape" => self.model.moment.set(None),
            "j" | "down" | "k" | "up" => {
                self.history.move_moment_row(matches!(key, "j" | "down"));
            }
            "enter" => self.history.open_moment_row(&self.model),
            _ => return false,
        }
        true
    }
}

/// The key hints under the main area, as the GPUI strip: each hint a keycap.
pub const HINTS: [(&str, &str); 11] = [
    ("/", "find"),
    ("J K", "move"),
    ("\u{21b5}", "detail"),
    ("C M G P", "sort"),
    ("B", "memory"),
    ("SPACE", "pause"),
    ("X", "kill"),
    ("D", "treemap"),
    ("TAB", "history"),
    ("T", "palette"),
    ("R", "refresh"),
];

/// The hints that show: none while an operation status shows, R not while the
/// settings are open, B only when the machine reports a memory breakdown, and a
/// short list beside a panel (`compact`).
fn shown_hints(
    operation: bool,
    settings_open: bool,
    breakdown: bool,
    compact: bool,
) -> Vec<(&'static str, &'static str)> {
    HINTS
        .into_iter()
        .filter(|(key, _)| {
            !operation
                && (*key != "R" || !settings_open)
                && (*key != "B" || breakdown)
                && (!compact || matches!(*key, "/" | "J K" | "\u{21b5}" | "X" | "R" | "B"))
        })
        .collect()
}

/// The strip of key hints, with the operation status on its right (a kill sent,
/// a failure): the status shows once it is more than the idle or the starting line.
/// While a kill waits for its answer the confirmation strip takes its place.
pub fn hint_strip(model: &AppModel, compact: Signal<bool>, details: &Details) -> impl IntoElement {
    let (model, details) = (model.clone(), details.clone());
    // The status line is written by every sample, so the strip reads memos of the
    // two things it shows: the operation status, and whether a breakdown exists.
    // A sample that changes neither leaves the strip alone.
    let (status, snapshot) = (model.status, model.snapshot);
    let operation = computed(move || {
        status.with(|status| {
            (!status.starts_with("Reading") && status != IDLE_STATUS).then(|| status.clone())
        })
    });
    let breakdown = computed(move || {
        snapshot.with(|snapshot| {
            snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.stats.memory_breakdown.is_some())
        })
    });
    dynamic(move || {
        if let Some(confirmation) = details.kill_confirmation() {
            return confirmation;
        }
        let t = model.tokens.get();
        let status = operation.get();
        let hints = shown_hints(
            status.is_some(),
            model.palette_open.get(),
            breakdown.get(),
            compact.get(),
        );
        let mut strip = view()
            .test_id("keys")
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .p(px(8.0))
            .bg(rgb(t.base.plate))
            .border_1()
            .border_color(rgb(t.rule));
        for (key, description) in hints {
            strip = strip.child(vfd::keycap(key, description, &t));
        }
        strip = strip.child(view().flex_1());
        if let Some(status) = status {
            let color = if status.ends_with("stopped.") {
                t.base.ok
            } else {
                t.base.hot
            };
            strip = strip.child(
                text(status)
                    .test_id("operation-status")
                    .text_size(px(10.0))
                    .text_color(rgb(color)),
            );
        }
        strip
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_explorer_keys_are_bound_only_while_it_is_open() {
        let always: Vec<&str> = always_bound().map(|(_, name)| name).collect();
        let explorer: Vec<&str> = explorer_bound().map(|(_, name)| name).collect();
        assert_eq!(explorer, EXPLORER_ONLY);
        for name in EXPLORER_ONLY {
            assert!(!always.contains(&name), "{name} is bound with no explorer");
        }
        // The keys the other views use stay bound.
        for name in ["tab", "enter", "escape", "j", "k", "left", "right"] {
            assert!(always.contains(&name), "{name}");
        }
    }
}

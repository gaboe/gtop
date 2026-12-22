---
name: rust-gui-testing
description: Check a Rust GUI app (GPUI or nsh) headless with rust-gui-testing — dump its element tree, drive it with a JSON step script, get a PNG. Use when you change UI in a GPUI or nsh app and must prove the change works, when an app has a gui_check test, when adding probe tags or a headless check to an app, or when a report.jsonl step fails.
---
Copied from gaboe/rust-gui-testing skills/rust-gui-testing; update it there first.

# rust-gui-testing

## This repo (gtop)
- Installed app (`crates/gtop-nsh`): it has no gui_check. Write a headless test in `crates/gtop-nsh/tests/` and run `cargo test -p gtop-nsh --test <file>`.
- GPUI app (`crates/gtop`): from the repo root, `GTOP_GUI_CHECK_SCRIPT=<script.json> GTOP_GUI_CHECK_OUT=<dir> cargo test -p gtop gui_check -- --nocapture`.
- Scripts: `crates/gtop/tests/gui_check/`; start from `main-screen.json`.

Prove a UI change on the **real app**, headless: a step script drives it, the tree JSON and the PNG are the evidence. A screenshot alone is not proof; a passing script plus the tree is.

Library and formats: https://github.com/gaboe/rust-gui-testing (README is the source of truth for the script format, selectors and exit codes). Pin the dependency to a `rev`.

## Check a change (the app already has a gui_check)

1. Find the app's check: `rg -n "gui_check|GpuiDriver|NshDriver" --type rust`. gtop's form: `GTOP_GUI_CHECK_SCRIPT=<script.json> GTOP_GUI_CHECK_OUT=<dir> cargo test -p gtop gui_check -- --nocapture`. Existing scripts live next to it (gtop: `crates/gtop/tests/gui_check/`).
2. Write a script for **your** change: act on the element you changed (`press`, `type`, `key`, `scroll`, `hover`), `wait_for` the visible result, then `tree` and `png` (GPUI only) of the end state. Use the app's real size (`"size": [w, h]`); try a second, smaller size when layout or clipping matters.
3. Run it. Exit 0 is the only pass. On exit 1 read the last line of `<out>/report.jsonl`: it names the step and why it failed. Exit 2 is a broken script or setup.
4. Open the tree JSON and confirm the node you changed carries the expected `text`, `value` or state, and look at the PNG.

Done when the script exits 0, the tree shows the expected state of the changed element, and you have looked at the PNG (GPUI). Put the script in the app's script folder when it guards behavior worth keeping.

## Add probes or a check to an app

- **GPUI:** add `rust-gui-testing-gpui` with `default-features = false` as a normal dependency (probes cost nothing then) and `rust-gui-testing-gpui` + `rust-gui-testing-core` as dev-dependencies. Tag what an agent must find: `.probe("id")`, or `.probe(|| format!("row-{pid}"))` for dynamic ids; add `role("textbox")` and `value(..)` to text inputs, `disabled()` to disabled controls, `scroll_y()`/`scroll_x()` plus `scroll_offset(..)` to scroll containers. Copy gtop's `crates/gtop/src/gui_check.rs` shape: a test that returns unless its two env vars are set, builds the app's root view on `HeadlessAppContext`, and calls `rust_gui_testing_core::run`.
- **nsh:** the tree comes from nsh's own screen model; no tags needed. Use `rust-gui-testing-nsh` with the app's nsh version; nsh has no headless renderer, so no PNG.
- The rust-gui-testing GPUI crate pins exact GPUI versions; the app must use the same ones. Read them in the Cargo.toml of the pinned rev.

## Traps

- **hidden:** a node with `hidden: true` cannot be acted on. For GPUI it means clipped away; for nsh, `hidden: false` only means it is in the screen model, which includes rows you would have to scroll to.
- **One match:** every action and `wait_for` needs exactly one non-hidden match. Narrow the selector (`id:` first) instead of relying on order.
- **type** works only on a textbox probe whose value changes; typing into a button fails on purpose.
- **Scroll sign:** `dy > 0` reveals content further down in both backends.
- Known gaps (do not trust these cases blindly): a GPUI element with `visibility: hidden` can still report a press as ok; `type` does not check which field holds focus.

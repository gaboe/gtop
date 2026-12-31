//! The settings and palette panel run headless: a hex typed into a role changes
//! the tokens and the writer saves the custom copy, presets and saved mixes,
//! the random draft, the contrast lines, the CPU scale, the picker popover and
//! the scrolling of the 380 pt panel.
//!
//! The panel mounts beside probe texts (`led=ffb000`, `draft=false` ...) that read
//! the model, so a test looks at the tokens through the screen.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, atomic::Ordering},
    time::{Duration, Instant},
};

use futures::{StreamExt, channel::mpsc};
use gtop_model::{
    format::tracked,
    palette::{self, ColorField, CpuScale, Settings},
};
use gtop_nsh::{
    AppConfig, AppModel, Probe, Source,
    palette_panel::{PaletteState, contrast_status},
    refresh::DEFAULT_INTERVAL,
};
use nsh_core::{Size, prelude::*};
use nsh_testing::{DragOptions, Headless};

mod common;

static ONE_APP: Mutex<()> = Mutex::new(());

type Edit = Box<dyn FnOnce(&AppModel, &PaletteState) + Send>;

struct Panel {
    app: Headless,
    support: PathBuf,
    probe: Arc<Probe>,
    edits: mpsc::UnboundedSender<Edit>,
    _home: tempfile::TempDir,
    _guard: MutexGuard<'static, ()>,
}

fn launch(height: f32) -> Panel {
    launch_with_os(height, None)
}

fn launch_with_os(height: f32, os: Option<nsh_core::platform::Os>) -> Panel {
    let home = tempfile::tempdir().unwrap();
    let support = home.path().join("gtop-nsh");
    let probe = Arc::new(Probe::default());
    let (edits, mut pending) = mpsc::unbounded::<Edit>();
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: gtop_model::test_data::snapshot,
        },
        support_dir: support.clone(),
        interval: DEFAULT_INTERVAL,
        probe: probe.clone(),
    };
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    let mut engine = common::engine(
        common::app_with(config, move |model| {
            model.palette_open.set(true);
            let app_model = model.clone();
            spawn(async move {
                while let Some(edit) = pending.next().await {
                    edit(&app_model, &gtop_nsh::tsx::palette_state());
                }
            });
            let (tokens, settings, interval, open) = (
                model.tokens,
                model.settings,
                model.interval,
                model.palette_open,
            );
            Some(
                view()
                    .absolute()
                    .top_0()
                    .left_0()
                    .pointer_events(PointerEvents::None)
                    .child(dynamic(move || {
                        let state = gtop_nsh::tsx::palette_state();
                        let (draft, picker) = (state.draft, state.picker);
                        vec![
                            view()
                                .flex_col()
                                .child(text(move || format!("led={:06x}", tokens.get().base.led)))
                                .child(text(move || {
                                    format!("ground={:06x}", tokens.get().base.ground)
                                }))
                                .child(text(move || format!("draft={}", draft.get().is_some())))
                                .child(text(move || format!("active={}", settings.get().active)))
                                .child(text(move || {
                                    format!("scale={:?}", settings.get().cpu_scale)
                                }))
                                .child(text(move || {
                                    format!("interval={}", interval.get().as_secs())
                                }))
                                .child(text(move || format!("picker={:?}", picker.get())))
                                .child(text(move || format!("open={}", open.get()))),
                        ]
                    })),
            )
        }),
        Size::new(px(1000.0), px(height + 20.0)),
    );
    if let Some(os) = os {
        engine.environment.os = os;
        engine.environment.idiom = nsh_core::platform::Idiom::Desktop;
    }
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    app.wait_for("id:palette-panel").unwrap();
    Panel {
        app,
        support,
        probe,
        edits,
        _home: home,
        _guard: guard,
    }
}

impl Panel {
    fn edit(&mut self, edit: impl FnOnce(&AppModel, &PaletteState) + Send + 'static) {
        self.edits.unbounded_send(Box::new(edit)).unwrap();
        self.app.wait(Duration::from_millis(50)).unwrap();
    }

    fn sample(&mut self) {
        let ticks = self.probe.ticks.load(Ordering::Acquire);
        self.edit(|model, _| model.refresh_now());
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.probe.ticks.load(Ordering::Acquire) <= ticks {
            assert!(Instant::now() < deadline, "the sample did not arrive");
            self.app.wait(Duration::from_millis(50)).unwrap();
        }
    }

    fn input(&self, selector: &str) -> String {
        self.app
            .screen()
            .input_field_text(selector)
            .unwrap()
            .unwrap()
            .to_owned()
    }

    fn saved(&self) -> Settings {
        Settings::load_from(&self.support.join("palette.json"))
    }

    /// Runs the app until the writer's file satisfies `done` (the writer works
    /// on a blocking thread, so the app has to run for it to land).
    fn wait_saved(&mut self, what: &str, done: impl Fn(&Settings) -> bool) -> Settings {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let settings = self.saved();
            if done(&settings) {
                return settings;
            }
            assert!(
                Instant::now() < deadline,
                "{what}: palette.json never held it"
            );
            self.app.wait(Duration::from_millis(50)).unwrap();
        }
    }

    fn shows(&self, text: &str) -> bool {
        self.app.screen().texts().iter().any(|t| t.trim() == text)
    }

    fn type_hex(&mut self, role: &str, hex: &str) {
        let id = format!("id:hex-{role}");
        self.app.clear(&id).unwrap();
        self.app.type_text(&id, hex).unwrap();
    }
}

fn amber() -> palette::Base {
    palette::presets()[0].base
}

#[test]
fn a_hex_typed_into_the_led_role_changes_the_tokens_and_saves_a_custom_copy() {
    let mut panel = launch(930.0);
    assert!(
        panel.shows("led=ffb000"),
        "{:?}",
        panel.app.screen().texts()
    );
    assert!(!panel.support.join("palette.json").exists());

    // A half-typed color changes nothing.
    panel.type_hex("led", "#12ab3");
    panel.app.wait(Duration::from_millis(100)).unwrap();
    assert!(panel.shows("led=ffb000"));
    assert!(panel.shows("active=0"));

    panel.app.type_text("id:hex-led", "4").unwrap();
    panel.app.wait_for("text:led=12ab34").unwrap();
    // The first edit of a preset makes a custom copy and uses it.
    panel.app.wait_for("text:active=5").unwrap();
    assert!(panel.shows(&tracked("AMBER CUSTOM")));

    let saved = panel.wait_saved("the custom copy", |s| !s.saved.is_empty());
    assert_eq!(saved.saved.len(), 1);
    assert_eq!(saved.saved[0].name, "Amber custom");
    assert_eq!(saved.saved[0].base.led, 0x12ab34);
    assert_eq!(saved.saved[0].base.ground, amber().ground);
    assert_eq!(saved.active, 5);

    // A second edit changes the same copy: no second copy.
    panel.type_hex("ground", "#101112");
    panel.app.wait_for("text:ground=101112").unwrap();
    let saved = panel.wait_saved("the second edit", |s| {
        s.saved.first().is_some_and(|p| p.base.ground == 0x101112)
    });
    assert_eq!(saved.saved.len(), 1);
}

#[test]
fn presets_are_used_by_a_press_and_a_saved_mix_is_deleted_by_its_button() {
    let mut panel = launch(930.0);
    panel.app.press("id:palette-1").unwrap();
    panel.app.wait_for("text:active=1").unwrap();
    let ice = palette::presets()[1].base;
    panel
        .app
        .wait_for(&format!("text:led={:06x}", ice.led))
        .unwrap();
    panel.wait_saved("the second preset", |s| s.active == 1);

    panel.type_hex("led", "#336699");
    panel.app.wait_for("text:active=5").unwrap();
    panel.wait_saved("the copy of Ice", |s| s.saved.len() == 1);
    assert!(panel.shows(&tracked("ICE CUSTOM")));
    assert_eq!(panel.app.screen().count("id:delete-palette-5").unwrap(), 1);
    assert_eq!(panel.app.screen().count("id:delete-palette-4").unwrap(), 0);

    panel.app.press("id:delete-palette-5").unwrap();
    panel.app.wait_for("text:active=0").unwrap();
    panel.app.wait_for("text:led=ffb000").unwrap();
    let saved = panel.wait_saved("the delete", |s| s.saved.is_empty());
    assert_eq!(saved.active, 0);
    assert_eq!(panel.app.screen().count("id:delete-palette-5").unwrap(), 0);
}

#[test]
fn a_random_mix_is_live_but_unsaved_until_save_and_discard_brings_back_the_palette() {
    let mut panel = launch(930.0);
    assert!(panel.shows(&tracked("COLOR CHANGES SAVE AUTOMATICALLY")));
    panel.app.press("id:random").unwrap();
    panel.app.wait_for("text:draft=true").unwrap();
    assert!(!panel.shows("led=ffb000"), "the mix is live in the tokens");
    assert!(panel.shows(&tracked("UNSAVED MIX, ALREADY LIVE")));
    // The draft's colors reach the role rows.
    panel.app.wait(Duration::from_millis(600)).unwrap();
    assert!(
        !panel.support.join("palette.json").exists(),
        "a draft is not written"
    );

    panel.app.press("id:discard-palette").unwrap();
    panel.app.wait_for("text:draft=false").unwrap();
    panel.app.wait_for("text:led=ffb000").unwrap();

    panel.app.press("id:random").unwrap();
    panel.app.wait_for("text:draft=true").unwrap();
    panel.app.type_text("id:mix-name", "Night shift").unwrap();
    panel.app.press("id:save-palette").unwrap();
    panel.app.wait_for("text:draft=false").unwrap();
    panel.app.wait_for("text:active=5").unwrap();
    let saved = panel.wait_saved("the saved mix", |s| s.saved.len() == 1);
    assert_eq!(saved.saved[0].name, "Night shift");
    assert_eq!(saved.active, 5);
    assert_ne!(saved.saved[0].base, amber());
    assert!(panel.shows(&tracked("NIGHT SHIFT")));

    // On a saved mix the same button renames it, and an empty name renames nothing.
    panel.app.clear("id:mix-name").unwrap();
    panel.app.type_text("id:mix-name", "Day shift").unwrap();
    panel.app.press("id:save-palette").unwrap();
    let saved = panel.wait_saved("the rename", |s| s.saved[0].name == "Day shift");
    assert_eq!(saved.saved.len(), 1);
}

#[test]
fn each_role_row_names_its_contrast_and_says_below_aa_under_four_and_a_half() {
    let mut panel = launch(930.0);
    let expected =
        |base: palette::Base, field: ColorField| contrast_status(base.text_contrast(field));
    for field in ColorField::ALL {
        let id = gtop_nsh::palette_panel::ROLE_IDS[field as usize];
        let line = expected(amber(), field);
        assert!(
            panel.shows(&line),
            "{id}: {line} not in {:?}",
            panel.app.screen().texts()
        );
    }

    // An accent that nearly equals the ground cannot be read on it.
    let mut dim = amber();
    dim.led = 0x0c0d0e;
    panel.type_hex("led", "#0c0d0e");
    panel.app.wait_for("text:led=0c0d0e").unwrap();
    let line = expected(dim, ColorField::Led);
    assert!(line.starts_with("Below AA "), "{line}");
    assert!(
        panel.shows(&line),
        "{line} not in {:?}",
        panel.app.screen().texts()
    );
    // The status of the first role is not a lie about a bright color.
    assert!(contrast_status(4.5).starts_with("AA "));
}

#[test]
fn the_cpu_scale_and_the_refresh_interval_switch_and_the_scale_is_saved() {
    let mut panel = launch(930.0);
    assert!(panel.shows("scale=Mac") && panel.shows("interval=3"));
    panel.app.press("id:cpu-scale-core").unwrap();
    panel.app.wait_for("text:scale=Core").unwrap();
    let saved = panel.wait_saved("the scale", |s| s.cpu_scale == CpuScale::Core);
    assert_eq!(saved.active, 0);
    panel.app.press("id:cpu-scale-mac").unwrap();
    panel.app.wait_for("text:scale=Mac").unwrap();
    panel.wait_saved("the scale back", |s| s.cpu_scale == CpuScale::Mac);

    panel.app.press("id:interval-10").unwrap();
    panel.app.wait_for("text:interval=10").unwrap();
    panel.app.press("id:close-settings").unwrap();
    panel.app.wait_for("text:open=false").unwrap();
    assert_eq!(panel.app.screen().count("id:palette-panel").unwrap(), 0);
}

#[test]
fn the_color_picker_opens_beside_its_role_and_a_hex_in_its_field_changes_the_role() {
    let mut panel = launch(930.0);
    panel.app.press("id:picker-led").unwrap();
    panel.app.wait_for("id:picker-led-popup").unwrap();
    // E: the open state is readable by the key map, and its parts are on screen.
    assert!(
        panel.shows("picker=Some(3)"),
        "{:?}",
        panel.app.screen().texts()
    );
    for label in ["Accent color area", "Accent hue", "Accent picker hex"] {
        assert_eq!(
            panel.app.screen().count(&format!("label:{label}")).unwrap(),
            1,
            "{label}"
        );
    }
    println!(
        "E: picker open, popup parts on screen, picker state {:?}",
        panel
            .app
            .screen()
            .texts()
            .iter()
            .filter(|t| t.starts_with("picker="))
            .collect::<Vec<_>>()
    );

    panel.app.clear("label:Accent picker hex").unwrap();
    panel
        .app
        .type_text("label:Accent picker hex", "#336699\n")
        .unwrap();
    panel.app.wait_for("text:led=336699").unwrap();
    let saved = panel.wait_saved("the picked color", |s| {
        s.saved.first().is_some_and(|p| p.base.led == 0x336699)
    });
    assert_eq!(saved.saved[0].name, "Amber custom");
    // The role's hex input follows the picker.
    // The panel's hex input and the picker's own field both show the new color.
    assert!(panel.app.screen().count("text:#336699").unwrap() >= 2);

    panel.app.press_key("escape").unwrap();
    panel.app.wait_for("text:picker=None").unwrap();
    panel
        .app
        .wait_for_gone("id:picker-led-popup", Duration::from_secs(5))
        .unwrap();
}

#[test]
fn the_panel_is_380_points_wide_and_scrolls_when_the_window_is_short() {
    let mut panel = launch(500.0);
    let bounds = panel
        .app
        .screen()
        .layout("id:palette-panel")
        .unwrap()
        .unwrap()
        .bounds;
    assert_eq!(bounds.size.width.0, 380.0);
    assert_eq!(
        bounds.size.height.0, 500.0,
        "the panel fills the window height"
    );
    // The content is taller than the panel, so it scrolls.
    panel.app.scroll("id:palette-panel", px(150.0)).unwrap();
}

#[test]
fn the_color_swatch_is_the_size_of_the_gpui_small_color_picker() {
    let panel = launch(700.0);
    let frame = panel
        .app
        .screen()
        .layout("id:picker-led")
        .unwrap()
        .unwrap_or_else(|| panic!("no swatch"))
        .bounds;
    assert_eq!((frame.size.width.0, frame.size.height.0), (14.0, 14.0));
}

#[test]
fn the_presets_line_sets_t_cycles_at_the_gpui_offset() {
    let panel = launch(700.0);
    let line = format!("PRESETS AND SAVED MIXES{}T CYCLES", " ".repeat(25));
    assert!(panel.shows(&tracked(&line)), "{line:?} is not on screen");
}

#[test]
fn each_open_uses_one_projection_and_a_closed_panel_ignores_a_sample() {
    let mut panel = launch(930.0);
    let first = panel.probe.palette_projections.load(Ordering::Relaxed);
    assert_eq!(first, 1);
    for opening in 2..=20 {
        panel.app.press("id:close-settings").unwrap();
        panel
            .app
            .wait_for_gone("id:palette-panel", Duration::from_secs(5))
            .unwrap();
        let closed = panel.probe.palette_projections.load(Ordering::Relaxed);
        if opening == 20 {
            panel.sample();
            assert_eq!(
                panel.probe.palette_projections.load(Ordering::Relaxed),
                closed
            );
        }
        panel.app.press_key("s").unwrap();
        panel.app.wait_for("id:palette-panel").unwrap();
        assert_eq!(
            panel.probe.palette_projections.load(Ordering::Relaxed) - closed,
            first
        );
    }
}

#[test]
fn a_sample_and_edits_keep_the_open_picker_text_and_caret() {
    let mut panel = launch(930.0);
    let field = "label:Accent picker hex";
    panel.app.press("id:picker-led").unwrap();
    panel.app.wait_for("id:picker-led-popup").unwrap();
    panel.app.clear(field).unwrap();
    panel.app.type_text(field, "#12ab3").unwrap();

    panel.sample();
    panel.edit(|_, state| state.edit_color(ColorField::Ground, 0x101112));
    panel.app.wait_for("id:palette-5").unwrap();
    panel.edit(|_, state| state.edit_color(ColorField::Hot, 0x902010));
    assert!(panel.shows("picker=Some(3)"));
    assert_eq!(panel.input(field), "#12ab3");
    panel.app.press_char("4").unwrap();
    assert_eq!(panel.input(field), "#12ab34");
    panel.app.press_key("enter").unwrap();
    panel.app.wait_for("text:led=12ab34").unwrap();

    panel.app.press_key("escape").unwrap();
    panel
        .app
        .wait_for_gone("id:picker-led-popup", Duration::from_secs(5))
        .unwrap();
    panel.app.press("id:picker-hot").unwrap();
    panel.app.wait_for("id:picker-hot-popup").unwrap();
    assert!(panel.shows("picker=Some(4)"));
}

#[test]
fn a_list_change_between_press_and_release_cancels_the_delete() {
    let mut panel = launch(930.0);
    panel.type_hex("led", "#336699");
    panel.app.wait_for("id:delete-palette-5").unwrap();
    let row = "id:delete-palette-5";
    panel
        .app
        .drag_and_hold(
            row,
            nsh_core::geometry::point(px(0.), px(0.)),
            DragOptions::default().hold(Duration::from_millis(180)),
        )
        .unwrap();

    panel.edit(|_, state| {
        state.random();
        state.save_or_rename();
    });
    panel.app.wait_for("id:delete-palette-6").unwrap();
    panel.app.drop_held().unwrap();
    assert_eq!(panel.app.screen().count(row).unwrap(), 1);
    assert_eq!(panel.app.screen().count("id:delete-palette-6").unwrap(), 1);
    panel.app.press(row).unwrap();
    let saved = panel.wait_saved("the fresh delete", |s| {
        s.saved.len() == 1 && s.saved[0].name == "Mix 2"
    });
    assert_eq!(saved.active, 0);
}

#[test]
fn tab_and_shift_tab_put_the_next_letter_in_the_first_or_last_hex() {
    for (key, role) in [("tab", "ground"), ("shift+tab", "ok")] {
        let mut panel = launch(930.0);
        let selector = format!("id:hex-{role}");
        let original = panel.input(&selector);
        panel.app.press_key(key).unwrap();
        panel.app.press_char("a").unwrap();
        let edited = panel.input(&selector);
        assert_eq!(edited.len(), original.len() + 1, "{key}: {edited}");
        assert_eq!(edited.replace('a', ""), original.replace('a', ""));
    }
}

#[test]
fn palette_layout_frames() {
    let mut panel = launch(930.0);
    let mut actual = String::new();
    for preset in [0, 4] {
        panel.app.press(&format!("id:palette-{preset}")).unwrap();
        panel
            .app
            .wait_for(&format!("text:active={preset}"))
            .unwrap();
        let bounds = |panel: &Panel, selector: &str| {
            panel.app.screen().layout(selector).unwrap().unwrap().bounds
        };
        let origin = bounds(&panel, "id:palette-panel").origin;
        let mut frames = Vec::new();
        let mut record = |panel: &Panel, selector: &str| {
            let frame = bounds(panel, selector);
            frames.push(format!(
                "{selector} {:.2} {:.2} {:.2} {:.2}",
                frame.origin.x.0 - origin.x.0,
                frame.origin.y.0 - origin.y.0,
                frame.size.width.0,
                frame.size.height.0
            ));
        };
        for selector in [
            "id:palette-panel",
            "id:cpu-scale-mac",
            "id:memory-footprint",
            "id:palette-0",
            "id:palette-1",
            "id:palette-2",
            "id:palette-3",
            "id:palette-4",
            "id:random",
            "id:palette-status",
            "id:mix-name",
            "id:interval-1",
            "id:close-settings",
        ] {
            record(&panel, selector);
        }
        for role in gtop_nsh::palette_panel::ROLE_IDS {
            for part in ["picker", "contrast", "hex"] {
                record(&panel, &format!("id:{part}-{role}"));
            }
        }
        panel.app.press("id:picker-led").unwrap();
        panel.app.wait_for("id:picker-led-popup").unwrap();
        for selector in [
            "id:picker-led-popup",
            "label:Accent color area",
            "label:Accent hue",
            "label:Accent picker hex",
        ] {
            record(&panel, selector);
        }
        actual.push_str(&format!("preset {preset}\n{}\n", frames.join("\n")));
        panel.app.press_key("escape").unwrap();
    }
    print!("{actual}");
    let baseline = include_str!("palette-layout.txt");
    for (actual, baseline) in actual.lines().zip(baseline.lines()) {
        assert_eq!(actual, baseline);
    }
    assert_eq!(actual.lines().count(), baseline.lines().count());
}

fn launch_desktop() -> Panel {
    launch_with_os(930.0, Some(nsh_core::platform::Os::MacOs))
}

fn hold(panel: &mut Panel, selector: &str) {
    panel
        .app
        .drag_and_hold(
            selector,
            nsh_core::geometry::point(px(0.), px(0.)),
            DragOptions::default(),
        )
        .unwrap();
}

fn rename_press_edge(panel: &mut Panel, edge: EventKind) {
    press_edge(panel, "id:save-palette", edge);
}

fn press_edge(panel: &mut Panel, selector: &str, edge: EventKind) {
    let screen = panel.app.screen();
    let target = screen.press_target(selector).unwrap().unwrap();
    let bounds = screen.layout(selector).unwrap().unwrap().bounds;
    let position = bounds.size.center();
    // Headless drag emits a press without a click count. Send the mouse
    // payload that the desktop sends for the two edges of this press.
    let payload = EventPayload::Press(nsh_core::PressEvent {
        position,
        page_position: bounds.origin + position,
        modifiers: Default::default(),
        clicks: 1,
    });
    panel
        .app
        .engine()
        .control()
        .dispatch_event(target, edge, payload);
    panel.app.wait(Duration::from_millis(50)).unwrap();
}

fn saved_mixes(panel: &mut Panel, names: [&'static str; 2]) {
    panel.edit(|_, state| {
        for color in [0x123456, 0x123457] {
            state.random();
            state.edit_color(ColorField::Led, color);
            state.save_or_rename();
        }
    });
    // The rows of the two mixes reach the screen after the edit, not with it.
    panel.app.wait_for("id:palette-6").unwrap();
    for (index, name) in names.into_iter().enumerate() {
        panel
            .app
            .press(&format!("id:palette-{}", index + 5))
            .unwrap();
        panel.app.clear("id:mix-name").unwrap();
        panel.app.type_text("id:mix-name", name).unwrap();
        panel.app.press("id:save-palette").unwrap();
    }
    panel.app.press("id:palette-5").unwrap();
    panel.wait_saved("two named mixes", |s| {
        s.active == 5 && s.saved.iter().map(|p| p.name.as_str()).eq(names)
    });
}

#[test]
fn palette_fix_picker_alpha_and_drags_save_rgb() {
    let mut panel = launch(930.0);
    panel.app.press("id:picker-led").unwrap();
    let field = "label:Accent picker hex";
    panel.app.clear(field).unwrap();
    panel.app.type_text(field, "#12ab3480").unwrap();
    panel.app.press_key("enter").unwrap();
    assert_eq!(panel.input("id:hex-led"), "#12ab34");
    let saved = panel.wait_saved("picker RGB", |s| s.base().led == 0x12ab34);
    let mut before = saved.base().led;
    for (selector, dx, dy) in [
        ("label:Accent color area", 40., -20.),
        ("label:Accent hue", 40., 0.),
    ] {
        panel
            .app
            .drag(
                selector,
                nsh_core::geometry::point(px(dx), px(dy)),
                DragOptions::default(),
            )
            .unwrap();
        let hex = panel.input("id:hex-led");
        let after = u32::from_str_radix(hex.strip_prefix('#').unwrap(), 16).unwrap();
        assert_ne!(after, before, "{selector}");
        panel.wait_saved(selector, |s| s.base().led == after);
        before = after;
    }
}

#[test]
fn palette_fix_held_rename_does_not_rename_the_next_mix() {
    let mut panel = launch_desktop();
    saved_mixes(&mut panel, ["First", "Second"]);
    panel.app.clear("id:mix-name").unwrap();
    panel.app.type_text("id:mix-name", "Wrong name").unwrap();
    panel.app.press_key("escape").unwrap();
    rename_press_edge(&mut panel, EventKind::PressDown);
    panel.app.press_key("t").unwrap();
    panel.app.wait_for("text:active=6").unwrap();
    rename_press_edge(&mut panel, EventKind::Press);
    assert!(panel.shows(&tracked("FIRST")));
    assert!(panel.shows(&tracked("SECOND")));
}

#[test]
fn palette_fix_held_rename_does_not_save_a_new_draft() {
    let mut panel = launch_desktop();
    panel.type_hex("led", "#123456");
    panel.app.press_key("escape").unwrap();
    rename_press_edge(&mut panel, EventKind::PressDown);
    panel.app.press_key("r").unwrap();
    panel.app.wait_for("text:draft=true").unwrap();
    rename_press_edge(&mut panel, EventKind::Press);
    assert!(panel.shows("draft=true"));
    assert_eq!(panel.app.screen().count("id:palette-6").unwrap(), 0);
}

#[test]
fn a_second_random_mix_cancels_the_held_save() {
    let mut panel = launch_desktop();
    panel.app.press_key("r").unwrap();
    panel.app.wait_for("text:draft=true").unwrap();
    rename_press_edge(&mut panel, EventKind::PressDown);
    panel.app.press_key("r").unwrap();
    rename_press_edge(&mut panel, EventKind::Press);
    assert!(panel.shows("draft=true"));
    assert_eq!(panel.app.screen().count("id:palette-5").unwrap(), 0);
    assert!(panel.saved().saved.is_empty());
}

#[test]
fn a_random_mix_cancels_a_held_use_and_a_held_del() {
    let mut panel = launch_desktop();
    saved_mixes(&mut panel, ["First", "Second"]);
    for held in ["id:delete-palette-6", "id:palette-6"] {
        panel.edit(|_, state| state.use_palette(0));
        press_edge(&mut panel, held, EventKind::PressDown);
        panel.app.press_key("r").unwrap();
        panel.app.wait_for("text:draft=true").unwrap();
        press_edge(&mut panel, held, EventKind::Press);
        assert!(panel.shows("draft=true"), "{held}");
        assert!(panel.shows("active=0"), "{held}");
        assert!(panel.shows(&tracked("SECOND")), "{held}");
    }
}

#[test]
fn a_random_mix_leaves_the_focus_on_the_chosen_row() {
    let mut panel = launch_desktop();
    panel.type_hex("led", "#123456");
    // Headless's terminal pointer can give a button keyboard focus directly.
    panel
        .app
        .set_environment("focusable pointer", |environment| {
            environment.idiom = nsh_core::platform::Idiom::Terminal;
        })
        .unwrap();
    let row = "id:palette-5";
    panel.app.press(row).unwrap();
    panel
        .app
        .set_environment("desktop pointer", |environment| {
            environment.idiom = nsh_core::platform::Idiom::Desktop;
        })
        .unwrap();
    panel.edit(|_, state| state.use_palette(0));
    panel.app.press_key("enter").unwrap();
    assert!(panel.shows("active=5"), "Enter uses the focused row");
    let focused = panel.app.screen().id(row).unwrap();
    panel.app.press_key("r").unwrap();
    panel.app.wait_for("text:draft=true").unwrap();
    panel.app.press_key("enter").unwrap();
    assert!(panel.shows("draft=false"), "Enter still reaches the row");
    assert_eq!(panel.app.screen().id(row).unwrap(), focused);
}

#[test]
fn dragging_a_preset_color_saves_while_the_picker_is_held() {
    let mut panel = launch(930.0);
    panel.app.press("id:picker-led").unwrap();
    panel.app.wait_for("id:picker-led-popup").unwrap();
    panel
        .app
        .drag_and_hold(
            "label:Accent color area",
            nsh_core::geometry::point(px(40.), px(-20.)),
            DragOptions::default(),
        )
        .unwrap();
    let saved = panel.wait_saved("the held color", |s| s.saved.len() == 1);
    assert_ne!(saved.base().led, amber().led);
    panel.app.drop_held().unwrap();
}

#[test]
fn palette_fix_deleting_a_focused_mix_retires_its_row() {
    let mut panel = launch_desktop();
    saved_mixes(&mut panel, ["Twin", "Twin"]);
    // Headless's terminal pointer can give a button keyboard focus directly.
    panel
        .app
        .set_environment("focusable pointer", |environment| {
            environment.idiom = nsh_core::platform::Idiom::Terminal;
        })
        .unwrap();
    let row = "id:palette-5";
    panel.app.press(row).unwrap();
    panel
        .app
        .set_environment("desktop pointer", |environment| {
            environment.idiom = nsh_core::platform::Idiom::Desktop;
        })
        .unwrap();
    panel.edit(|_, state| state.use_palette(0));
    panel.app.press_key("enter").unwrap();
    assert!(panel.shows("active=5"), "Enter uses the focused first mix");
    let focused_row = panel.app.screen().id(row).unwrap();
    hold(&mut panel, "id:delete-palette-5");
    panel.app.drop_held().unwrap();
    panel.app.press_key("enter").unwrap();
    assert!(panel.shows("active=0"));
    assert_ne!(panel.app.screen().id(row).unwrap(), focused_row);
    let saved = panel.wait_saved("the surviving mix", |s| s.saved.len() == 1);
    assert_eq!(saved.active, 0);
    assert_eq!(saved.saved[0].base.led, 0x123457);
}

#[test]
fn palette_fix_saved_color_edit_keeps_a_held_use_press() {
    let mut panel = launch(930.0);
    panel.type_hex("led", "#123456");
    panel.app.press("id:palette-0").unwrap();
    hold(&mut panel, "id:palette-5");
    panel.edit(|_, state| {
        state.use_palette(5);
        state.edit_color(ColorField::Ground, 0x101112);
        state.use_palette(0);
    });
    panel.app.drop_held().unwrap();
    assert!(panel.shows("active=5"));
}

#[test]
fn palette_fix_desktop_press_switches_pickers_without_a_second_press() {
    let mut panel = launch_desktop();
    panel.app.press("id:picker-led").unwrap();
    panel.app.wait_for("id:picker-led-popup").unwrap();
    panel.app.press("id:picker-hot").unwrap();
    assert!(panel.shows("picker=Some(4)"));
    panel.app.wait_for("id:picker-hot-popup").unwrap();
    panel
        .app
        .wait_for_gone("id:picker-led-popup", Duration::from_secs(5))
        .unwrap();
}

#[test]
fn palette_fix_picker_and_saved_controls_match_the_original_layout() {
    let mut panel = launch(1100.0);
    let bounds = |panel: &Panel, selector: &str| {
        panel.app.screen().layout(selector).unwrap().unwrap().bounds
    };
    let mut accent = None;
    for role in ["led", "ground", "plate", "silk", "hot", "ok"] {
        let swatch = format!("id:picker-{role}");
        let popup = format!("{swatch}-popup");
        panel.app.press(&swatch).unwrap();
        panel.app.wait_for(&popup).unwrap();
        let frame = bounds(&panel, &popup);
        let origin = bounds(&panel, &swatch).origin;
        let layout = (
            frame.size,
            frame.origin.x.0 - origin.x.0,
            frame.origin.y.0 - origin.y.0,
        );
        if let Some(accent) = accent {
            assert_eq!(layout, accent, "{role}");
        } else {
            assert_eq!(frame.size, Size::new(px(220.), px(188.)));
            accent = Some(layout);
        }
        panel.app.press_key("escape").unwrap();
        panel
            .app
            .wait_for_gone(&popup, Duration::from_secs(5))
            .unwrap();
    }

    panel.type_hex("led", "#123456");
    let row = bounds(&panel, "id:palette-5");
    let del = bounds(&panel, "id:delete-palette-5");
    assert_eq!(row.size, Size::new(px(299.), px(32.)));
    assert_eq!(del.size, Size::new(px(39.), px(32.)));
    panel.app.press("id:random").unwrap();
    assert!(panel.shows("draft=true"));
    for (id, width) in [("id:save-palette", 44.), ("id:discard-palette", 61.)] {
        assert_eq!(bounds(&panel, id).size, Size::new(px(width), px(32.)));
    }
}

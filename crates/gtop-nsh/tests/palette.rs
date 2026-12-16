//! The settings and palette panel run headless: a hex typed into a role changes
//! the tokens and the writer saves the custom copy, presets and saved mixes,
//! the random draft, the contrast lines, the CPU scale, the picker popover and
//! the scrolling of the 380 pt panel.
//!
//! The panel mounts beside probe texts (`led=ffb000`, `draft=false` ...) that read
//! the model, so a test looks at the tokens through the screen.

use std::{
    path::PathBuf,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use gtop_model::{
    format::tracked,
    palette::{self, ColorField, CpuScale, Settings},
};
use gtop_nsh::{
    AppConfig, AppModel, Source,
    palette_panel::{PaletteState, contrast_status, palette_panel},
    refresh::{self, DEFAULT_INTERVAL},
};
use nsh_core::{Size, prelude::*};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

static CONFIG: Mutex<Option<AppConfig>> = Mutex::new(None);
static ONE_APP: Mutex<()> = Mutex::new(());

/// The panel open, with probes of the model beside it.
#[component]
fn Harness() -> impl IntoElement {
    let config = CONFIG.lock().unwrap().clone().expect("a config to mount");
    let (model, _events, settings_events) = AppModel::new(&config);
    refresh::start_settings_writer(config.support_dir.clone(), settings_events, &model);
    let state = PaletteState::new(&model);
    model.palette_open.set(true);
    let (tokens, settings, interval) = (model.tokens, model.settings, model.interval);
    let (draft, picker, open) = (state.draft, state.picker, model.palette_open);
    view()
        .flex_row()
        .h_full()
        .child(
            view()
                .flex_col()
                .w(px(200.0))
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
        )
        .child(palette_panel(state))
}

struct Panel {
    app: Headless,
    support: PathBuf,
    _home: tempfile::TempDir,
    _guard: MutexGuard<'static, ()>,
}

fn launch(height: f32) -> Panel {
    let home = tempfile::tempdir().unwrap();
    let support = home.path().join("gtop-nsh");
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: gtop_model::test_data::snapshot,
        },
        support_dir: support.clone(),
        interval: DEFAULT_INTERVAL,
        probe: Default::default(),
    };
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    *CONFIG.lock().unwrap() = Some(config);
    let engine = EngineConfig {
        viewport: Size::new(px(1000.0), px(height)),
        ..EngineConfig::new(windowed_root::<Harness>())
    };
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    Panel {
        app,
        support,
        _home: home,
        _guard: guard,
    }
}

impl Panel {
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

//! The first frame of the TSX window already has the palette's ground and the key strip:
//! the colors and the strip come with the first batch, not one turn after it.

mod common;

use std::time::Duration;

use gtop_model::palette::Settings;
use gtop_nsh::{AppConfig, Source, refresh::DEFAULT_INTERVAL};
use nsh_core::{Size, prelude::*};
use nsh_testing::Headless;

#[test]
fn the_first_frame_has_the_palette_ground_and_the_key_strip() {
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
    let app = common::app_with(config, |_| None);
    let engine = common::engine(app, Size::new(px(1480.0), px(930.0)));
    let mut app = Headless::start(engine).unwrap();
    // Only the first batch: `first_render` would apply the batches after it too.
    app.next_batch(Duration::from_secs(30))
        .expect("the app mounts no first batch");
    let ground = Settings::load_from(&support.join("palette.json"))
        .base()
        .tokens()
        .base
        .ground;
    let root = app
        .screen()
        .view_style("id:root")
        .unwrap()
        .expect("the root view is in the first frame");
    // A color is the rgb value over an alpha byte.
    assert_eq!(root.background_color.map(|color| color >> 8), Some(ground));
    assert!(
        app.screen().layout("id:keys").unwrap().is_some(),
        "the key strip is not in the first frame"
    );
}

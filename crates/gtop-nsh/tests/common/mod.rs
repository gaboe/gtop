//! Starts the TSX app headless: the bundle `nsh build` writes, with the Rust sets it
//! imports. Build the bundle first: `(cd crates/gtop-nsh && nsh build)`.

use std::path::Path;

use gtop_nsh::{AppConfig, AppModel, tsx};
use nsh_core::{Points, Size, prelude::*};
use nsh_engine::{App, Bundle, EngineConfig, Limits};

/// The TSX app over `config`. `setup` runs on its model before the tasks start, and
/// the view it returns shows above the frame.
pub fn app_with(
    config: AppConfig,
    setup: impl FnOnce(&AppModel) -> Option<View> + Send + 'static,
) -> App {
    tsx::prepare(config, setup);
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(".nsh/out/bundle.js");
    let bundle = Bundle::read(&path).unwrap_or_else(|error| {
        panic!(
            "{}: {error}. Build the bundle first: (cd crates/gtop-nsh && nsh build)",
            path.display()
        )
    });
    App::from(bundle)
}

/// An engine that runs `app` with a window of `viewport` points.
pub fn engine(app: impl Into<App>, viewport: Size<Points>) -> EngineConfig {
    let mut engine = EngineConfig {
        viewport,
        ui_sets: gtop_nsh::ui_sets(),
        limits: Limits::standalone(),
        ..EngineConfig::new(app)
    };
    engine.__set_first_window_size(viewport);
    engine
}

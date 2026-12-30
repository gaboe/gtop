//! The gtop app on NSH (AppKit or GTK 4).
//!
//! The window and the layout are TSX (`App.tsx`); the model, its tasks and the
//! views are Rust, which TSX imports as `gtop/native` ([`tsx`]).

pub mod app;
pub mod confirm;
pub mod details;
pub mod disk;
pub mod glow;
pub mod history_view;
pub mod keys;
pub mod menu;
pub mod palette_panel;
pub mod processes;
pub mod refresh;
pub mod theme;
pub mod tower;
pub mod treemap;
pub mod tsx;
pub mod vfd;

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use nsh_core::prelude::*;

pub use app::AppModel;
pub use refresh::{AppConfig, Probe, Source};

/// The window's content size when it opens, in points. `App.tsx` says the same.
pub const WINDOW_SIZE: (i32, i32) = (1480, 930);

/// What `App.tsx` imports from `gtop/native`.
#[native_module("gtop/native")]
fn native(registry: &mut Registry) {
    registry
        .register::<tsx::AppHost>()
        .register::<tsx::TowerPane>()
        .register::<tsx::HistoryPane>()
        .register::<tsx::KillQuestion>()
        .register::<tsx::DiskPane>()
        .register::<tsx::SidePane>()
        .module::<tsx::Frame>();
}

/// The sets of components and modules the engine that runs the TSX app serves.
pub fn ui_sets() -> Vec<Registry> {
    vec![
        nsh_base::registry_of([nsh_base::parts::core as nsh_base::parts::Part]),
        registry(),
    ]
}

/// The TSX app of the running binary `exe`: `bundle.js` in `dir` when
/// `GTOP_NSH_BUNDLE_DIR` gives one, else in the resources of the package, `Resources/nsh`
/// of the macOS bundle and `share/gtop/nsh` of the Linux archive.
pub fn bundle_path(exe: &Path, dir: Option<OsString>) -> PathBuf {
    let dir = dir.map_or_else(
        || {
            let above = exe.parent().and_then(Path::parent).unwrap_or(exe);
            if cfg!(target_os = "macos") {
                above.join("Resources/nsh")
            } else {
                above.join("share/gtop/nsh")
            }
        },
        PathBuf::from,
    );
    dir.join("bundle.js")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_is_read_from_the_package_unless_a_folder_is_given() {
        let exe = if cfg!(target_os = "macos") {
            "/opt/gtop.app/Contents/MacOS/gtop"
        } else {
            "/opt/gtop/bin/gtop"
        };
        let packaged = if cfg!(target_os = "macos") {
            "/opt/gtop.app/Contents/Resources/nsh/bundle.js"
        } else {
            "/opt/gtop/share/gtop/nsh/bundle.js"
        };
        assert_eq!(bundle_path(Path::new(exe), None), Path::new(packaged));
        assert_eq!(
            bundle_path(Path::new(exe), Some("/tmp/out".into())),
            Path::new("/tmp/out/bundle.js")
        );
    }
}

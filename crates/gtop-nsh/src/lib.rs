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
pub mod js_errors;
pub mod keys;
pub mod menu;
pub mod palette_panel;
pub mod processes;
pub mod refresh;
mod settings;
pub mod theme;
pub mod tower;
pub mod treemap;
pub mod tsx;
pub mod vfd;

use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use nsh_core::prelude::*;

pub use app::AppModel;
pub use refresh::{AppConfig, Probe, Source};

/// The window's content size when it opens, in points. `ui/window.ts` gives the same.
pub const WINDOW_SIZE: (i32, i32) = (1480, 930);

/// What `App.tsx` imports from `gtop/native`.
#[native_module("gtop/native")]
fn native(registry: &mut Registry) {
    registry
        .register::<tsx::AppHost>()
        .register::<tsx::TowerPane>()
        .register::<history_view::parts::SearchBar>()
        .register::<history_view::parts::ProcessList>()
        .register::<history_view::parts::HistoryTable>()
        .register::<history_view::parts::HistoryTape>()
        .register::<history_view::parts::MomentRanking>()
        .register::<history_view::parts::Lit>()
        .register::<history_view::parts::WellDots>()
        .module::<history_view::projection::History>()
        .register::<tsx::KillQuestion>()
        .register::<tsx::DiskPane>()
        .register::<disk::parts::DiskMap>()
        .register::<disk::parts::DiskHover>()
        .register::<disk::parts::DiskFilter>()
        .register::<disk::parts::DiskSiblings>()
        .register::<disk::parts::DiskFindings>()
        .register::<disk::parts::DiskEntries>()
        .register::<disk::parts::DiskFolderRows>()
        .register::<disk::parts::InspectorEdge>()
        .register::<disk::parts::DiskScrews>()
        .register::<disk::parts::DiskQuestion>()
        .module::<disk::projection::Disk>()
        .register::<details::projection::DetailsFrame>()
        .register::<details::projection::DetailsBody>()
        .register::<details::projection::DetailsCpu>()
        .register::<details::projection::DetailsAnalysis>()
        .register::<details::projection::DetailsReadouts>()
        .register::<details::projection::DetailsEnvironment>()
        .module::<details::projection::ProcessDetails>()
        .register::<palette_panel::PaletteHex>()
        .module::<settings::Settings>()
        .module::<tsx::Frame>();
}

/// The sets of components and modules the engine that runs the TSX app serves.
pub fn ui_sets() -> Vec<Registry> {
    let settings_controls: nsh_base::parts::Part = |registry| {
        registry
            .register::<nsh_base::Popover>()
            .register::<nsh_base::ColorPicker>()
            .register::<nsh_base::ColorArea>()
            .register::<nsh_base::ColorSlider>()
            .register::<nsh_base::ColorField>();
    };
    vec![registry(), nsh_base::registry_of([settings_controls])]
}

/// The TSX app of the running binary `exe`: `bundle.js` in `dir` when
/// `GTOP_NSH_BUNDLE_DIR` gives one, else in the resources of the package, `Resources/nsh`
/// of the macOS bundle and `lib/gtop/nsh` of the Linux archive. A link to the executable
/// finds the package of its target.
pub fn bundle_path(exe: &Path, dir: Option<OsString>) -> PathBuf {
    let exe = fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    let dir = dir.map_or_else(
        || {
            let above = exe.parent().and_then(Path::parent).unwrap_or(exe.as_path());
            if cfg!(target_os = "macos") {
                above.join("Resources/nsh")
            } else {
                above.join("lib/gtop/nsh")
            }
        },
        PathBuf::from,
    );
    dir.join("bundle.js")
}

/// How long the window may take to get its first layout before the start counts as failed.
pub const STARTUP_LIMIT: Duration = Duration::from_secs(30);

/// Whether a start has failed: no first layout came within `STARTUP_LIMIT` of `elapsed`.
/// The elapsed time comes from an `Instant`, which stops while the Mac sleeps.
pub fn startup_failed(laid_out: bool, elapsed: Duration) -> bool {
    !laid_out && elapsed >= STARTUP_LIMIT
}

/// Reports a start whose window cannot open: prints `reason`, shows the alert on macOS when
/// `alert` is set, and ends the process with code 1 when no first layout came.
pub fn window_failed(reason: &str, alert: bool) {
    eprintln!("gtop cannot open its window: {reason}");
    if alert {
        alert_failed_start();
    }
    if !tsx::laid_out() {
        std::process::exit(1);
    }
}

/// Shows the alert of a failed start. Its text is fixed: nothing of the failure goes into it.
#[cfg(target_os = "macos")]
fn alert_failed_start() {
    let _ = std::process::Command::new("/usr/bin/osascript")
        .args([
            "-e",
            r#"display alert "gtop cannot open its window" message "Install gtop again.""#,
        ])
        .status();
}

#[cfg(not(target_os = "macos"))]
fn alert_failed_start() {}

/// What `--exit-after` reports: a run whose window never got its first layout failed.
pub fn smoke_run_outcome(laid_out: bool) -> Result<(), &'static str> {
    if laid_out {
        Ok(())
    } else {
        Err("gtop drew no window: its first layout did not come")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The folders of the package, relative to the executable and the bundle.
    fn packaged() -> (&'static str, &'static str) {
        if cfg!(target_os = "macos") {
            ("Contents/MacOS/gtop", "Contents/Resources/nsh")
        } else {
            ("bin/gtop", "lib/gtop/nsh")
        }
    }

    #[test]
    fn the_app_is_read_from_the_package_unless_a_folder_is_given() {
        let (exe, bundle) = packaged();
        let exe = Path::new("/opt/gtop").join(exe);
        let packaged = Path::new("/opt/gtop").join(bundle).join("bundle.js");
        assert_eq!(bundle_path(&exe, None), packaged);
        assert_eq!(
            bundle_path(&exe, Some("/tmp/out".into())),
            Path::new("/tmp/out/bundle.js")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_the_executable_finds_the_package_of_its_target() {
        let (exe, bundle) = packaged();
        let root = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(root.path()).unwrap();
        let real = root.join(exe);
        fs::create_dir_all(real.parent().unwrap()).unwrap();
        fs::write(&real, b"").unwrap();
        let link = root.join("links/gtop");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(
            bundle_path(&link, None),
            root.join(bundle).join("bundle.js")
        );
    }

    #[test]
    fn the_window_opens_at_the_size_its_options_give() {
        let options = include_str!("../ui/window.ts");
        let size = format!(
            "defaultSize: {{ width: {}, height: {} }}",
            WINDOW_SIZE.0, WINDOW_SIZE.1
        );
        assert!(options.contains(&size), "ui/window.ts has no `{size}`");
    }

    #[test]
    fn a_start_fails_only_when_no_first_layout_came_within_the_limit() {
        assert!(!startup_failed(false, Duration::from_secs(29)));
        assert!(startup_failed(false, Duration::from_secs(30)));
        assert!(!startup_failed(true, Duration::from_secs(60)));
    }

    #[test]
    fn a_smoke_run_fails_when_no_window_was_laid_out() {
        assert_eq!(smoke_run_outcome(true), Ok(()));
        assert!(smoke_run_outcome(false).is_err());
    }
}

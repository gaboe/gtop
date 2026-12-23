//! gtop on NSH (AppKit backend): the same app as the GPUI one, rebuilt on NSH 0.9.0
//! to measure both side by side.
//!
//! `lib.rs` owns the module list. Every later slice fills its own file and adds
//! one line at its slot marker in `app.rs`.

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
pub mod vfd;

use nsh_core::{
    Points, Size,
    desktop::WindowAttributes,
    element::desktop::{quit, window as app_window},
    prelude::*,
};

pub use app::{AppModel, screen, screen_with};
pub use refresh::{AppConfig, Probe, Source};

/// The window's content size when it opens, in points.
pub const WINDOW_SIZE: (i32, i32) = (1480, 930);
/// The least content size the user may give the window, in points.
pub const MIN_SIZE: (f32, f32) = (1200.0, 720.0);

/// The attributes the main window sets over its defaults.
pub fn window_attributes() -> WindowAttributes {
    let mut attributes = WindowAttributes::default();
    attributes.close_on_press = Some(false);
    attributes.min_size = Some(Some(Size::new(Points(MIN_SIZE.0), Points(MIN_SIZE.1))));
    attributes
}

/// The main window with the app in it, for the source `config` names. Its close
/// button and Cmd+W quit the app, as nothing could open the window again. The
/// window itself stays until then: its content saves the settings and the history.
pub fn main_window(config: AppConfig) -> impl IntoElement {
    app_window()
        .id("main")
        .title("gtop")
        .attributes(window_attributes())
        .on_close_press(|_| quit())
        .content(move || screen(config.clone()))
}

/// The app for the source `config` names: the application menu and the main window.
pub fn app_with(config: AppConfig) -> impl IntoElement {
    menu::install();
    main_window(config)
}

/// The app's root: one window with the installed app in it.
#[component]
pub fn App() -> impl IntoElement {
    app_with(AppConfig::system())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_may_not_shrink_below_the_gpui_minimum() {
        let size = window_attributes().min_size.flatten().unwrap();
        assert_eq!((size.width.0, size.height.0), (1200.0, 720.0));
    }
}

//! S11: the application menu. GPUI's app has none beyond the system's; NSH sets
//! one app menu with Quit, which the platform shows with its shortcut.

use nsh_core::{
    desktop::MenuRole,
    element::desktop::{MenuItem, set_application_menu},
};

/// The menu bar's items: the app's menu, holding Quit.
pub fn items() -> Vec<MenuItem> {
    vec![MenuItem::submenu("gtop", [MenuItem::role(MenuRole::Quit)])]
}

/// Sets the application menu. Call it where the app's root is built.
pub fn install() {
    set_application_menu(items());
}

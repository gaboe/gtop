//! The pure logic of gtop: process and disk models, history, palette, and
//! settings. The GPUI app (crates/gtop) and the NSH app (crates/gtop-nsh) share
//! it. Nothing in this crate draws.

pub mod analysis;
pub mod column_widths;
pub mod command_display;
pub mod details_model;
pub mod details_width;
pub mod disk_controls;
pub mod disk_map;
pub mod disk_scan;
pub mod disk_session;
pub mod format;
pub mod history;
pub mod inspector_model;
pub mod model;
pub mod now_json;
pub mod palette;
pub mod perf;
pub mod process_rows;
pub mod rack_model;
pub mod refresh;
#[cfg(any(test, feature = "test-data"))]
pub mod test_data;

//! Headless GUI check for agents. It runs a script on the fixture Monitor,
//! writes the element tree and PNG for each tree and png step, and fails when
//! a step fails. It does nothing unless GTOP_GUI_CHECK_SCRIPT and
//! GTOP_GUI_CHECK_OUT are both set.
//!
//! GTOP_GUI_CHECK_SCRIPT=<file.json> GTOP_GUI_CHECK_OUT=<dir> cargo test -p gtop gui_check -- --nocapture

use super::screenshots::snapshot;
use super::*;

use std::path::Path;
use std::process::ExitCode;

use rust_gui_testing_core::run::Pictures;
use rust_gui_testing_core::Script;
use rust_gui_testing_gpui::GpuiDriver;

struct ClockGuard;

impl Drop for ClockGuard {
    fn drop(&mut self) {
        FIXED_CLOCK.with(|v| v.set(false));
    }
}

#[test]
fn gui_check() {
    let (Ok(script_path), Ok(out)) = (
        std::env::var("GTOP_GUI_CHECK_SCRIPT"),
        std::env::var("GTOP_GUI_CHECK_OUT"),
    ) else {
        return;
    };
    let text = std::fs::read_to_string(&script_path).expect("GTOP_GUI_CHECK_SCRIPT is readable");
    let script = Script::parse(&text).expect("the script parses");
    let (width, height) = script.size.unwrap_or((1480, 960));

    let _clock = ClockGuard;
    FIXED_CLOCK.with(|v| v.set(true));
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(gpui_apple::AppleTextSystem::new()),
        Arc::new(gpui_kit_assets::Assets),
        gpui_platform::current_headless_renderer,
    );
    cx.update(|cx| {
        gpui_component::init(cx);
        theme::init(cx);
    });
    for bytes in [
        include_bytes!("../assets/fonts/DotoDisplay.ttf").as_slice(),
        include_bytes!("../assets/fonts/ArchivoDisplay.ttf").as_slice(),
        include_bytes!("../assets/fonts/JetBrainsMono.ttf").as_slice(),
        include_bytes!("../assets/fonts/ArchivoLabels.ttf").as_slice(),
        include_bytes!("../assets/fonts/Silkscreen.ttf").as_slice(),
    ] {
        cx.text_system()
            .add_fonts(vec![std::borrow::Cow::Borrowed(bytes)])
            .expect("the bundled fonts load");
    }
    let handle = cx
        .open_window(size(px(width as f32), px(height as f32)), |window, cx| {
            let entity = cx.new(|cx| fixture_from_snapshot(snapshot(), window, cx));
            cx.new(|cx| Root::new(entity, window, cx))
        })
        .expect("headless Metal window");
    let mut driver = GpuiDriver::from_context(cx, handle.into()).expect("the first frame draws");
    let code = rust_gui_testing_core::run(&mut driver, &script, Path::new(&out), Pictures::Write);
    assert_eq!(
        code,
        ExitCode::SUCCESS,
        "a step failed; read {out}/report.jsonl"
    );
}

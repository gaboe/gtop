//! While a kill question is answered, every batch of the frame shows either the question or
//! the key strip. The batches are watched between the steps of the test, so a batch that
//! the app mounts inside one key press is seen only where the press leaves the screen.

mod common;

use std::{cell::RefCell, time::Duration};

use gtop_nsh::{AppConfig, Source, refresh::DEFAULT_INTERVAL};
use nsh_core::{Size, prelude::*};
use nsh_testing::Headless;

const QUESTION: &str = "id:kill-confirmation";
const STRIP: &str = "id:keys";

/// Lets the app run for `time`, and notes the number of each batch that shows neither.
fn watch(app: &mut Headless, gaps: &RefCell<Vec<usize>>, time: Duration) {
    let batches = RefCell::new(0usize);
    let _ = app.wait_until("no batch", time, |screen| {
        *batches.borrow_mut() += 1;
        let shown =
            screen.matches(STRIP).unwrap_or(false) || screen.matches(QUESTION).unwrap_or(false);
        if !shown {
            gaps.borrow_mut().push(*batches.borrow());
        }
        false
    });
}

#[test]
fn no_batch_of_the_kill_question_leaves_the_frame_without_the_question_and_the_strip() {
    let home = tempfile::tempdir().unwrap();
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: gtop_model::test_data::snapshot,
        },
        support_dir: home.path().join("gtop-nsh"),
        interval: DEFAULT_INTERVAL,
        probe: Default::default(),
    };
    let app = common::app_with(config, |_| None);
    let engine = common::engine(app, Size::new(px(1480.0), px(930.0)));
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    app.wait(Duration::from_millis(500)).unwrap();
    let gaps = RefCell::new(Vec::new());
    watch(&mut app, &gaps, Duration::from_millis(300));

    app.press_key("x").unwrap();
    assert!(
        app.screen().matches(QUESTION).unwrap(),
        "the key x does not open the kill question"
    );
    watch(&mut app, &gaps, Duration::from_millis(300));

    app.press_key("n").unwrap();
    assert!(
        !app.screen().matches(QUESTION).unwrap(),
        "the key n does not keep the process"
    );
    watch(&mut app, &gaps, Duration::from_millis(300));

    assert!(
        gaps.borrow().is_empty(),
        "batches with neither the question nor the strip: {:?}",
        gaps.borrow()
    );
}

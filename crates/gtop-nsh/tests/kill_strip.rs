//! While a kill question is answered, every batch of the frame shows either the question or
//! the key strip. The batches that come after the key that opens the question and after the
//! key that answers it are applied one at a time and each one is checked, once for Keep and
//! once for Kill. A batch that one key press makes is applied by the press itself (`press_key`
//! settles the frame), so the test sees only the batches after it.

mod common;

use std::{
    path::Path,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use gtop_nsh::{
    AppConfig, Source,
    details::{fixture_kills, fixture_reset},
    refresh::DEFAULT_INTERVAL,
};
use nsh_core::{Size, prelude::*};
use nsh_testing::Headless;

static ONE_APP: Mutex<()> = Mutex::new(());

const QUESTION: &str = "id:kill-confirmation";
const STRIP: &str = "id:keys";

/// Puts the fixture back as it was when the test ends.
struct Fixture;

impl Drop for Fixture {
    fn drop(&mut self) {
        fixture_reset();
    }
}

fn launch(support: &Path) -> (Headless, MutexGuard<'static, ()>) {
    let guard = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    let config = AppConfig {
        source: Source::Fixture {
            snapshot: gtop_model::test_data::snapshot,
        },
        support_dir: support.to_path_buf(),
        interval: DEFAULT_INTERVAL,
        probe: Default::default(),
    };
    let app = common::app_with(config, |_| None);
    let engine = common::engine(app, Size::new(px(1480.0), px(930.0)));
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    (app, guard)
}

/// Applies each batch that comes within `time` and returns the number of each batch that
/// shows neither the question nor the strip.
fn step_batches(app: &mut Headless, time: Duration) -> Vec<usize> {
    let end = Instant::now() + time;
    let mut gaps = Vec::new();
    let mut number = 0;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() || app.next_batch(left).is_none() {
            return gaps;
        }
        number += 1;
        let screen = app.screen();
        let shown =
            screen.matches(STRIP).unwrap_or(false) || screen.matches(QUESTION).unwrap_or(false);
        if !shown {
            gaps.push(number);
        }
    }
}

/// Opens the kill question with x, answers it with `answer`, and checks the batches after
/// each key. The kill goes to the fixture control, which records it and signals nothing.
fn kill_question(answer: &str, killed: bool) {
    let home = tempfile::tempdir().unwrap();
    let (mut app, _guard) = launch(&home.path().join("gtop-nsh"));
    let _fixture = Fixture;
    fixture_reset();
    app.wait(Duration::from_millis(500)).unwrap();
    assert!(
        step_batches(&mut app, Duration::from_millis(300)).is_empty(),
        "batches before the question with neither it nor the strip"
    );

    app.press_key("x").unwrap();
    assert!(
        app.screen().matches(QUESTION).unwrap(),
        "the key x does not open the kill question"
    );
    let opened = step_batches(&mut app, Duration::from_millis(300));
    assert!(
        opened.is_empty(),
        "batches after x with neither the question nor the strip: {opened:?}"
    );

    app.press_key(answer).unwrap();
    assert!(
        !app.screen().matches(QUESTION).unwrap(),
        "the key {answer} does not answer the kill question"
    );
    let answered = step_batches(&mut app, Duration::from_millis(300));
    assert!(
        answered.is_empty(),
        "batches after {answer} with neither the question nor the strip: {answered:?}"
    );
    assert_eq!(
        !fixture_kills().lock().unwrap().is_empty(),
        killed,
        "the kill of the fixture after {answer}"
    );
}

#[test]
fn no_batch_of_the_kill_question_leaves_the_frame_without_the_question_and_the_strip_on_keep() {
    kill_question("n", false);
}

#[test]
fn no_batch_of_the_kill_question_leaves_the_frame_without_the_question_and_the_strip_on_kill() {
    kill_question("y", true);
}

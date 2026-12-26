//! Processes end while their rows are out of view. Such a row must go without
//! unwinding: NSH ends a computation whose row is gone by an unwind that nothing
//! reports. The release build of 2026-12-23 aborted on it, about once in 40 minutes.
//! With the code of that day this test counts 8 unwinds. It counts every unwind of
//! the binary, so the binary holds this one test only.
#![cfg(target_os = "macos")]

use std::{
    ffi::c_void,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use gtop_core::Snapshot;
use gtop_model::test_data;
use gtop_nsh::{AppConfig, AppModel, Source, processes};
use nsh_core::{Size, prelude::*};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

const PROCESSES: u32 = 200;
const TICKS: u32 = 60;

static UNWINDS: AtomicU64 = AtomicU64::new(0);
static SAMPLES: AtomicU32 = AtomicU32::new(0);
static SUPPORT: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);

type Raise = unsafe extern "C-unwind" fn(*mut c_void) -> i32;

/// Stands in front of the function of the system that starts an unwind, and counts.
#[unsafe(no_mangle)]
unsafe extern "C-unwind" fn _Unwind_RaiseException(exception: *mut c_void) -> i32 {
    static NEXT: OnceLock<Raise> = OnceLock::new();
    UNWINDS.fetch_add(1, Ordering::SeqCst);
    let next = NEXT.get_or_init(|| {
        // SAFETY: the name is a C string, and RTLD_NEXT asks for the definition after
        // this binary, the one of libunwind.
        let next = unsafe { libc::dlsym(libc::RTLD_NEXT, c"_Unwind_RaiseException".as_ptr()) };
        assert!(!next.is_null());
        // SAFETY: libunwind declares the function with this signature.
        unsafe { std::mem::transmute::<*mut c_void, Raise>(next) }
    });
    // SAFETY: the caller's exception goes on unchanged.
    unsafe { next(exception) }
}

/// A sample in which every third process is gone, others at each tick, and the
/// CPU order changes.
fn snapshot_at(tick: u32) -> Snapshot {
    let mut snapshot = test_data::snapshot();
    *Arc::make_mut(&mut snapshot.processes) = (1..=PROCESSES)
        .filter(|pid| tick == 0 || !(pid + tick).is_multiple_of(3))
        .map(|pid| {
            let cpu = ((pid * 37 + tick * 11) % 97) as f32 + pid as f32 / 1000.0;
            test_data::process(pid, &format!("proc{pid:03}"), cpu)
        })
        .collect();
    snapshot
}

#[component]
fn Table() -> impl IntoElement {
    let support = SUPPORT.lock().unwrap().clone().expect("a support folder");
    let (model, _wake, _settings) = AppModel::new(&AppConfig {
        source: Source::Fixture {
            snapshot: || snapshot_at(0),
        },
        support_dir: support,
        interval: Duration::from_secs(60),
        probe: Default::default(),
    });
    model.snapshot.set(Some(Arc::new(snapshot_at(0))));
    spawn(async move {
        for tick in 1..=TICKS {
            timer(Duration::from_millis(50)).await;
            model.snapshot.set(Some(Arc::new(snapshot_at(tick))));
            SAMPLES.store(tick, Ordering::SeqCst);
        }
    });
    view()
        .w(px(1100.0))
        .h(px(700.0))
        .flex_col()
        .child(processes::processes(&model))
}

#[test]
fn a_row_out_of_view_goes_without_an_unwind_when_its_process_ends() {
    let _ = std::panic::catch_unwind(|| std::panic::resume_unwind(Box::new(())));
    assert_eq!(UNWINDS.swap(0, Ordering::SeqCst), 1, "unwinds are counted");

    let home = tempfile::tempdir().unwrap();
    *SUPPORT.lock().unwrap() = Some(home.path().join("gtop-nsh"));
    let engine = EngineConfig {
        viewport: Size::new(px(1100.0), px(700.0)),
        ..EngineConfig::new(windowed_root::<Table>())
    };
    let mut app = Headless::start(engine).unwrap();
    app.first_render().unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while SAMPLES.load(Ordering::SeqCst) < TICKS {
        assert!(Instant::now() < deadline, "the last sample never came");
        app.wait(Duration::from_millis(50)).unwrap();
    }
    app.wait(Duration::from_millis(250)).unwrap();
    assert_eq!(
        UNWINDS.load(Ordering::SeqCst),
        0,
        "unwinds in {TICKS} samples"
    );
}

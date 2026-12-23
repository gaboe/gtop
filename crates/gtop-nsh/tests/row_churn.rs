//! How much of the process table a refresh tick rewrites: the table alone on the
//! headless engine, fed a sample stream whose CPU order changes on every tick (as
//! real CPU sorting does), counting what the engine mounts after each tick.
//!
//! `cargo test -p gtop-nsh --test row_churn -- --ignored --nocapture`
//! prints one line per tick for two streams: `all-change` (every CPU value
//! moves every tick) and `mostly-idle` (a tenth of the processes work, a fifth
//! flicker, the rest sit at 0, as on a real machine). `text_changed` is the
//! number of text views whose content differs from what they showed before,
//! `text_sets` the texts the engine sent to the platform, `canvas` the CPU
//! meters redrawn, `view_style` the views that got a new style.

use gtop_model::palette::{CpuScale, MemoryMetric};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use gtop_core::Snapshot;
use gtop_model::{
    model::{ProcessColumn, Search, process_order},
    process_rows::TOP_ROWS,
    test_data,
};
use gtop_nsh::{AppConfig, AppModel, Source, processes};
use nsh_core::{MountItem, NodeId, Size, prelude::*};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

const PROCESSES: u32 = 200;
const TICKS: u32 = 8;

/// The samples the table has been given.
static SAMPLES: AtomicU32 = AtomicU32::new(0);
static TEXT_SETS: AtomicU64 = AtomicU64::new(0);
static TEXT_CHANGED: AtomicU64 = AtomicU64::new(0);
static CANVASES: AtomicU64 = AtomicU64::new(0);
static STYLES: AtomicU64 = AtomicU64::new(0);
static CREATES: AtomicU64 = AtomicU64::new(0);
static DELETES: AtomicU64 = AtomicU64::new(0);
static ONE_APP: Mutex<()> = Mutex::new(());
static SUPPORT: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);

/// Which stream the next mount is fed: 0 all-change, 1 mostly-idle.
static STREAM: AtomicU32 = AtomicU32::new(0);
const STREAMS: [&str; 2] = ["all-change", "mostly-idle"];

/// The CPU of a process at a tick. Both streams change the order of the rows on
/// every tick.
fn cpu(pid: u32, tick: u32) -> f32 {
    if STREAM.load(Ordering::SeqCst) == 0 {
        return ((pid * 37 + tick * 11) % 97) as f32 + pid as f32 / 1000.0;
    }
    match pid % 10 {
        0 => 5.0 + ((pid * 37 + tick * 53) % 90) as f32,
        1 | 2 => 0.1 * ((pid + tick) % 3 + 1) as f32,
        _ => 0.0,
    }
}

fn snapshot_at(tick: u32) -> Snapshot {
    let mut snapshot = test_data::snapshot();
    *Arc::make_mut(&mut snapshot.processes) = (1..=PROCESSES)
        .map(|pid| test_data::process(pid, &format!("proc{pid:03}"), cpu(pid, tick)))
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
            timer(Duration::from_millis(600)).await;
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

/// How many processes entered the first [`TOP_ROWS`] rows at `tick`: each one
/// and each one it pushed out changes tier, so its cells get another size.
fn entered_top(tick: u32) -> usize {
    let top = |tick| {
        let snapshot = snapshot_at(tick);
        process_order(
            &snapshot.processes,
            &Search::default(),
            ProcessColumn::Cpu,
            true,
            MemoryMetric::Resident,
        )
        .into_iter()
        .take(TOP_ROWS)
        .map(|i| snapshot.processes[i].pid)
        .collect::<Vec<_>>()
    };
    let before = top(tick - 1);
    top(tick).iter().filter(|pid| !before.contains(pid)).count()
}

fn counters() -> [u64; 6] {
    [
        &TEXT_SETS,
        &TEXT_CHANGED,
        &CANVASES,
        &STYLES,
        &CREATES,
        &DELETES,
    ]
    .map(|count| count.load(Ordering::Relaxed))
}

#[test]
#[ignore = "a measure: prints the views a refresh tick rewrites"]
fn a_tick_rewrites_only_the_cells_whose_value_changed() {
    for stream in 0..STREAMS.len() as u32 {
        measure(stream, TICKS);
    }
}

/// With most processes idle, a re-sort moves the rows with their processes: the
/// texts that change are the few active ones and the rows that come into view
/// (282 a tick when a row follows its position, 107 when it follows its process, 46 when
/// the rows out of view sleep too).
#[test]
fn a_resort_leaves_the_texts_of_the_rows_that_only_moved() {
    let [_, changed, ..] = measure(1, 3);
    assert!(changed < 3 * 80, "{changed} texts changed in 3 ticks");
}

/// The rows out of view sleep through the samples. A scroll that brings them in
/// view must show what their processes are at the newest sample.
#[test]
fn a_scroll_shows_the_newest_sample_in_the_rows_it_brings_in() {
    let _one = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    STREAM.store(0, Ordering::SeqCst);
    SAMPLES.store(0, Ordering::SeqCst);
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

    let snapshot = snapshot_at(TICKS);
    let order = process_order(
        &snapshot.processes,
        &Search::default(),
        ProcessColumn::Cpu,
        true,
        MemoryMetric::Resident,
    );
    let mut offset = 0.0;
    // Down by less than a viewport, by more than one, and back up.
    for by in [0.0, 400.0, 1500.0, -700.0] {
        offset += by;
        if by != 0.0 {
            app.scroll("id:process-rows", px(by)).unwrap();
            app.wait(Duration::from_millis(200)).unwrap();
        }
        let screen = app.screen();
        let list = screen.layout("id:process-rows").unwrap().unwrap().bounds;
        let (top, bottom) = (offset, offset + list.size.height.0);
        let mut y = 0.0;
        let mut checked = 0;
        for (row, &index) in order.iter().enumerate() {
            let height = processes::row_height(row);
            if y >= top && y + height <= bottom {
                let process = &snapshot.processes[index];
                let label = processes::RowData::new(
                    row,
                    process,
                    snapshot.stats.cpu_usage.len(),
                    CpuScale::default(),
                    MemoryMetric::Resident,
                    None,
                )
                .label;
                let found = screen
                    .layout(&format!("label:{label}"))
                    .unwrap()
                    .unwrap_or_else(|| panic!("offset {offset}: row {row} does not show {label}"));
                assert_eq!(
                    found.bounds.origin.y.0 - list.origin.y.0,
                    y - offset,
                    "offset {offset}: row {row}, {label}"
                );
                checked += 1;
            }
            y += height;
        }
        assert!(checked > 20, "offset {offset}: {checked} rows in view");
    }
}

/// Runs `ticks` samples of `stream` and returns the sum of [`counters`] over them.
fn measure(stream: u32, ticks: u32) -> [u64; 6] {
    let _one = ONE_APP.lock().unwrap_or_else(|e| e.into_inner());
    STREAM.store(stream, Ordering::SeqCst);
    SAMPLES.store(0, Ordering::SeqCst);
    println!("stream {}", STREAMS[stream as usize]);
    let home = tempfile::tempdir().unwrap();
    *SUPPORT.lock().unwrap() = Some(home.path().join("gtop-nsh"));
    let engine = EngineConfig {
        viewport: Size::new(px(1100.0), px(700.0)),
        ..EngineConfig::new(windowed_root::<Table>())
    };
    let mut app = Headless::start(engine).unwrap();
    let shown: Mutex<HashMap<NodeId, String>> = Mutex::new(HashMap::new());
    app.observe(move |_, batch| {
        let mut shown = shown.lock().unwrap();
        for item in &batch.items {
            match item {
                MountItem::Text { id, text, .. } => {
                    TEXT_SETS.fetch_add(1, Ordering::Relaxed);
                    if shown.insert(*id, text.text.clone()).as_deref() != Some(text.text.as_str()) {
                        TEXT_CHANGED.fetch_add(1, Ordering::Relaxed);
                    }
                }
                MountItem::Canvas { .. } => {
                    CANVASES.fetch_add(1, Ordering::Relaxed);
                }
                MountItem::ViewStyle { .. } => {
                    STYLES.fetch_add(1, Ordering::Relaxed);
                }
                MountItem::Create { .. } => {
                    CREATES.fetch_add(1, Ordering::Relaxed);
                }
                MountItem::Delete { id } => {
                    shown.remove(id);
                    DELETES.fetch_add(1, Ordering::Relaxed);
                }
                _ => {}
            }
        }
    });
    app.first_render().unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    let mut totals = [0u64; 6];
    for tick in 1..=ticks {
        let before = counters();
        let deadline = Instant::now() + Duration::from_secs(30);
        while SAMPLES.load(Ordering::SeqCst) < tick {
            assert!(Instant::now() < deadline, "sample {tick} never came");
            app.wait(Duration::from_millis(50)).unwrap();
        }
        app.wait(Duration::from_millis(250)).unwrap();
        let after = counters();
        let [sets, changed, canvas, styles, creates, deletes] =
            std::array::from_fn(|i| after[i] - before[i]);
        println!(
            "tick {tick}: text_changed={changed} text_sets={sets} canvas={canvas} view_style={styles} creates={creates} deletes={deletes} entered_top10={}",
            entered_top(tick)
        );
        for (total, n) in totals
            .iter_mut()
            .zip([sets, changed, canvas, styles, creates, deletes])
        {
            *total += n;
        }
    }
    let mean = |i: usize| totals[i] as f64 / ticks as f64;
    println!(
        "mean per tick: text_changed={:.1} text_sets={:.1} canvas={:.1} view_style={:.1} creates={:.1} deletes={:.1}",
        mean(1),
        mean(0),
        mean(2),
        mean(3),
        mean(4),
        mean(5),
    );
    [
        totals[0], totals[1], totals[2], totals[3], totals[4], totals[5],
    ]
}

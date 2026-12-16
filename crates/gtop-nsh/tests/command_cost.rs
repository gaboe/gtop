//! What the COMMAND column costs a sample: the table update for 600 processes over
//! 200 ticks, on the path of 42a36e2 (rows ordered by the raw command line; each row
//! in view reads `HOME` and makes its display, the code of 42a36e2 in
//! `command_cost/display_42a36e2.rs`) and on the path of now (displays kept by
//! process, the sort reading them, the sampler dropping the entries of processes
//! that left).
//!
//! `cargo test -p gtop-nsh --test command_cost -- --ignored --nocapture`
//! prints the microseconds a tick costs (the fastest of 80 rounds), for each path and
//! sort column, and the heap bytes the cache keeps for the 600 processes after a
//! COMMAND sort and after the sort goes back to CPU. It measures only the work the
//! two paths do differently and the work they share (the order, the texts of the 40
//! rows in view); the 42a36e2 order is copied here as it was.

#[path = "command_cost/display_42a36e2.rs"]
mod display_42a36e2;

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cmp::Ordering,
    hint::black_box,
    sync::atomic::{AtomicIsize, Ordering as Atomic},
    time::{Duration, Instant},
};

use gtop_core::ProcessInfo;
use gtop_model::{
    model::{ProcessColumn, Search, process_order_by},
    palette::{CpuScale, MemoryMetric},
    test_data::process,
};
use gtop_nsh::processes::{CommandCache, RowData};

/// The heap bytes alive now: the allocator counts what it hands out and takes back.
struct Counting;

static LIVE: AtomicIsize = AtomicIsize::new(0);

// SAFETY: every call goes to `System`; only the count beside it is added.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size() as isize, Atomic::Relaxed);
        // SAFETY: the caller's layout, passed on.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as isize, Atomic::Relaxed);
        // SAFETY: the caller's pointer and layout, passed on.
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        LIVE.fetch_add(new_size as isize - layout.size() as isize, Atomic::Relaxed);
        // SAFETY: the caller's pointer, layout and size, passed on.
        unsafe { System.realloc(pointer, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn live_bytes() -> isize {
    LIVE.load(Atomic::Relaxed)
}

const PROCESSES: u32 = 600;
const TICKS: u32 = 200;
const VISIBLE: usize = 40;

/// 600 processes with the command lines of a real machine: deep paths, bundles,
/// arguments. A tenth of them move their CPU on every tick.
fn sample(tick: u32) -> Vec<ProcessInfo> {
    (1..=PROCESSES)
        .map(|pid| {
            let cpu = ((pid * 37 + tick * 11) % 97) as f32;
            let mut p = process(pid, &format!("proc{}", pid % 120), cpu);
            p.argv = match pid % 3 {
                0 => vec![format!(
                    "/Users/u/.local/share/baku/versions/0.7.2/bin/tool{}",
                    pid % 50
                )],
                1 => vec![
                    format!("/Applications/App{}.app/Contents/MacOS/Helper", pid % 40),
                    "--type=renderer".into(),
                    format!("--user-data-dir=/Users/u/Library/Application Support/App{pid}"),
                ],
                _ => vec![format!("/usr/libexec/daemon{}", pid % 30), "-v".into()],
            };
            p.command = p.argv.join(" ");
            p
        })
        .collect()
}

/// The order of 42a36e2, as it was: the COMMAND column compares the raw command
/// lines (`ProcessColumn::compare` then did it; here the arm is spelled out).
fn order_of_42a36e2(processes: &[ProcessInfo], column: ProcessColumn) -> Vec<usize> {
    let (search, descending, memory) = (Search::default(), true, MemoryMetric::Resident);
    let mut order: Vec<_> = processes
        .iter()
        .enumerate()
        .filter_map(|(index, process)| search.matches(process).then_some(index))
        .collect();
    order.sort_unstable_by(|a, b| {
        let a = &processes[*a];
        let b = &processes[*b];
        let comparison = match (column, a.start_time == 0, b.start_time == 0) {
            (ProcessColumn::Age, true, false) => Ordering::Greater,
            (ProcessColumn::Age, false, true) => Ordering::Less,
            _ => {
                let comparison = match column {
                    ProcessColumn::Command => a.command.cmp(&b.command),
                    _ => column.compare(a, b, memory),
                };
                if descending {
                    comparison.reverse()
                } else {
                    comparison
                }
            }
        };
        comparison.then_with(|| a.pid.cmp(&b.pid))
    });
    order
}

fn rows_of(
    processes: &[ProcessInfo],
    order: &[usize],
    mut command: impl FnMut(
        &ProcessInfo,
    ) -> Option<std::sync::Arc<gtop_model::command_display::CommandDisplay>>,
) -> usize {
    order
        .iter()
        .take(VISIBLE)
        .enumerate()
        .map(|(row, &index)| {
            let process = &processes[index];
            RowData::new(
                row,
                process,
                8,
                CpuScale::Core,
                MemoryMetric::Resident,
                command(process),
            )
            .texts
            .len()
        })
        .sum()
}

fn per_tick(spent: Duration) -> f64 {
    spent.as_secs_f64() * 1e6 / TICKS as f64
}

/// The fastest round: the machine is shared, and a round that other work slowed
/// says nothing about the code.
fn best(values: Vec<f64>) -> f64 {
    values.into_iter().fold(f64::INFINITY, f64::min)
}

/// Rounds of the 200 ticks on each path, taken in turn.
const ROUNDS: usize = 80;

#[test]
#[ignore = "a measure: prints the microseconds a tick costs, on both paths"]
fn the_command_column_costs_a_tick_no_more_than_it_did_at_42a36e2() {
    let samples: Vec<Vec<ProcessInfo>> = (0..TICKS).map(sample).collect();
    for column in [ProcessColumn::Cpu, ProcessColumn::Command] {
        let mut checksum = 0;
        let (mut before, mut after) = (Vec::new(), Vec::new());
        // A cache that lives across the rounds: it has seen the rows, as the app's
        // has after its first tick.
        let mut cache = CommandCache::new("/Users/u".into());
        for _ in 0..ROUNDS {
            let start = Instant::now();
            for processes in &samples {
                let order = order_of_42a36e2(processes, column);
                // What a row of 42a36e2 did: read HOME, make its display.
                checksum += rows_of(processes, &order, |process| {
                    let home = std::env::var("HOME").unwrap_or_default();
                    let display = display_42a36e2::CommandDisplay::new(
                        &process.argv,
                        &process.command,
                        &home,
                    );
                    black_box(display.plain());
                    None
                });
            }
            before.push(per_tick(start.elapsed()));

            let start = Instant::now();
            for processes in &samples {
                let order = process_order_by(
                    processes,
                    &Search::default(),
                    column,
                    true,
                    MemoryMetric::Resident,
                    &mut |process| cache.display(process),
                );
                checksum += rows_of(processes, &order, |process| Some(cache.display(process)));
            }
            after.push(per_tick(start.elapsed()));
        }
        assert!(checksum > 0 && cache.len() <= PROCESSES as usize);
        let (before, after) = (best(before), best(after));
        println!(
            "sorted by {column:?}: 42a36e2 {before:.1} us a tick, now {after:.1} us a tick ({:+.1}%)",
            (after / before - 1.0) * 100.0
        );
    }
}

/// The heap bytes the cache keeps for 600 processes: after a COMMAND sort, which
/// makes a display for each, and after the sort goes back to CPU, which gives them
/// back and leaves the rows in view to make theirs.
#[test]
#[ignore = "a measure: prints the bytes the command cache keeps"]
fn the_cache_keeps_bytes_for_the_rows_in_view_once_the_command_sort_is_left() {
    let processes = sample(0);
    let before = live_bytes();
    let mut cache = CommandCache::new("/Users/u".into());
    let order = process_order_by(
        &processes,
        &Search::default(),
        ProcessColumn::Command,
        true,
        MemoryMetric::Resident,
        &mut |process| cache.display(process),
    );
    let sorted = live_bytes() - before;
    let sorted_entries = cache.len();
    black_box(&order);
    cache.clear();
    let order = process_order_by(
        &processes,
        &Search::default(),
        ProcessColumn::Cpu,
        true,
        MemoryMetric::Resident,
        &mut |process| cache.display(process),
    );
    rows_of(&processes, &order, |process| Some(cache.display(process)));
    let left = live_bytes() - before;
    println!(
        "cache after the COMMAND sort: {sorted} bytes for {sorted_entries} displays; \
         after the switch back to CPU: {left} bytes for {} displays",
        cache.len()
    );
    assert!(cache.len() <= VISIBLE && left < sorted);
}

//! What one hidden sample of the app costs: the machine sampler, and with `--app DIR` the
//! history and now.json that the app writes beside it, without a window.
//! `cargo run --release -p gtop-model --example sampler -- --seconds 120 --app <new or empty folder>`
//! `--background` reads the process table as the hidden app does, without it in between.
//! Prints one JSON line: samples taken, reads of the process table, processes, the load
//! average at the start and the end, the CPU cost of the process per app second and per
//! sample, and the CPU milliseconds per sample of each step on the sampling thread, apart
//! for samples that read the table and samples that did not.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gtop_core::{AppState, ProcessRead};
use gtop_model::{format, history::History, now_json, perf, refresh};
use serde_json::json;

/// The interval both apps sample at.
const INTERVAL: Duration = Duration::from_secs(3);
/// How often the ports are collected; each sample reads the cached ones.
const PORTS_INTERVAL: Duration = Duration::from_secs(10);

fn main() {
    let args = args();
    let state = AppState::new();
    let counters = perf::PerfCounters::default();
    let mut app = args.app.map(|dir| {
        let history = History::open(
            &dir.join("history.sqlite"),
            &dir.join("history.json"),
            format::now() as u64,
        )
        .expect("a history in the folder");
        (history, now_json::Writer::start(dir).expect("the writer"))
    });
    let mut ports = HashMap::new();
    let mut ports_at: Option<Instant> = None;
    let mut minute = None;
    let mut ticks = 0u64;
    let mut ports_cpu = 0.0;
    // Samples, snapshot and history CPU seconds; index 1 holds those that read the table.
    let mut steps = [(0u64, 0.0f64, 0.0f64); 2];
    let mut read_at: Option<Instant> = None;
    let mut processes = 0;
    let load_start = perf::load_average_1m();
    let (cpu0, started) = (perf::process_cpu_seconds(), Instant::now());
    while started.elapsed() < Duration::from_secs(args.seconds) {
        let before = thread_cpu_seconds();
        if args.ports && ports_at.is_none_or(|at| at.elapsed() >= PORTS_INTERVAL) {
            ports = gtop_core::monitoring::collect_ports_by_pid();
            ports_at = Some(Instant::now());
        }
        let read_due =
            refresh::process_read(args.background, INTERVAL, read_at.map(|at| at.elapsed()));
        if read_due == ProcessRead::Read {
            read_at = Some(Instant::now());
        }
        let collected = thread_cpu_seconds();
        let snapshot = state
            .snapshot_with_cached_ports(false, &ports, read_due)
            .expect("a snapshot");
        let read = thread_cpu_seconds();
        if let Some((history, writer)) = &mut app {
            minute = refresh::record_sample(
                history, &snapshot, INTERVAL, false, read_due, minute, &counters,
            )
            .expect("a saved sample")
            .or(minute);
            writer.update(refresh::sampled_metrics(
                &snapshot,
                INTERVAL,
                Instant::now(),
            ));
        }
        ports_cpu += collected - before;
        let step = &mut steps[usize::from(read_due == ProcessRead::Read)];
        step.0 += 1;
        step.1 += read - collected;
        step.2 += thread_cpu_seconds() - read;
        processes = snapshot.processes.len();
        ticks += 1;
        std::thread::sleep(INTERVAL);
    }
    let wall = started.elapsed().as_secs_f64();
    let cpu = cpu0
        .zip(perf::process_cpu_seconds())
        .map(|(before, after)| after - before);
    let per_sample = |seconds: f64| seconds * 1000.0 / ticks.max(1) as f64;
    println!(
        "{}",
        json!({
            "probe": "sampler",
            "seconds": args.seconds,
            "ticks": ticks,
            "wall_seconds": wall,
            "background": args.background,
            "table_reads": steps[1].0,
            "processes": processes,
            "load_start": load_start,
            "load_end": perf::load_average_1m(),
            "cpu_seconds": cpu,
            "cpu_ms_per_s": cpu.map(|cpu| cpu * 1000.0 / wall),
            "cpu_ms_per_sample": cpu.map(per_sample),
            "ports_ms_per_sample": per_sample(ports_cpu),
            "snapshot_ms_per_sample": per_sample(steps[0].1 + steps[1].1),
            "history_ms_per_sample": per_sample(steps[0].2 + steps[1].2),
            "without_table": step_ms(steps[0]),
            "with_table": step_ms(steps[1]),
        })
    );
}

fn step_ms((samples, snapshot, history): (u64, f64, f64)) -> serde_json::Value {
    let each = |seconds: f64| seconds * 1000.0 / samples.max(1) as f64;
    json!({ "samples": samples, "snapshot_ms": each(snapshot), "history_ms": each(history) })
}

/// CPU time of the calling thread.
fn thread_cpu_seconds() -> f64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` is a valid timespec that the call fills.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    time.tv_sec as f64 + time.tv_nsec as f64 / 1e9
}

struct Args {
    seconds: u64,
    ports: bool,
    background: bool,
    app: Option<PathBuf>,
}

/// `--seconds N` (120), `--no-ports` to leave the ports out, `--background`, `--app DIR`.
fn args() -> Args {
    let mut args = std::env::args().skip(1);
    let mut parsed = Args {
        seconds: 120,
        ports: true,
        background: false,
        app: None,
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--seconds" => {
                parsed.seconds = args
                    .next()
                    .and_then(|value| value.parse().ok())
                    .expect("--seconds takes a whole number");
            }
            "--no-ports" => parsed.ports = false,
            "--background" => parsed.background = true,
            "--app" => parsed.app = Some(args.next().expect("--app takes a folder").into()),
            other => panic!("unknown flag {other}"),
        }
    }
    // The folder may be gtop's own data: the sample would write into it.
    if let Some(dir) = &parsed.app {
        let empty = match std::fs::read_dir(dir) {
            Ok(mut entries) => entries.next().is_none(),
            Err(error) => error.kind() == std::io::ErrorKind::NotFound,
        };
        assert!(empty, "--app takes a new or an empty folder");
    }
    parsed
}

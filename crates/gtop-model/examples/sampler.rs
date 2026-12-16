//! P1 of the NSH comparison: the machine sampler alone, with no history, no now.json and no UI.
//! `cargo run --release -p gtop-model --example sampler -- --seconds 120`
//! Prints one JSON line: samples taken, and the CPU cost of the sampler per app second.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gtop_core::AppState;
use serde_json::json;

/// The interval both apps sample at.
const INTERVAL: Duration = Duration::from_secs(3);
/// How often the ports are collected; each sample reads the cached ones.
const PORTS_INTERVAL: Duration = Duration::from_secs(10);

fn main() {
    let seconds = seconds_arg();
    let state = AppState::new();
    let mut ports = HashMap::new();
    let mut ports_at: Option<Instant> = None;
    let mut ticks = 0u64;
    let (cpu0, started) = (gtop_model::perf::process_cpu_seconds(), Instant::now());
    while started.elapsed() < Duration::from_secs(seconds) {
        if ports_at.is_none_or(|at| at.elapsed() >= PORTS_INTERVAL) {
            ports = gtop_core::monitoring::collect_ports_by_pid();
            ports_at = Some(Instant::now());
        }
        state
            .snapshot_with_cached_ports(false, &ports)
            .map_err(|error| error.to_string())
            .expect("a snapshot");
        ticks += 1;
        std::thread::sleep(INTERVAL);
    }
    let wall = started.elapsed().as_secs_f64();
    let cpu = cpu0
        .zip(gtop_model::perf::process_cpu_seconds())
        .map(|(before, after)| after - before);
    println!(
        "{}",
        json!({
            "probe": "sampler",
            "seconds": seconds,
            "ticks": ticks,
            "wall_seconds": wall,
            "cpu_seconds": cpu,
            "cpu_ms_per_s": cpu.map(|cpu| cpu * 1000.0 / wall),
        })
    );
}

/// The value of `--seconds`, 120 when absent.
fn seconds_arg() -> u64 {
    let mut args = std::env::args().skip(1);
    let mut seconds = 120;
    while let Some(arg) = args.next() {
        assert_eq!(arg, "--seconds", "the only flag is --seconds N");
        seconds = args
            .next()
            .and_then(|value| value.parse().ok())
            .expect("--seconds takes a whole number");
    }
    seconds
}

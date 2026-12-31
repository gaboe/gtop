//! P2 of the NSH comparison: the gtop workload with no UI.
//! `cargo run --release -p gtop-model --example workload -- --seconds 120`
//! Runs the sampler, the history store, now.json and the perf recorder on the
//! apps' 3 s interval, then prints one JSON line. An app's UI cost is its CPU
//! minus this line's CPU. The history and now.json steps are
//! `gtop_model::refresh::{record_sample, sampled_metrics}`, the functions the
//! refresh loop of gtop-nsh calls; the support folder is a temporary one.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gtop_core::AppState;
use gtop_model::history::History;
use gtop_model::refresh::{record_sample, sampled_metrics};
use gtop_model::{format, now_json, perf};
use serde_json::json;

const INTERVAL: Duration = Duration::from_secs(3);
const PORTS_INTERVAL: Duration = Duration::from_secs(10);

fn main() -> Result<(), String> {
    let seconds = seconds_arg();
    let support = tempfile::tempdir().map_err(|error| error.to_string())?;
    let folder = support.path();
    let state = AppState::new();
    let mut history = History::open(
        &folder.join("history.sqlite"),
        &folder.join("history.json"),
        format::now() as u64,
    )
    .map_err(|error| error.to_string())?;
    let writer =
        now_json::Writer::start(folder.to_path_buf()).map_err(|error| error.to_string())?;
    let counters = std::sync::Arc::new(perf::PerfCounters::default());
    counters.set_refresh_interval(INTERVAL.as_secs());
    let mut recorder = perf::PerfRecorder::open(&folder.join("perf.sqlite"), counters.clone())
        .map_err(|error| error.to_string())?;

    let mut ports = HashMap::new();
    let mut ports_at: Option<Instant> = None;
    let mut cached_minute = None;
    let mut ticks = 0u64;
    let (cpu0, started) = (perf::process_cpu_seconds(), Instant::now());
    while started.elapsed() < Duration::from_secs(seconds) {
        if ports_at.is_none_or(|at| at.elapsed() >= PORTS_INTERVAL) {
            ports = gtop_core::monitoring::collect_ports_by_pid();
            ports_at = Some(Instant::now());
        }
        let tick = Instant::now();
        let snapshot = state
            .snapshot_with_cached_ports(false, &ports, gtop_core::ProcessRead::Read)
            .map_err(|error| error.to_string())?;
        counters.add_sampler(tick.elapsed());

        let minute = record_sample(
            &mut history,
            &snapshot,
            INTERVAL,
            false,
            gtop_core::ProcessRead::Read,
            cached_minute,
            &counters,
        )
        .map_err(|error| error.to_string())?;
        cached_minute = minute.or(cached_minute);
        writer.update(sampled_metrics(&snapshot, INTERVAL, tick));
        ticks += 1;
        recorder
            .record_if_due(started.elapsed(), format::now() as u64)
            .map_err(|error| error.to_string())?;
        std::thread::sleep(INTERVAL);
    }

    let wall = started.elapsed().as_secs_f64();
    let cpu = cpu0
        .zip(perf::process_cpu_seconds())
        .map(|(before, after)| after - before);
    println!(
        "{}",
        json!({
            "probe": "workload",
            "seconds": seconds,
            "ticks": ticks,
            "wall_seconds": wall,
            "cpu_seconds": cpu,
            "cpu_ms_per_s": cpu.map(|cpu| cpu * 1000.0 / wall),
        })
    );
    Ok(())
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

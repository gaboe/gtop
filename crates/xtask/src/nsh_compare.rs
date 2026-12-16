//! The windowed comparison of gtop (GPUI) and gtop-nsh (NSH): `cargo xtask nsh-compare`.
//!
//! Every run opens one app window, so only the user runs this, at the desk. The
//! apps alternate in ABBA order with the same settings and a fresh HOME per run.
//! Per run: a 30 s warm-up, a 120 s window that reads proc_pid_rusage at both
//! ends and every 5 s, then a kill and a 10 s cool-down with no app running.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value, json};

use crate::arg_value;

mod system;
pub use system::*;
mod run;
pub use run::*;
mod report;
pub use report::*;
#[cfg(test)]
mod tests;

const WARM_UP: Duration = Duration::from_secs(30);
const WINDOW_S: u64 = 120;
const COOL_DOWN: Duration = Duration::from_secs(10);
const SAMPLE_EVERY: Duration = Duration::from_secs(5);
/// The apps sample every 3 s, so a window holds window / interval ticks, give or take one.
const TICK_INTERVAL_S: u64 = 3;
/// The prefix of the line both apps log under GTOP_PERF once the window has its content size,
/// for example `perf window content=1480x916`.
const CONTENT_PREFIX: &str = "perf window content=";
/// Where an A/B run builds gtop-nsh from each checkout: target/nsh-ab/a and target/nsh-ab/b.
const AB_DIR: &str = "target/nsh-ab";
/// The per-run numbers the summary takes a median and a range of.
const METRICS: [&str; 7] = [
    "cpu_ms_per_s",
    "footprint_mean_mb",
    "footprint_max_mb",
    "wakeups_per_s",
    "instructions_per_s",
    "energy_mj_per_s",
    "ws_cpu_ms_per_s",
];

/// The parsed flags of the task.
pub struct Args {
    /// Pairs of runs, two runs each, in ABBA order.
    pub pairs: u64,
    /// A new folder for the runs and the summary; a timestamped one when absent.
    pub output: Option<PathBuf>,
    /// A folder copied into each run's Application Support folder.
    pub seed_home: Option<PathBuf>,
    /// Puts no window in front: the frontmost pid is not sampled (the E6 run). The on-screen check still runs.
    pub background: bool,
    /// Prints the run plan and exits without building or starting an app.
    pub dry_run: bool,
    /// Skips the release build.
    pub no_build: bool,
    /// Starts one app, waits the warm-up and prints the profiler commands with its pid.
    pub profile: Option<App>,
    /// An NSH checkout whose gtop-nsh runs against the one at --nsh-b, in place of gtop.
    pub nsh_a: Option<PathBuf>,
    /// The second NSH checkout of an A/B run.
    pub nsh_b: Option<PathBuf>,
}

impl Args {
    /// Adds the flags of the task.
    pub fn augment(command: clap::Command) -> clap::Command {
        command
            .arg(
                clap::Arg::new("pairs")
                    .long("pairs")
                    .value_name("PAIRS")
                    .default_value("5")
                    .value_parser(clap::value_parser!(u64).range(1..)),
            )
            .arg(
                clap::Arg::new("output")
                    .long("output")
                    .value_name("DIR")
                    .value_parser(clap::value_parser!(PathBuf)),
            )
            .arg(
                clap::Arg::new("seed-home")
                    .long("seed-home")
                    .value_name("DIR")
                    .value_parser(clap::value_parser!(PathBuf)),
            )
            .arg(
                clap::Arg::new("background")
                    .long("background")
                    .action(clap::ArgAction::SetTrue),
            )
            .arg(
                clap::Arg::new("dry-run")
                    .long("dry-run")
                    .action(clap::ArgAction::SetTrue),
            )
            .arg(
                clap::Arg::new("no-build")
                    .long("no-build")
                    .action(clap::ArgAction::SetTrue),
            )
            .arg(
                clap::Arg::new("profile")
                    .long("profile")
                    .value_name("APP")
                    .value_parser(clap::builder::PossibleValuesParser::new([
                        "gtop", "gtop-nsh",
                    ])),
            )
            .arg(
                clap::Arg::new("nsh-a")
                    .long("nsh-a")
                    .value_name("DIR")
                    .requires("nsh-b")
                    .conflicts_with("profile")
                    .value_parser(clap::value_parser!(PathBuf)),
            )
            .arg(
                clap::Arg::new("nsh-b")
                    .long("nsh-b")
                    .value_name("DIR")
                    .requires("nsh-a")
                    .value_parser(clap::value_parser!(PathBuf)),
            )
    }

    /// Reads the parsed flags back into the struct.
    pub fn from_matches(matches: &clap::ArgMatches) -> Self {
        Self {
            pairs: arg_value(matches, "pairs"),
            output: matches.get_one::<PathBuf>("output").cloned(),
            seed_home: matches.get_one::<PathBuf>("seed-home").cloned(),
            background: matches.get_flag("background"),
            dry_run: matches.get_flag("dry-run"),
            no_build: matches.get_flag("no-build"),
            profile: matches
                .get_one::<String>("profile")
                .map(String::as_str)
                .map(App::from_name),
            nsh_a: matches.get_one::<PathBuf>("nsh-a").cloned(),
            nsh_b: matches.get_one::<PathBuf>("nsh-b").cloned(),
        }
    }
}

/// One of the two apps under test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    /// The GPUI app, the baseline.
    Gpui,
    /// The NSH app.
    Nsh,
    /// gtop-nsh built from the first NSH checkout (`--nsh-a`).
    NshA,
    /// gtop-nsh built from the second NSH checkout (`--nsh-b`).
    NshB,
}

impl App {
    fn name(self) -> &'static str {
        match self {
            Self::Gpui => "gtop",
            Self::Nsh => "gtop-nsh",
            Self::NshA => "nsh-a",
            Self::NshB => "nsh-b",
        }
    }

    fn from_name(name: &str) -> Self {
        if name == "gtop-nsh" {
            Self::Nsh
        } else {
            Self::Gpui
        }
    }

    fn binary(self, root: &Path) -> PathBuf {
        match self {
            Self::NshA => root.join(AB_DIR).join("a").join("gtop-nsh"),
            Self::NshB => root.join(AB_DIR).join("b").join("gtop-nsh"),
            Self::Gpui | Self::Nsh => root.join("target/release").join(self.name()),
        }
    }
}

/// The runs in order: pair 0 is first second, pair 1 is second first, and so on
/// (for five pairs and gtop first: A B B A A B B A A B).
pub fn schedule(pairs: u64, first: App, second: App) -> Vec<App> {
    (0..pairs)
        .flat_map(|pair| {
            if pair % 2 == 0 {
                [first, second]
            } else {
                [second, first]
            }
        })
        .collect()
}

/// The two apps a run compares: gtop and gtop-nsh, or the two NSH checkouts.
pub fn compared(args: &Args) -> [App; 2] {
    if args.nsh_a.is_some() {
        [App::NshA, App::NshB]
    } else {
        [App::Gpui, App::Nsh]
    }
}

/// The middle value; the mean of the two middle values for an even count.
pub fn median(values: &[f64]) -> Option<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    match sorted.len() {
        0 => None,
        len if len % 2 == 1 => Some(sorted[middle]),
        _ => Some((sorted[middle - 1] + sorted[middle]) / 2.0),
    }
}

/// The smallest and the largest value.
pub fn range(values: &[f64]) -> Option<(f64, f64)> {
    let low = values.iter().copied().reduce(f64::min)?;
    let high = values.iter().copied().reduce(f64::max)?;
    Some((low, high))
}

/// Mach absolute time units to nanoseconds: units * numer / denom.
pub fn mach_units_to_ns(units: u64, numer: u32, denom: u32) -> Option<u64> {
    if denom == 0 {
        return None;
    }
    u64::try_from(u128::from(units) * u128::from(numer) / u128::from(denom)).ok()
}

/// Whether a window's perf tick count matches its cadence: the window over the interval, plus or minus one.
pub fn tick_count_ok(count: u64, window_s: u64, interval_s: u64) -> bool {
    count.abs_diff(window_s / interval_s) <= 1
}

/// A `ps -o cputime=` value, `[days-]h:mm:ss` or `m:ss.ss`, in seconds.
pub fn parse_cputime(text: &str) -> Result<f64> {
    let (days, clock) = match text.split_once('-') {
        Some((days, clock)) => (days.parse::<f64>().context("the days of cputime")?, clock),
        None => (0.0, text),
    };
    let mut total = 0.0;
    for part in clock.split(':') {
        let value: f64 = part
            .parse()
            .with_context(|| format!("cputime field {part:?}"))?;
        total = total * 60.0 + value;
    }
    Ok(days * 86_400.0 + total)
}

/// Median, range and count of one metric over the valid runs.
fn stats(values: &[f64]) -> Value {
    match (median(values), range(values)) {
        (Some(median), Some((min, max))) => {
            json!({ "median": median, "min": min, "max": max, "n": values.len() })
        }
        _ => json!({ "median": null, "n": 0 }),
    }
}

/// The per-app summary. Invalid runs stay out of the statistics and are counted.
pub fn summarize(runs: &[Value], compared: &[App]) -> Value {
    let mut apps = Map::new();
    for app in compared.iter().copied() {
        let mine = runs.iter().filter(|run| run["app"] == app.name());
        let valid: Vec<&Value> = mine.clone().filter(|run| run["valid"] == true).collect();
        let mut metrics = Map::new();
        for metric in METRICS {
            let values: Vec<f64> = valid
                .iter()
                .filter_map(|run| run[metric].as_f64())
                .collect();
            metrics.insert(metric.to_owned(), stats(&values));
        }
        let binary: Vec<f64> = valid
            .iter()
            .filter_map(|run| run["binary_bytes"].as_f64())
            .collect();
        metrics.insert("binary_bytes".to_owned(), stats(&binary));
        apps.insert(
            app.name().to_owned(),
            json!({
                "valid_runs": valid.len(),
                "invalid_runs": mine.count() - valid.len(),
                "metrics": metrics,
            }),
        );
    }
    Value::Object(apps)
}

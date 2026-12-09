//! Alternate release tick_cost binaries and summarize the paired CPU cost.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::proc;

pub struct Args {
    /// Base tick_cost binary.
    pub base: PathBuf,
    /// Candidate tick_cost binary.
    pub candidate: PathBuf,
    /// Output directory for the saved runs and summary.
    pub output: PathBuf,
    /// Offset two default-cadence collectors by half an interval.
    pub interleave: bool,
    pub runs: u64,
    pub ticks: u64,
    pub interval: f64,
}

impl Args {
    /// Adds the flags and positionals of the compare task.
    pub fn augment(command: clap::Command) -> clap::Command {
        command
            .arg(crate::positional_path(
                "base",
                "BASE",
                "Base tick_cost binary",
            ))
            .arg(crate::positional_path(
                "candidate",
                "CANDIDATE",
                "Candidate tick_cost binary",
            ))
            .arg(crate::positional_path(
                "output",
                "OUTPUT",
                "Output directory for the saved runs and summary",
            ))
            .arg(
                clap::Arg::new("interleave")
                    .long("interleave")
                    .action(clap::ArgAction::SetTrue)
                    .help("Offset two default-cadence collectors by half an interval"),
            )
            .arg(
                clap::Arg::new("runs")
                    .long("runs")
                    .value_name("RUNS")
                    .default_value("5")
                    .value_parser(clap::value_parser!(u64).range(1..)),
            )
            .arg(
                clap::Arg::new("ticks")
                    .long("ticks")
                    .value_name("TICKS")
                    .default_value("60")
                    .value_parser(clap::value_parser!(u64).range(1..)),
            )
            .arg(
                clap::Arg::new("interval")
                    .long("interval")
                    .value_name("INTERVAL")
                    .default_value("3")
                    .value_parser(positive_finite),
            )
    }

    /// Reads the parsed flags and positionals back into the struct.
    pub fn from_matches(matches: &clap::ArgMatches) -> Self {
        Self {
            base: crate::arg_value(matches, "base"),
            candidate: crate::arg_value(matches, "candidate"),
            output: crate::arg_value(matches, "output"),
            interleave: matches.get_flag("interleave"),
            runs: crate::arg_value(matches, "runs"),
            ticks: crate::arg_value(matches, "ticks"),
            interval: crate::arg_value(matches, "interval"),
        }
    }
}

fn positive_finite(text: &str) -> std::result::Result<f64, String> {
    let value: f64 = text.parse().map_err(|_| format!("not a number: {text}"))?;
    if value.is_finite() && value > 0.0 {
        Ok(value)
    } else {
        Err("interval must be a positive finite number".to_owned())
    }
}

const SIDES: [&str; 2] = ["base", "candidate"];

fn unix_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs_f64())
        .unwrap_or_default()
}

fn loadavg() -> [f64; 3] {
    let mut values = [0.0_f64; 3];
    // SAFETY: getloadavg writes at most the three doubles that the buffer holds.
    unsafe {
        libc::getloadavg(values.as_mut_ptr(), 3);
    }
    values
}

/// The timeout the Python runner used: at least 60 seconds, twice the expected run time.
fn timeout_for(ticks: u64, interval: f64) -> Duration {
    Duration::from_secs_f64((((ticks + 2) as f64) * interval * 2.0).max(60.0))
}

/// Python repr-style text for the interval, so the collector sees "3.0".
fn interval_arg(interval: f64) -> String {
    format!("{interval:?}")
}

fn sha256_hex(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(hex::encode(Sha256::digest(bytes)))
}

/// Median as Python's statistics.median.
fn median(values: &[f64]) -> f64 {
    let mut ordered = values.to_vec();
    ordered.sort_by(f64::total_cmp);
    let middle = ordered.len() / 2;
    if ordered.len() % 2 == 1 {
        ordered[middle]
    } else {
        (ordered[middle - 1] + ordered[middle]) / 2.0
    }
}

/// The sorted element at ceil(n * quantile) - 1, clamped at zero.
fn percentile(values: &[f64], quantile: f64) -> f64 {
    let mut ordered = values.to_vec();
    ordered.sort_by(f64::total_cmp);
    let rank = (ordered.len() as f64 * quantile).ceil() as usize;
    ordered[rank.saturating_sub(1)]
}

/// One finished collector run.
struct Finished {
    code: i32,
    stdout: String,
    stderr: String,
}

struct Measured {
    finished: Finished,
    load: [f64; 3],
    started: f64,
    load_after: [f64; 3],
    duration: f64,
}

/// Run one collector alone, with a timeout.
fn measure(binary: &Path, ticks: u64, interval: f64) -> Result<Measured> {
    let load = loadavg();
    let started = unix_seconds();
    let output = proc::output_with_timeout(
        Command::new(binary).args([ticks.to_string(), interval_arg(interval)]),
        timeout_for(ticks, interval),
    )?;
    let duration = unix_seconds() - started;
    Ok(Measured {
        finished: Finished {
            code: proc::return_code(&output.status),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        },
        load,
        started,
        load_after: loadavg(),
        duration,
    })
}

/// A collector started with the barrier flag: it prints "ready" and then waits for a deadline.
struct Collector {
    child: Child,
    ready: Receiver<String>,
    stdout_rest: Option<JoinHandle<String>>,
    stderr: Option<JoinHandle<Vec<u8>>>,
    stdin: Option<std::process::ChildStdin>,
}

impl Drop for Collector {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

fn spawn_collector(binary: &Path, ticks: u64, interval: f64) -> Result<Collector> {
    let mut child = Command::new(binary)
        .args([
            ticks.to_string(),
            interval_arg(interval),
            "--barrier".to_owned(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting {}", binary.display()))?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take().context("collector stdout")?;
    let stderr = proc::drain(child.stderr.take().context("collector stderr")?);
    let (sender, ready) = mpsc::channel();
    let stdout_rest = thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut first = String::new();
        let _ = reader.read_line(&mut first);
        let _ = sender.send(first);
        let mut rest = Vec::new();
        let _ = reader.read_to_end(&mut rest);
        String::from_utf8_lossy(&rest).into_owned()
    });
    Ok(Collector {
        child,
        ready,
        stdout_rest: Some(stdout_rest),
        stderr: Some(stderr),
        stdin,
    })
}

/// Start both collectors, release them together, and collect their results.
fn measure_pair(binaries: [&Path; 2], ticks: u64, interval: f64) -> Result<[Measured; 2]> {
    let mut collectors = Vec::new();
    for binary in binaries {
        collectors.push(spawn_collector(binary, ticks, interval)?);
    }
    for collector in &collectors {
        let line = collector
            .ready
            .recv_timeout(Duration::from_secs(30))
            .context("collector did not reach the start barrier")?;
        if line.trim() != "ready" {
            bail!("collector failed before the start barrier");
        }
    }
    let started = unix_seconds();
    let load = loadavg();
    let deadline_us = ((started + 0.2) * 1e6) as i64;
    for (index, collector) in collectors.iter_mut().enumerate() {
        let release = deadline_us + (index as f64 * interval * 0.5e6) as i64;
        if let Some(mut stdin) = collector.stdin.take() {
            stdin.write_all(format!("{release}\n").as_bytes())?;
            stdin.flush()?;
        }
    }
    let timeout = timeout_for(ticks, interval);
    let results: Vec<Result<Measured>> = thread::scope(|scope| {
        let handles: Vec<_> = collectors
            .iter_mut()
            .map(|collector| {
                scope.spawn(move || -> Result<Measured> {
                    let status = proc::wait_with_timeout(&mut collector.child, timeout)?;
                    let stdout = collector
                        .stdout_rest
                        .take()
                        .and_then(|handle| handle.join().ok())
                        .unwrap_or_default();
                    let stderr = collector
                        .stderr
                        .take()
                        .and_then(|handle| handle.join().ok())
                        .unwrap_or_default();
                    let duration = unix_seconds() - started;
                    Ok(Measured {
                        finished: Finished {
                            code: proc::return_code(&status),
                            stdout,
                            stderr: String::from_utf8_lossy(&stderr).into_owned(),
                        },
                        load,
                        started,
                        load_after: loadavg(),
                        duration,
                    })
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| bail!("collector thread panicked"))
            })
            .collect()
    });
    let mut results = results.into_iter();
    let base = results.next().context("base result")??;
    let candidate = results.next().context("candidate result")??;
    Ok([base, candidate])
}

/// A row is valid when every field is a positive number, the tick count is in sequence,
/// and the snapshot had no errors. Interleaved runs also check cadence and timestamp.
fn accept_row(line: &str, index: usize, interleave: bool, interval: f64) -> Option<Value> {
    let row: Value = serde_json::from_str(line).ok()?;
    let object = row.as_object()?;
    for key in ["elapsed_us", "cpu_us", "processes"] {
        let value = object.get(key)?.as_f64()?;
        if !(value.is_finite() && value > 0.0) {
            return None;
        }
    }
    if interleave {
        let gap = match object.get("gap_us") {
            None => 0.0,
            Some(value) => value.as_f64()?,
        };
        if !(interval * 0.5e6 <= gap && gap <= interval * 2e6) {
            return None;
        }
        let started = match object.get("started_unix_us") {
            None => 0.0,
            Some(value) => value.as_f64()?,
        };
        if started <= 0.0 {
            return None;
        }
    }
    if object.get("tick")?.as_f64()? != index as f64 || object.get("errors")?.as_f64()? != 0.0 {
        return None;
    }
    Some(row)
}

/// The rows that pass, and how many lines failed to parse or validate.
fn parse_rows(stdout: &str, interleave: bool, interval: f64) -> (Vec<Value>, u64) {
    let mut rows: Vec<Value> = Vec::new();
    let mut parse_errors = 0;
    for line in stdout.lines() {
        match accept_row(line, rows.len(), interleave, interval) {
            Some(row) => rows.push(row),
            None => parse_errors += 1,
        }
    }
    (rows, parse_errors)
}

fn field(row: &Value, key: &str) -> f64 {
    row.get(key).and_then(Value::as_f64).unwrap_or_default()
}

/// A saved run and the numbers that the summary reads from it.
struct Run {
    side: &'static str,
    noisy: bool,
    cpu_median_ms: f64,
    median_ms: f64,
    p90_ms: f64,
    process_min: f64,
    process_max: f64,
    load_before: [f64; 3],
    load_after: [f64; 3],
    rows: Vec<Value>,
    json: Value,
}

/// Measure, validate and save one collector run. Returns the run and its error count.
fn build_run(
    pair: u64,
    side: &'static str,
    measured: Measured,
    args: &Args,
    cores: usize,
) -> Result<(Run, u64)> {
    let Measured {
        finished,
        load,
        started,
        load_after,
        duration,
    } = measured;
    let stem = format!("{:02}-{side}", pair + 1);
    fs::write(args.output.join(format!("{stem}.stdout")), &finished.stdout)?;
    fs::write(args.output.join(format!("{stem}.stderr")), &finished.stderr)?;
    let (rows, parse_errors) = parse_rows(&finished.stdout, args.interleave, args.interval);
    let ticks = args.ticks as usize;
    let mut errors = parse_errors;
    errors += u64::from(finished.code != 0);
    errors += u64::from(rows.len() != ticks);
    errors += u64::from(rows.iter().any(|row| field(row, "processes") <= 0.0));
    let limit = (args.ticks + 2) as f64 * args.interval * 1.5 + 10.0;
    errors += u64::from(duration < 0.0 || duration > limit);
    let times: Vec<f64> = rows
        .iter()
        .map(|row| field(row, "elapsed_us") / 1000.0)
        .collect();
    let cpu_times: Vec<f64> = rows
        .iter()
        .map(|row| field(row, "cpu_us") / 1000.0)
        .collect();
    let noisy = load[0].max(load_after[0]) > cores as f64;
    let mut run = Map::new();
    run.insert("pair".into(), json!(pair + 1));
    run.insert("side".into(), json!(side));
    run.insert("started".into(), json!(started));
    run.insert("load_before".into(), json!(load));
    run.insert("load_after".into(), json!(load_after));
    run.insert("duration_seconds".into(), json!(duration));
    run.insert("noisy".into(), json!(noisy));
    run.insert("returncode".into(), json!(finished.code));
    run.insert("errors".into(), json!(errors));
    run.insert("work_ticks".into(), json!(rows.len()));
    run.insert("rows".into(), Value::Array(rows.clone()));
    let mut cpu_median_ms = 0.0;
    let mut median_ms = 0.0;
    let mut p90_ms = 0.0;
    let mut process_min = 0.0;
    let mut process_max = 0.0;
    if !times.is_empty() {
        cpu_median_ms = median(&cpu_times);
        let cpu_p90_ms = percentile(&cpu_times, 0.9);
        median_ms = median(&times);
        p90_ms = percentile(&times, 0.9);
        let counts: Vec<f64> = rows.iter().map(|row| field(row, "processes")).collect();
        process_min = counts.iter().copied().fold(f64::INFINITY, f64::min);
        process_max = counts.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        run.insert("cpu_median_ms".into(), json!(cpu_median_ms));
        run.insert("cpu_p90_ms".into(), json!(cpu_p90_ms));
        run.insert("median_ms".into(), json!(median_ms));
        run.insert("p90_ms".into(), json!(p90_ms));
        run.insert("process_min".into(), process_value(&rows, false));
        run.insert("process_max".into(), process_value(&rows, true));
    }
    let json = Value::Object(run);
    Ok((
        Run {
            side,
            noisy,
            cpu_median_ms,
            median_ms,
            p90_ms,
            process_min,
            process_max,
            load_before: load,
            load_after,
            rows,
            json,
        },
        errors,
    ))
}

/// The smallest or largest process count, keeping the JSON number as the collector wrote it.
/// The first row wins a tie, as Python's min and max did.
fn process_value(rows: &[Value], pick_max: bool) -> Value {
    let mut best: Option<(f64, &Value)> = None;
    for row in rows {
        let Some(value) = row.get("processes") else {
            continue;
        };
        let candidate = field(row, "processes");
        let replaces = match best {
            None => true,
            Some((held, _)) => (pick_max && candidate > held) || (!pick_max && candidate < held),
        };
        if replaces {
            best = Some((candidate, value));
        }
    }
    best.map_or(Value::Null, |(_, value)| value.clone())
}

fn summary_side(runs: &[Run], side: &str) -> Value {
    let mine: Vec<&Run> = runs.iter().filter(|run| run.side == side).collect();
    let medians: Vec<f64> = mine.iter().map(|run| run.median_ms).collect();
    let cpu_medians: Vec<f64> = mine.iter().map(|run| run.cpu_median_ms).collect();
    let p90s: Vec<f64> = mine.iter().map(|run| run.p90_ms).collect();
    let range = |values: &[f64]| {
        let low = values.iter().copied().fold(f64::INFINITY, f64::min);
        let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        [low, high]
    };
    json!({
        "cpu_median_ms": median(&cpu_medians),
        "cpu_range_ms": range(&cpu_medians),
        "median_ms": median(&medians),
        "range_ms": range(&medians),
        "p90_ms": median(&p90s),
        "noisy_runs": mine.iter().filter(|run| run.noisy).count(),
    })
}

fn is_similar(values: &[f64], minimum_spread: f64, ratio: f64) -> bool {
    let low = values.iter().copied().fold(f64::INFINITY, f64::min);
    let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    high - low <= minimum_spread.max(low * ratio)
}

/// The per-pair checks: alternation, count match, overlap, load and process similarity.
fn pair_summary(pair: u64, base: &Run, candidate: &Run, args: &Args) -> Result<Value> {
    let interval_us = args.interval * 1e6;
    let mut alternate = Value::Null;
    let mut counts_match = Value::Null;
    let mut count_difference = Value::Null;
    let mut no_overlap = Value::Null;
    if args.interleave {
        let paired: Vec<(&Value, &Value)> = base.rows.iter().zip(candidate.rows.iter()).collect();
        if paired.is_empty() {
            bail!("no paired ticks to compare");
        }
        let alternates = paired.iter().all(|(a, b)| {
            let gap = field(b, "started_unix_us") - field(a, "started_unix_us");
            0.0 < gap && gap < interval_us
        });
        let difference = paired
            .iter()
            .map(|(a, b)| {
                let (x, y) = (field(a, "processes"), field(b, "processes"));
                x.max(y) / x.min(y) - 1.0
            })
            .fold(f64::NEG_INFINITY, f64::max);
        let mut overlap_free = paired.iter().all(|(a, b)| {
            field(a, "started_unix_us") + field(a, "elapsed_us") <= field(b, "started_unix_us")
        });
        overlap_free = overlap_free
            && base
                .rows
                .iter()
                .skip(1)
                .zip(
                    candidate
                        .rows
                        .iter()
                        .take(candidate.rows.len().saturating_sub(1)),
                )
                .all(|(a, b)| {
                    field(b, "started_unix_us") + field(b, "elapsed_us")
                        <= field(a, "started_unix_us")
                });
        alternate = json!(alternates);
        count_difference = json!(difference);
        counts_match = json!(difference <= 0.1);
        no_overlap = json!(overlap_free);
    }
    let loads = [
        base.load_before[0],
        base.load_after[0],
        candidate.load_before[0],
        candidate.load_after[0],
    ];
    let counts = [
        base.process_min,
        base.process_max,
        candidate.process_min,
        candidate.process_max,
    ];
    Ok(json!({
        "pair": pair + 1,
        "ticks_alternate": alternate,
        "paired_counts_match": counts_match,
        "maximum_paired_count_difference": count_difference,
        "snapshots_do_not_overlap": no_overlap,
        "similar_load": is_similar(&loads, 1.0, 0.2),
        "similar_process_count": counts.iter().copied().fold(f64::NEG_INFINITY, f64::max) <= counts.iter().copied().fold(f64::INFINITY, f64::min) * 1.1,
        "noisy": base.noisy || candidate.noisy,
        "cpu_delta_percent": (candidate.cpu_median_ms / base.cpu_median_ms - 1.0) * 100.0,
        "base_cpu_ms": base.cpu_median_ms,
        "candidate_cpu_ms": candidate.cpu_median_ms,
        "base_ms": base.median_ms,
        "candidate_ms": candidate.median_ms,
    }))
}

pub fn run(args: &Args) -> Result<ExitCode> {
    let cores = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1);
    fs::create_dir_all(&args.output)?;
    let binaries: Vec<(PathBuf, String)> = [&args.base, &args.candidate]
        .iter()
        .map(|path| -> Result<(PathBuf, String)> {
            let resolved =
                fs::canonicalize(path).with_context(|| format!("resolving {}", path.display()))?;
            let digest = sha256_hex(&resolved)?;
            Ok((resolved, digest))
        })
        .collect::<Result<_>>()?;
    let binaries_json = Map::from_iter(SIDES.iter().zip(binaries.iter()).map(
        |(side, (path, digest))| {
            (
                side.to_string(),
                json!({"path": path.display().to_string(), "sha256": digest}),
            )
        },
    ));
    let mut report = Map::new();
    report.insert("cores".into(), json!(cores));
    report.insert("ticks".into(), json!(args.ticks));
    report.insert("interval_seconds".into(), json!(args.interval));
    report.insert("interleaved".into(), json!(args.interleave));
    report.insert("runs".into(), Value::Array(Vec::new()));
    report.insert("binaries".into(), Value::Object(binaries_json));
    let mut runs: Vec<Run> = Vec::new();
    let mut record = |pair: u64, side: &'static str, result: Measured| -> Result<()> {
        let (run, errors) = build_run(pair, side, result, args, cores)?;
        report["runs"]
            .as_array_mut()
            .context("runs")?
            .push(run.json.clone());
        fs::write(
            args.output.join("results.json"),
            serde_json::to_string_pretty(&Value::Object(report.clone()))? + "\n",
        )?;
        let mut printed = run.json.clone();
        if let Some(object) = printed.as_object_mut() {
            object.remove("rows");
        }
        println!("{}", serde_json::to_string(&printed)?);
        std::io::stdout().flush()?;
        runs.push(run);
        if errors > 0 {
            bail!("Invalid run. See saved output.");
        }
        Ok(())
    };
    for pair in 0..args.runs {
        if args.interleave {
            let [base, candidate] = measure_pair(
                [binaries[0].0.as_path(), binaries[1].0.as_path()],
                args.ticks,
                args.interval,
            )?;
            record(pair, "base", base)?;
            record(pair, "candidate", candidate)?;
        } else {
            for (index, side) in SIDES.iter().enumerate() {
                let result = measure(&binaries[index].0, args.ticks, args.interval)?;
                record(pair, side, result)?;
            }
        }
    }
    for (index, side) in SIDES.iter().enumerate() {
        if sha256_hex(&binaries[index].0)? != binaries[index].1 {
            bail!("{side} binary changed during measurement");
        }
    }
    let mut summary = Map::new();
    summary.insert("base".into(), summary_side(&runs, "base"));
    summary.insert("candidate".into(), summary_side(&runs, "candidate"));
    let mut pairs = Vec::new();
    for pair in 0..args.runs as usize {
        let base = &runs[2 * pair];
        let candidate = &runs[2 * pair + 1];
        pairs.push(pair_summary(pair as u64, base, candidate, args)?);
    }
    summary.insert("pairs".into(), Value::Array(pairs));
    summary.insert(
        "verdict".into(),
        json!(
            "compare control spread, cadence, paired work counts and variation before acceptance"
        ),
    );
    let summary = Value::Object(summary);
    fs::write(
        args.output.join("summary.json"),
        serde_json::to_string_pretty(&summary)? + "\n",
    )?;
    println!("{}", serde_json::to_string_pretty(&summary)?);
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn median_averages_the_middle_pair() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), 2.5);
    }

    #[test]
    fn percentile_uses_ceiling_rank() {
        let values = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0];
        assert_eq!(percentile(&values, 0.9), 9.0);
        assert_eq!(percentile(&values, 0.1), 1.0);
    }

    #[test]
    fn rows_must_be_in_sequence_with_no_errors() {
        let good = r#"{"tick":0,"errors":0,"elapsed_us":5,"cpu_us":3,"processes":4}"#;
        let skipped = r#"{"tick":2,"errors":0,"elapsed_us":5,"cpu_us":3,"processes":4}"#;
        let failed = r#"{"tick":1,"errors":1,"elapsed_us":5,"cpu_us":3,"processes":4}"#;
        let (rows, errors) = parse_rows(&format!("{good}\n{skipped}\n{failed}\n"), false, 3.0);
        assert_eq!(rows.len(), 1);
        assert_eq!(errors, 2);
    }

    #[test]
    fn interleaved_rows_need_cadence_and_timestamp() {
        let late = r#"{"tick":0,"errors":0,"elapsed_us":5,"cpu_us":3,"processes":4,"gap_us":9000000,"started_unix_us":7}"#;
        let ok = r#"{"tick":0,"errors":0,"elapsed_us":5,"cpu_us":3,"processes":4,"gap_us":1500000,"started_unix_us":7}"#;
        assert!(accept_row(late, 0, true, 3.0).is_none());
        assert!(accept_row(ok, 0, true, 3.0).is_some());
    }

    #[test]
    fn process_extremes_are_the_true_min_and_max() {
        let rows: Vec<Value> = [120, 80, 100]
            .iter()
            .map(|count| json!({"processes": count}))
            .collect();
        assert_eq!(process_value(&rows, false), json!(80));
        assert_eq!(process_value(&rows, true), json!(120));
    }

    #[test]
    fn sequential_run_saves_the_first_result_before_the_second_starts() {
        let directory = tempfile::tempdir().unwrap();
        let args = Args {
            base: PathBuf::from("/usr/bin/false"),
            candidate: Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"),
            output: directory.path().join("out"),
            interleave: false,
            runs: 1,
            ticks: 1,
            interval: 1.0,
        };
        let error = run(&args).unwrap_err();
        assert!(format!("{error:#}").contains("Invalid run"), "{error:#}");
        assert!(args.output.join("results.json").is_file());
    }

    #[test]
    fn similar_load_allows_one_unit_or_twenty_percent() {
        assert!(is_similar(&[1.0, 1.9], 1.0, 0.2));
        assert!(!is_similar(&[10.0, 13.0], 1.0, 0.2));
    }
}

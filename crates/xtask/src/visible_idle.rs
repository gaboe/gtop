//! Sample an already-running, frontmost gtop for one minute.
//!
//! Launch gtop with GTOP_PERF=1 and redirect stderr to a new log file first.
//! Pass its PID, that log, and an output JSON path. Exit nonzero on invalid samples.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::LazyLock;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use regex::Regex;
use serde_json::{Value, json};

pub struct Args {
    /// PID of the running gtop.
    pub pid: i32,
    /// Frame log that gtop writes to while it runs.
    pub frame_log: PathBuf,
    /// Output JSON path.
    pub output: PathBuf,
}

impl Args {
    /// Adds the positionals of the visible-idle task.
    pub fn augment(command: clap::Command) -> clap::Command {
        command
            .arg(
                clap::Arg::new("pid")
                    .value_name("PID")
                    .help("PID of the running gtop")
                    .required(true)
                    .value_parser(clap::value_parser!(i32)),
            )
            .arg(crate::positional_path(
                "frame_log",
                "FRAME_LOG",
                "Frame log that gtop writes to while it runs",
            ))
            .arg(crate::positional_path(
                "output",
                "OUTPUT",
                "Output JSON path",
            ))
    }

    /// Reads the parsed positionals back into the struct.
    pub fn from_matches(matches: &clap::ArgMatches) -> Self {
        Self {
            pid: crate::arg_value(matches, "pid"),
            frame_log: crate::arg_value(matches, "frame_log"),
            output: crate::arg_value(matches, "output"),
        }
    }
}

const SECONDS: u64 = 60;

static DRAWS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^| )draws=(\d+)(?: |$)").expect("valid regex"));

const LIMITATIONS: &str = "Frontmost is checked per sample. No pixel exposure proof. CPU draw only; GPU completion unmeasured.";

/// The sum of every draws=N field in the frame lines.
fn drawn_frames(frames: &[&str]) -> Result<u64> {
    let mut total = 0_u64;
    for line in frames {
        for capture in DRAWS.captures_iter(line) {
            total += capture[1]
                .parse::<u64>()
                .context("draws count is too large")?;
        }
    }
    Ok(total)
}

fn unix_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs_f64())
        .unwrap_or_default()
}

/// One sample: the frontmost process and the ps line for the PID, both checked.
fn sample(pid: i32, index: u64) -> Result<Value> {
    let front = Command::new("osascript")
        .args(["-e", "tell application \"System Events\" to get unix id of first process whose frontmost is true"])
        .output()
        .context("starting osascript")?;
    let ps = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "pid=,%cpu=,rss="])
        .output()
        .context("starting ps")?;
    let front_text = String::from_utf8_lossy(&front.stdout).trim().to_owned();
    let ps_text = String::from_utf8_lossy(&ps.stdout).trim().to_owned();
    let fields: Vec<&str> = ps_text.split_whitespace().collect();
    let valid = front.status.success()
        && front_text == pid.to_string()
        && ps.status.success()
        && fields.len() == 3;
    let mut errors = String::from_utf8_lossy(&front.stderr).into_owned();
    errors.push_str(&String::from_utf8_lossy(&ps.stderr));
    let mut row = json!({
        "second": index,
        "time": unix_seconds(),
        "frontmost": front_text,
        "valid": valid,
        "ps": ps_text,
        "errors": errors,
    });
    if fields.len() == 3 {
        row["cpu_ps_percent"] = json!(fields[1].parse::<f64>().context("ps %cpu")?);
        row["rss_kib"] = json!(fields[2].parse::<i64>().context("ps rss")?);
    }
    Ok(row)
}

pub fn run(args: &Args) -> Result<ExitCode> {
    let offset = fs::metadata(&args.frame_log)
        .with_context(|| format!("reading {}", args.frame_log.display()))?
        .len();
    let mut rows = Vec::new();
    let started = Instant::now();
    for index in 0..SECONDS {
        thread::sleep(Duration::from_secs_f64(index as f64).saturating_sub(started.elapsed()));
        rows.push(sample(args.pid, index)?);
    }
    thread::sleep(Duration::from_secs(SECONDS).saturating_sub(started.elapsed()));
    let mut file = File::open(&args.frame_log)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let logs = String::from_utf8_lossy(&bytes).into_owned();
    let frames: Vec<&str> = logs
        .lines()
        .filter(|line| line.starts_with("perf frames "))
        .collect();
    let ticks: Vec<&str> = logs
        .lines()
        .filter(|line| line.starts_with("perf tick "))
        .collect();
    let drawn = drawn_frames(&frames)?;
    let all_valid = rows.iter().all(|row| row["valid"] == Value::Bool(true));
    let valid = all_valid && frames.len() >= 55 && drawn > 0 && !ticks.is_empty();
    let report = json!({
        "valid": valid,
        "samples": rows,
        "frame_samples": frames,
        "drawn_frames": drawn,
        "tick_samples": ticks,
        "limitations": LIMITATIONS,
    });
    fs::write(&args.output, serde_json::to_string_pretty(&report)? + "\n")?;
    if valid {
        Ok(ExitCode::SUCCESS)
    } else {
        eprintln!("Invalid measurement. See saved samples.");
        Ok(ExitCode::from(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_every_draws_field_once() {
        let frames = [
            "perf frames draws=3 skipped=0",
            "perf frames draws=12",
            "perf frames redraws=9 draws=4",
        ];
        assert_eq!(drawn_frames(&frames).unwrap(), 19);
    }

    #[test]
    fn draws_must_be_a_whole_word() {
        assert_eq!(drawn_frames(&["perf frames undraws=5"]).unwrap(), 0);
    }
}

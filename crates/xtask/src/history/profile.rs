//! Sample only the benchmark child that this run starts, with macOS sample(1).

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};
use serde_json::Value;

use super::*;
use crate::proc;

pub fn run(root: &Path, input: &Path, store: &Path, output: &Path, mode: &str) -> Result<()> {
    fs::create_dir_all(output)?;
    let anchor = fixture_anchor(input)?;
    let counters = File::create(output.join(format!("{mode}-counters.txt")))?;
    let mut child = Command::new(bench_binary(root))
        .arg(format!("profile-{mode}"))
        .arg(resolve(input)?)
        .arg(resolve(store)?)
        .arg(anchor.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(counters))
        .spawn()
        .context("starting the benchmark child")?;
    let result = sample_child(&mut child, output, mode);
    if matches!(child.try_wait(), Ok(None)) {
        // SAFETY: the pid belongs to the child this function started and has not been reaped.
        unsafe {
            libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
        }
        let _ = child.wait();
    }
    result
}

fn sample_child(child: &mut std::process::Child, output: &Path, mode: &str) -> Result<()> {
    let stdout = child.stdout.take().context("benchmark stdout")?;
    let mut reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    reader.read_line(&mut ready_line)?;
    let ready: Value = serde_json::from_str(&ready_line)?;
    ensure!(
        truthy(ready.get("profile_ready"))
            && ready.get("pid").and_then(Value::as_u64) == Some(u64::from(child.id())),
        "benchmark did not report readiness: {ready_line}"
    );
    let sample_file = output.join(format!("{mode}-sample.txt"));
    proc::checked_stdout(
        Command::new("sample")
            .arg(child.id().to_string())
            .args(["3", "1", "-file"])
            .arg(&sample_file),
    )?;
    let mut rest = String::new();
    reader.read_to_string(&mut rest)?;
    let status = proc::wait_with_timeout(child, std::time::Duration::from_secs(20))?;
    ensure!(status.success(), "benchmark exited with {status}");
    let result: Value = serde_json::from_str(&rest)?;
    ensure!(
        truthy(result.get("profile_complete"))
            && result
                .get("views")
                .and_then(Value::as_f64)
                .unwrap_or_default()
                > 0.0,
        "benchmark profile is incomplete"
    );
    fs::write(
        output.join(format!("{mode}-usage.json")),
        pretty_with_newline(&result)?,
    )?;
    println!("{}", serde_json::to_string(&result)?);
    Ok(())
}

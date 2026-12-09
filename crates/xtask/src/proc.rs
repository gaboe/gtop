//! Child processes: captured output with a timeout, and a readable command line.

use std::io::Read;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

/// The command as a shell user would type it, for error messages.
pub fn render(command: &Command) -> String {
    std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|part| part.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Read a pipe to its end on a thread, so a full pipe never blocks the child.
pub fn drain<R: Read + Send + 'static>(mut pipe: R) -> JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        bytes
    })
}

/// Wait for a child, kill it when the timeout passes, and return its status.
pub fn wait_with_timeout(child: &mut Child, timeout: Duration) -> Result<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().context("waiting for a child")? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("child timed out after {timeout:?}");
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// Run a command with stdout and stderr captured, stdin closed, and a timeout.
/// The result is returned whatever its exit code.
pub fn output_with_timeout(command: &mut Command, timeout: Duration) -> Result<Output> {
    let rendered = render(command);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting {rendered}"))?;
    let stdout = drain(child.stdout.take().context("stdout pipe")?);
    let stderr = drain(child.stderr.take().context("stderr pipe")?);
    let status = wait_with_timeout(&mut child, timeout).with_context(|| rendered.clone())?;
    Ok(Output {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

/// Run a command, capture stdout, let stderr through, and fail on a nonzero exit.
pub fn checked_stdout(command: &mut Command) -> Result<String> {
    let rendered = render(command);
    let output = command
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("starting {rendered}"))?;
    if !output.status.success() {
        bail!("{rendered} failed: {}", output.status);
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The exit code of a finished child; a signal gives the negated signal number.
pub fn return_code(status: &ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .or_else(|| status.signal().map(|signal| -signal))
        .unwrap_or(-1)
}

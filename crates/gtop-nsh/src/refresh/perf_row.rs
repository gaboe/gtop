//! The perf row of every minute: the app's own CPU and time by the state of its
//! window, and what the sampler counted.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use gtop_model::{format, perf};
use nsh_core::platform::Lifecycle;
use nsh_core::prelude::*;

use super::locked;

/// How often the perf recorder looks for a due row.
const PERF_INTERVAL: Duration = Duration::from_secs(60);

/// The perf state of the app's window. NSH says only that no window can be
/// seen, so a covered or minimized window counts as hidden too.
pub(super) fn window_state(lifecycle: Lifecycle) -> perf::WindowState {
    match lifecycle {
        Lifecycle::Active | Lifecycle::Inactive => perf::WindowState::Visible,
        Lifecycle::Background => perf::WindowState::Hidden,
    }
}

/// Adds the time and the CPU of the app to the perf counters, under the state
/// its window was in. It runs no timer: a change of the state and each perf row
/// close the interval that was open.
pub(super) struct WindowMeter {
    counters: Arc<perf::PerfCounters>,
    state: perf::WindowState,
    since: Instant,
    cpu: perf::CpuBaseline,
    system_cpu: perf::SystemCpuBaseline,
}

impl WindowMeter {
    pub(super) fn new(counters: Arc<perf::PerfCounters>) -> Self {
        Self {
            counters,
            state: perf::WindowState::Visible,
            since: Instant::now(),
            cpu: perf::CpuBaseline::new(perf::process_cpu_seconds()),
            system_cpu: perf::SystemCpuBaseline::new(perf::system_cpu_ticks()),
        }
    }

    /// Counts the interval up to now and opens the next one.
    fn close(&mut self, load_1m: Option<f64>, system_cpu_busy: Option<f64>) {
        let now = Instant::now();
        let elapsed = now.duration_since(std::mem::replace(&mut self.since, now));
        self.counters.add_window_sample(
            self.state,
            elapsed,
            self.cpu.sample(perf::process_cpu_seconds()),
            load_1m,
            system_cpu_busy,
        );
    }

    /// Closes the interval for a perf row. The load and the CPU of the machine
    /// are read only here, once for the whole row: the counters average them
    /// without a weight, so a short interval would skew them.
    fn close_row(&mut self) {
        let busy = self.system_cpu.sample(perf::system_cpu_ticks());
        self.close(perf::load_average_1m(), busy);
    }

    /// The window is in `state` from now on.
    pub(super) fn switch(&mut self, state: perf::WindowState) {
        if state != self.state {
            self.close(None, None);
            self.state = state;
        }
    }
}

/// Writes the perf row when it is due, with the open interval in it.
fn write_perf_row(
    recorder: &mut perf::PerfRecorder,
    meter: &Mutex<WindowMeter>,
    elapsed: Duration,
) -> Result<bool, String> {
    locked(meter).close_row();
    recorder
        .record_if_due(elapsed, format::now() as u64)
        .map_err(|error| error.to_string())
}

/// Writes a perf row every minute, from the counters the sampler and the window
/// meter fill.
pub(super) async fn perf_writer(
    path: PathBuf,
    counters: Arc<perf::PerfCounters>,
    meter: Arc<Mutex<WindowMeter>>,
) {
    let started = Instant::now();
    let opened = blocking(move || perf::PerfRecorder::open(&path, counters)).await;
    let mut recorder = match opened {
        Ok(Ok(recorder)) => recorder,
        Ok(Err(error)) => {
            eprintln!("Performance telemetry could not open: {error}");
            return;
        }
        Err(_) => return,
    };
    loop {
        timer(PERF_INTERVAL).await;
        let elapsed = started.elapsed();
        let meter = meter.clone();
        let written = blocking(move || {
            let result = write_perf_row(&mut recorder, &meter, elapsed);
            (recorder, result)
        })
        .await;
        let Ok((returned, result)) = written else {
            return;
        };
        recorder = returned;
        if let Err(error) = result {
            eprintln!("Performance telemetry could not be saved: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_perf_row_holds_the_cpu_and_the_time_of_the_open_interval() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("perf.sqlite");
        let counters = Arc::new(perf::PerfCounters::default());
        let mut recorder = perf::PerfRecorder::open(&path, counters.clone()).unwrap();
        let meter = Mutex::new(WindowMeter::new(counters));
        let before = perf::process_cpu_seconds().unwrap();
        while perf::process_cpu_seconds().unwrap() - before < 0.002 {}
        assert!(write_perf_row(&mut recorder, &meter, Duration::from_secs(60)).unwrap());
        let (cpu, visible, load): (f64, f64, Option<f64>) = rusqlite::Connection::open(&path)
            .unwrap()
            .query_row(
                "SELECT cpu_visible_seconds, visible_seconds, mean_load_1m FROM perf_minute",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert!(cpu >= 0.002, "{cpu}");
        assert!(visible > 0.0, "{visible}");
        assert!(load.is_some());
    }
}

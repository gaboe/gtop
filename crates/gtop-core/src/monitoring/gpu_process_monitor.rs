//! Per-process GPU usage monitoring
//!
//! Linux DRM drivers publish per-client engine busy times through
//! `/proc/<pid>/fdinfo/<fd>`, for every file descriptor pointing at a render
//! node. The counters are cumulative nanoseconds, so a usage percentage comes
//! from how much they grow between two samples, divided by the wall time that
//! passed in between.
//!
//! Only descriptors the current user is allowed to inspect can be read, so
//! processes belonging to other users are reported as idle rather than
//! unknown. On macOS the GPU time comes from the IOKit user clients each
//! process opens, also in cumulative nanoseconds. Other platforms report no
//! usage at all, which the frontend shows as a dash.

use std::collections::HashMap;
use std::time::Instant;

/// Tracks how much GPU engine time each process is using
#[derive(Debug)]
pub struct GpuProcessMonitor {
    /// Whether this machine exposes DRM devices at all
    supported: bool,
    /// Cumulative engine nanoseconds per process at the previous sample
    previous: HashMap<u32, u64>,
    /// When that sample was taken
    sampled_at: Instant,
    /// The GPUs whose clients are sampled
    #[cfg(target_os = "macos")]
    accelerators: Vec<super::iokit::Accelerator>,
    /// The process behind each GPU client of the previous sample
    #[cfg(target_os = "macos")]
    client_pids: HashMap<u64, u32>,
}

impl Default for GpuProcessMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuProcessMonitor {
    /// Creates a monitor, noting whether per-process accounting is possible
    pub fn new() -> Self {
        Self {
            #[cfg(not(target_os = "macos"))]
            supported: super::drm::is_supported(),
            #[cfg(target_os = "macos")]
            supported: true,
            #[cfg(target_os = "macos")]
            accelerators: super::iokit::Accelerator::all(),
            #[cfg(target_os = "macos")]
            client_pids: HashMap::new(),
            previous: HashMap::new(),
            sampled_at: Instant::now(),
        }
    }

    /// Whether this machine can account GPU time per process
    pub fn is_supported(&self) -> bool {
        self.supported
    }

    /// Samples every process and returns its GPU usage as a percentage
    ///
    /// The first call has no earlier sample to compare against and so reports
    /// nothing; usage appears from the second refresh onwards. A process can
    /// exceed 100% by keeping several engines busy at once, in the same way
    /// CPU usage exceeds 100% across cores.
    ///
    /// `born` gets a process without an earlier sample and the seconds since the
    /// last one. For a process born in that time it gives its age, over which all
    /// its GPU time then counts.
    pub fn collect(&mut self, born: impl Fn(u32, f64) -> Option<f64>) -> HashMap<u32, f32> {
        if !self.supported {
            return HashMap::new();
        }

        let current = self.engine_times();
        let now = Instant::now();
        let elapsed = now.duration_since(self.sampled_at).as_nanos();

        // Two samples taken within the same instant carry no information
        let usage = if elapsed == 0 {
            HashMap::new()
        } else {
            current
                .iter()
                .filter_map(|(pid, total)| {
                    let percentage = match self.previous.get(pid) {
                        // The counters only ever climb, but a recycled pid can
                        // look like a decrease, so those are dropped instead of
                        // being reported as negative usage
                        Some(previous) => {
                            total.checked_sub(*previous)? as f64 / elapsed as f64 * 100.0
                        }
                        None => {
                            let age = born(*pid, elapsed as f64 / 1e9)?;
                            *total as f64 / (age * 1e9).max(1.0) * 100.0
                        }
                    };
                    Some((*pid, percentage as f32))
                })
                .collect()
        };

        self.previous = current;
        self.sampled_at = now;

        usage
    }
}

impl GpuProcessMonitor {
    /// Cumulative GPU nanoseconds per process
    #[cfg(not(target_os = "macos"))]
    fn engine_times(&mut self) -> HashMap<u32, u64> {
        super::drm::collect_engine_times()
    }

    /// Cumulative GPU nanoseconds per process
    #[cfg(target_os = "macos")]
    fn engine_times(&mut self) -> HashMap<u32, u64> {
        let mut totals = HashMap::new();
        let mut seen = HashMap::new();
        for accelerator in &self.accelerators {
            accelerator.gpu_time_per_process(&mut totals, &self.client_pids, &mut seen);
        }
        self.client_pids = seen;
        totals
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A single fdinfo block is reduced to its client id and total engine time
    /// Capacity lines describe how many engines exist, not how busy they were
    /// Descriptors that are not DRM clients carry no client id
    /// The first sample only establishes a baseline, so it reports nothing
    #[cfg(target_os = "macos")]
    #[test]
    fn a_new_process_born_since_the_last_sample_has_its_share_at_once() {
        // Every GPU client is new to a new monitor.
        assert!(GpuProcessMonitor::new().collect(|_, _| None).is_empty());
        assert!(!GpuProcessMonitor::new()
            .collect(|_, _| Some(3600.))
            .is_empty());
    }

    #[test]
    fn test_first_sample_has_no_baseline() {
        let mut monitor = GpuProcessMonitor::new();
        assert!(monitor.collect(|_, _| None).is_empty());
    }

    /// Percentages must stay non-negative and finite
    #[test]
    fn test_collected_usage_is_plausible() {
        let mut monitor = GpuProcessMonitor::new();
        monitor.collect(|_, _| None);

        for (_, usage) in monitor.collect(|_, _| None) {
            assert!(usage.is_finite());
            assert!(usage >= 0.0);
        }
    }
}

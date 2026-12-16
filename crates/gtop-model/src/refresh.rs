//! Rules of the refresh loop that both apps share: when a sample is due, how a
//! forced refresh is taken, when the wake channel has stopped, and which status
//! text a history read or a process data change sets.

use futures::channel::mpsc;
use gtop_core::Snapshot;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use crate::{
    format,
    history::{self, History},
    now_json, perf,
};

/// How long a closed session's window keeps its disk session before it expires.
pub const SESSION_RETENTION: Duration = Duration::from_secs(10 * 60);

/// Drains queued wakes and reports whether the wake channel has closed.
pub fn refresh_stopped(events: &mut mpsc::Receiver<()>) -> bool {
    loop {
        match events.try_recv() {
            Ok(()) => {}
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Closed) => return true,
        }
    }
}

pub fn should_sample(paused: bool, forced: bool) -> bool {
    !paused || forced
}

pub fn take_forced_refresh(forced: &AtomicBool) -> bool {
    forced.swap(false, Ordering::AcqRel)
}

/// Records one sample into the history and saves it when its minute is a new one,
/// timing both writes into `counters`. Returns the minute that was saved, or
/// `None` when `cached_minute` already was this minute. Both apps' loops and the
/// no-UI workload probe call it, so they measure the same work.
pub fn record_sample(
    history: &mut History,
    snapshot: &Snapshot,
    interval: Duration,
    paused: bool,
    cached_minute: Option<u64>,
    counters: &perf::PerfCounters,
) -> history::Result<Option<u64>> {
    let now = format::now();
    let recorded_at = Instant::now();
    let recorded = history.record_sample(snapshot, now, interval.as_secs_f64(), paused);
    counters.add_history_write(recorded_at.elapsed());
    recorded?;
    let this_minute = now as u64 / 60;
    if cached_minute == Some(this_minute) {
        return Ok(None);
    }
    let written_at = Instant::now();
    let persisted = history.persist(now as u64);
    counters.add_history_write(written_at.elapsed());
    persisted?;
    Ok(Some(this_minute))
}

/// The now.json metrics of one sample.
pub fn sampled_metrics(
    snapshot: &Snapshot,
    interval: Duration,
    sampled_at: Instant,
) -> now_json::SampledMetrics {
    let stats = &snapshot.stats;
    now_json::SampledMetrics {
        time: format::now() as u64,
        interval_s: interval.as_secs(),
        sampled_at,
        cpu_percent: (stats.cpu_usage.iter().sum::<f32>() / stats.cpu_usage.len().max(1) as f32)
            as f64,
        memory_used_bytes: stats.memory_used,
        memory_total_bytes: stats.memory_total,
        disk_free_bytes: (stats.disk_total_bytes > 0).then_some(stats.disk_free_bytes),
        disk_total_bytes: (stats.disk_total_bytes > 0).then_some(stats.disk_total_bytes),
        disk_io_totals: stats.disk_io_totals,
        rx_bytes_per_s: stats.network_rx_bytes,
        tx_bytes_per_s: stats.network_tx_bytes,
        temperature_c: stats
            .temperatures
            .iter()
            .find(|temperature| temperature.name == "SSD")
            .map(|temperature| temperature.celsius as f64),
    }
}

pub fn clamp_moment_row(selected: usize, row_count: usize) -> usize {
    selected.min(row_count.saturating_sub(1))
}

#[derive(Clone, Copy)]
pub enum HistoryRead {
    Moment,
    Process,
}

#[derive(Default)]
pub struct HistoryReadErrors([Option<String>; 2]);

impl HistoryReadErrors {
    pub fn update(&mut self, status: &mut String, read: HistoryRead, error: Option<String>) {
        let owns_status = self.0.iter().flatten().any(|message| message == status);
        let message = error.map(|error| format!("History could not be read: {error}"));
        self.0[read as usize] = message.clone();
        if let Some(message) = message {
            *status = message;
        } else if owns_status {
            *status = self
                .0
                .iter()
                .flatten()
                .next()
                .cloned()
                .unwrap_or_else(|| "Select a process for details".into());
        }
    }
}

pub fn update_process_status(status: &mut String, data: &gtop_core::ProcessData) {
    match data {
        gtop_core::ProcessData::Stale { since, reason } => {
            *status = format!(
                "Process data stale for {}s: {reason}",
                since.elapsed().as_secs()
            );
        }
        gtop_core::ProcessData::Fresh => {
            if status.starts_with("Reading")
                || status.starts_with("Refresh failed")
                || status.starts_with("Process data stale")
            {
                *status = "Select a process for details".into();
            }
        }
    }
}

#[cfg(test)]
mod wake_tests {
    #[test]
    fn closed_wake_channel_stops_before_another_refresh() {
        let (mut sender, mut receiver) = futures::channel::mpsc::channel(1);
        assert!(!super::refresh_stopped(&mut receiver));
        sender.try_send(()).unwrap();
        sender.close_channel();
        assert!(super::refresh_stopped(&mut receiver));
    }

    #[test]
    fn recovered_history_read_clears_its_warning() {
        for read in [super::HistoryRead::Moment, super::HistoryRead::Process] {
            let mut errors = super::HistoryReadErrors::default();
            let mut status = "Select a process for details".into();
            errors.update(&mut status, read, Some("database busy".into()));
            assert_eq!(status, "History could not be read: database busy");
            errors.update(&mut status, read, None);
            assert_eq!(status, "Select a process for details");
        }
    }

    #[test]
    fn recovered_history_read_preserves_other_read_failure() {
        let mut errors = super::HistoryReadErrors::default();
        let mut status = String::new();
        errors.update(
            &mut status,
            super::HistoryRead::Moment,
            Some("moment busy".into()),
        );
        errors.update(
            &mut status,
            super::HistoryRead::Process,
            Some("process busy".into()),
        );
        errors.update(&mut status, super::HistoryRead::Process, None);
        assert_eq!(status, "History could not be read: moment busy");
        errors.update(&mut status, super::HistoryRead::Moment, None);
        assert_eq!(status, "Select a process for details");
    }

    #[test]
    fn recovered_history_read_preserves_unrelated_status() {
        let mut errors = super::HistoryReadErrors::default();
        let mut status = String::new();
        errors.update(
            &mut status,
            super::HistoryRead::Moment,
            Some("database busy".into()),
        );
        status = "Settings could not be saved: disk full".into();
        errors.update(&mut status, super::HistoryRead::Moment, None);
        assert_eq!(status, "Settings could not be saved: disk full");
    }

    #[test]
    fn moment_row_selection_stays_within_replacement_ranking() {
        assert_eq!(super::clamp_moment_row(7, 1), 0);
        assert_eq!(super::clamp_moment_row(7, 8), 7);
        assert_eq!(super::clamp_moment_row(7, 0), 0);
    }

    #[test]
    fn repeated_controls_coalesce_and_can_be_drained() {
        let (mut send, mut receive) = futures::channel::mpsc::channel(1);
        let mut sent = 0;
        for _ in 0..100 {
            if send.try_send(()).is_ok() {
                sent += 1;
            }
        }
        assert!(sent <= 2);
        let mut drained = 0;
        while receive.try_recv().is_ok() {
            drained += 1;
        }
        assert_eq!(sent, drained);
        assert!(send.try_send(()).is_ok());
    }
}

#[cfg(test)]
mod process_status_tests {
    #[test]
    fn stale_status_shows_reason_and_age_then_clears_on_fresh_data() {
        let mut status = "Reading system information".to_string();
        super::update_process_status(
            &mut status,
            &gtop_core::ProcessData::Stale {
                since: std::time::Instant::now() - std::time::Duration::from_secs(7),
                reason: "enumeration failed".into(),
            },
        );
        assert_eq!(status, "Process data stale for 7s: enumeration failed");
        super::update_process_status(&mut status, &gtop_core::ProcessData::Fresh);
        assert_eq!(status, "Select a process for details");
    }
}

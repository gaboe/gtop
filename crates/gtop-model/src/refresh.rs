//! Rules of the refresh loop that both apps share: when a sample is due, how a
//! forced refresh is taken, when the wake channel has stopped, and which status
//! text a history read or a process data change sets.

use futures::channel::mpsc;
use gtop_core::{ProcessRead, Snapshot};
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

/// How old the process rows of a hidden app may grow before a sample reads the
/// table again. The machine's part is read with every sample.
pub const HIDDEN_PROCESS_INTERVAL: Duration = Duration::from_secs(15);

/// Whether the sample about to be taken reads the process table. `hidden` is
/// false for a forced sample; `since_read` is None before the first read.
pub fn process_read(hidden: bool, interval: Duration, since_read: Option<Duration>) -> ProcessRead {
    if !hidden
        || interval >= HIDDEN_PROCESS_INTERVAL
        || since_read.is_none_or(|since| since >= HIDDEN_PROCESS_INTERVAL)
    {
        ProcessRead::Read
    } else {
        ProcessRead::Keep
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
    processes: ProcessRead,
    cached_minute: Option<u64>,
    counters: &perf::PerfCounters,
) -> history::Result<Option<u64>> {
    let now = format::now();
    let recorded_at = Instant::now();
    let recorded = history.record_sample(snapshot, now, interval.as_secs_f64(), paused, processes);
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

#[cfg(test)]
mod process_read_tests {
    use super::{process_read, ProcessRead};
    use std::time::Duration;

    #[test]
    fn a_hidden_app_reads_the_table_every_fifteen_seconds() {
        let seconds = Duration::from_secs;
        let at = |hidden, interval, since: Option<u64>| {
            process_read(hidden, seconds(interval), since.map(seconds))
        };
        assert_eq!(at(true, 3, Some(14)), ProcessRead::Keep);
        assert_eq!(at(true, 3, Some(15)), ProcessRead::Read);
        assert_eq!(at(true, 3, None), ProcessRead::Read);
        assert_eq!(at(true, 15, Some(1)), ProcessRead::Read);
        assert_eq!(at(true, 30, Some(1)), ProcessRead::Read);
        assert_eq!(at(false, 3, Some(1)), ProcessRead::Read);
    }
}

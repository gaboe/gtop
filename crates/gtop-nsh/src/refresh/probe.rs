//! What the tests and the measurement read back from a running app.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

use gtop_model::perf;

/// When the fonts were answered, and the family names or the first refusal.
pub type FontsAnswer = (Instant, Result<Vec<String>, String>);

/// What a test reads back from a running app, and what the app logs for the
/// measurement: ticks taken, the fonts' answers and the first layout.
#[derive(Default)]
pub struct Probe {
    /// Samples the loop has taken and published.
    pub ticks: AtomicU64,
    /// Number of display projections while the settings panel is open.
    pub palette_projections: AtomicU64,
    /// Runs of the TSX frame's projection: the colors and the key strip.
    pub frame_projections: AtomicU64,
    /// Visible process details projection runs.
    pub details_projections: AtomicU64,
    /// Values the details accessor TSX reads got, the one change to none included.
    pub details_updates: AtomicU64,
    /// Runs of each history read while its part shows, by [`crate::tsx::HistoryPart`].
    pub history_projections: [AtomicU64; 4],
    /// Values each history accessor TSX reads got, by the same parts.
    pub history_updates: [AtomicU64; 4],
    /// Set by the test that orders the reads of the history spans; `None` in the
    /// app, whose reads then do nothing for it.
    pub span_reads: Option<Arc<SpanReads>>,
    /// Times the history table's rows were made.
    pub history_tables: AtomicU64,
    /// Runs of the disk explorer's projections, by [`crate::tsx::DiskPart`].
    pub disk_projections: [AtomicU64; 7],
    /// Values each disk accessor TSX reads got, by the same parts.
    pub disk_updates: [AtomicU64; 7],
    /// When the five fonts were answered, and their family names.
    pub fonts: Mutex<Option<FontsAnswer>>,
    /// When the root view was laid out first, and its content size in points.
    pub first_layout: Mutex<Option<(Instant, (f32, f32))>>,
    /// What the next perf row is written from.
    pub counters: Arc<perf::PerfCounters>,
    /// How many times the port table was collected.
    pub port_reads: AtomicU64,
    /// Samples the hidden app has kept back.
    pub held: AtomicU64,
    /// Samples that asked for a read of the process table.
    pub process_reads: AtomicU64,
    /// The port table a test gives the fixture source; the machine is not asked.
    pub fixture_ports: Mutex<HashMap<u32, Vec<u16>>>,
}

/// The span, in hours, whose next read waits; the read says so on the sender and
/// goes on when the receiver hears from the test.
pub type SpanReadGate = (
    usize,
    std::sync::mpsc::SyncSender<()>,
    std::sync::mpsc::Receiver<()>,
);

/// What a test holds and counts of the span reads.
#[derive(Default)]
pub struct SpanReads {
    /// Holds the next read of one span, after it read the store.
    pub gate: Mutex<Option<SpanReadGate>>,
    /// Span reads that are over: answered, or dropped because another span
    /// was picked.
    pub ended: AtomicU64,
}

impl SpanReads {
    /// Waits where a test holds the read of `hours`. Blocks.
    pub(crate) fn hold(&self, hours: usize) {
        let held = self
            .gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take_if(|(span, ..)| *span == hours);
        if let Some((_, started, resume)) = held {
            // A test that went away holds nothing.
            let _ = started.send(());
            let _ = resume.recv();
        }
    }
}

/// Counts a span read in [`SpanReads::ended`] when its task goes away.
pub(crate) struct SpanRead(pub(crate) Arc<SpanReads>);

impl Drop for SpanRead {
    fn drop(&mut self) {
        self.0.ended.fetch_add(1, Ordering::SeqCst);
    }
}

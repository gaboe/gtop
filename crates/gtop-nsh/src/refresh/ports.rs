//! The port table of every process: read on the side while the window shows, and
//! by the first sample after it came back.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gtop_core::Snapshot;
use nsh_core::prelude::*;

use super::{AppConfig, Probe, Source, in_background, locked};

/// How often the port table is collected for the process search.
const PORTS_INTERVAL: Duration = Duration::from_secs(10);

/// The ports of every process, collected on the side and read by each sample.
#[derive(Clone)]
pub(super) struct Ports {
    pub(super) cache: Arc<Mutex<HashMap<u32, Vec<u16>>>>,
    collecting: Arc<Mutex<()>>,
    /// The window came back and no sample has read the ports since: the cache
    /// may be from before it left.
    pub(super) stale: Arc<AtomicBool>,
    source: Source,
    pub(super) probe: Arc<Probe>,
}

impl Ports {
    pub(super) fn new(config: &AppConfig) -> Self {
        Self {
            cache: Arc::default(),
            collecting: Arc::default(),
            stale: Arc::default(),
            source: config.source,
            probe: config.probe.clone(),
        }
    }

    /// Reads the port table into the cache.
    pub(super) fn collect(&self) {
        let _guard = locked(&self.collecting);
        let table = match self.source {
            Source::System => gtop_core::monitoring::collect_ports_by_pid(),
            Source::Fixture { .. } => locked(&self.probe.fixture_ports).clone(),
        };
        *locked(&self.cache) = table;
        self.probe.port_reads.fetch_add(1, Ordering::Release);
    }
}

/// Gives the fixture's rows the ports the test listed, as the system source
/// gives its rows the ports of the cache.
pub(super) fn fixture_sample(mut snapshot: Snapshot, ports: &Ports) -> Snapshot {
    let cache = locked(&ports.cache);
    if !cache.is_empty() {
        for row in Arc::make_mut(&mut snapshot.processes) {
            if let Some(found) = cache.get(&row.pid) {
                row.ports = found.clone();
            }
        }
    }
    snapshot
}

/// Collects the ports of every process every 10 s while the table is on screen:
/// its Ports column, the port search, the sort and the detail read them.
pub(super) async fn collect_ports(paused: Signal<bool>, ports: Ports) {
    loop {
        if !paused.get_untracked() && !in_background() {
            let ports = ports.clone();
            let _ = blocking(move || ports.collect()).await;
        }
        timer(PORTS_INTERVAL).await;
    }
}

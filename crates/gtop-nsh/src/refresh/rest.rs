//! The processes of the samples that did not read them: read once before a pause
//! and at quit, when no later sample can cover that time.

use std::sync::{Arc, Mutex, OnceLock};

use gtop_core::{AppState, ProcessRead};
use gtop_model::{
    format,
    history::{self, History},
    perf,
};
use nsh_core::{element::desktop::on_app_quit, prelude::*};

use super::{AppConfig, AppModel, Ports, Source, locked, read_snapshot};

/// Reads the table for the samples since its last read, when there are any. The
/// machine's part of this sample is not recorded: it may be only a moment old.
pub(super) fn read_rest(
    history: &Mutex<History>,
    source: Source,
    core: &OnceLock<AppState>,
    ports: &Ports,
    counters: &perf::PerfCounters,
) -> history::Result<()> {
    if !locked(history).rows_behind() {
        return Ok(());
    }
    // No lock on the history while the table is read: a sample in flight records.
    let taken = read_snapshot(
        source,
        core,
        ports,
        counters,
        false,
        false,
        ProcessRead::Read,
    );
    match &taken.snapshot {
        Ok(snapshot) => locked(history).record_rest(snapshot),
        Err(_) => Ok(()),
    }
}

/// Quitting stops the loop and saves the history itself: a sample that is still
/// being collected must not decide whether the last minute is kept. It is saved
/// first and again after the last read, which the quit may not wait for.
pub(super) fn save_at_quit(config: &AppConfig, model: &AppModel, ports: Ports) {
    let (control, history) = (model.control.clone(), model.history.clone());
    let (source, probe) = (config.source, config.probe.clone());
    let core = model.core.clone();
    on_app_quit(move || {
        control.stop();
        let history: Arc<Mutex<History>> = history.clone();
        let (core, ports, probe) = (core.clone(), ports.clone(), probe.clone());
        async move {
            let saved = blocking(move || {
                let persist = || locked(&history).persist(format::now() as u64);
                persist()?;
                read_rest(&history, source, &core, &ports, &probe.counters)?;
                persist()?;
                // A sample still in flight must not count this time again.
                locked(&history).suspend();
                history::Result::Ok(())
            })
            .await;
            if let Ok(Err(error)) = saved {
                eprintln!("History could not be saved at shutdown: {error}");
            }
        }
    });
}

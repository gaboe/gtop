//! The history at quit: the last minute is saved, with the processes of the samples
//! a hidden app did not read them for.

use std::sync::atomic::Ordering;

use gtop_core::ProcessRead;
use gtop_model::{format, history, refresh::record_sample};
use nsh_core::{element::desktop::on_app_quit, prelude::*};

use super::{AppConfig, AppModel, Ports, locked, read_snapshot};

/// Quitting stops the loop and saves the history itself: a sample that is still
/// being collected must not decide whether the last minute is kept.
pub(super) fn save_at_quit(config: &AppConfig, model: &AppModel, ports: Ports) {
    let (control, history) = (model.control.clone(), model.history.clone());
    let (source, probe) = (config.source, config.probe.clone());
    let (core, paused, interval) = (model.core.clone(), model.paused, model.interval);
    on_app_quit(move || {
        control.stop();
        let (history, core) = (history.clone(), core.clone());
        let (ports, probe) = (ports.clone(), probe.clone());
        let (paused, interval) = (paused.get_untracked(), interval.get_untracked());
        async move {
            let saved = blocking(move || {
                let mut history = locked(&history);
                // A hidden app has samples whose processes it has not read yet.
                if !paused && history.rows_behind() {
                    let taken = read_snapshot(
                        source,
                        &core,
                        &ports,
                        &probe.counters,
                        false,
                        false,
                        ProcessRead::Read,
                    );
                    if let Ok(snapshot) = &taken.snapshot {
                        probe.process_reads.fetch_add(1, Ordering::Release);
                        record_sample(
                            &mut history,
                            snapshot,
                            interval,
                            false,
                            ProcessRead::Read,
                            None,
                            &probe.counters,
                        )?;
                    }
                }
                history.persist(format::now() as u64)?;
                // A sample still in flight must not count this time again.
                history.suspend();
                history::Result::Ok(())
            })
            .await;
            if let Ok(Err(error)) = saved {
                eprintln!("History could not be saved at shutdown: {error}");
            }
        }
    });
}

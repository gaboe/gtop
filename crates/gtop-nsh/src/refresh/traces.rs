//! What a read of the table adds to the last 90 s of every process.

use std::{collections::VecDeque, time::Duration};

use gtop_core::Snapshot;
use gtop_model::{format, model::ProcessKey};

use crate::app::AppModel;

/// Keeps the 90 s trace of every process. Returns the seconds since the last
/// read of the table, or None for a stale sample.
pub(super) fn observe_sample(
    model: &AppModel,
    snapshot: &Snapshot,
    interval: Duration,
    continued: bool,
) -> Option<f64> {
    if matches!(snapshot.process_data, gtop_core::ProcessData::Stale { .. }) {
        return None;
    }
    let now = format::now();
    let last = model.last_sample.replace(Some(now));
    let seconds = last.map_or(interval.as_secs_f64(), |t| (now - t).max(0.001));
    let keys: std::collections::HashSet<_> =
        snapshot.processes.iter().map(ProcessKey::from).collect();
    let mut traces = model.traces.borrow_mut();
    let selected = model.selected.get_untracked();
    // A process that left the list takes its trace and its COMMAND display with it.
    let mut commands = model.commands.borrow_mut();
    traces.retain(|key, _| {
        let keep = keys.contains(key) || Some(*key) == selected;
        if !keep {
            commands.forget(key);
        }
        keep
    });
    drop(commands);
    for process in snapshot.processes.iter() {
        let trace = traces.entry(ProcessKey::from(process)).or_default();
        // After a pause or a sleep only the moment of the read is known.
        let covers = process.cpu_sample_seconds.filter(|_| continued);
        push_trace_point(
            trace,
            now,
            process.cpu_usage,
            covers.map(|span| span.min(seconds)),
        );
    }
    Some(seconds)
}

/// Adds a read to a trace. Its share is the average of the `covers` seconds before
/// it, so it stands every 3 s of them: the bars of that time have no holes.
pub fn push_trace_point(trace: &mut VecDeque<(f64, f32)>, now: f64, cpu: f32, covers: Option<f64>) {
    let from = covers.map_or(now, |span| {
        let last = trace.back().map_or(f64::MIN, |(time, _)| *time);
        (now - span).max(last)
    });
    let earlier = (1..)
        .map(|step| now - 3. * step as f64)
        .take_while(|time| *time > from + 1.5)
        .take(30)
        .collect::<Vec<_>>();
    trace.extend(earlier.into_iter().rev().map(|time| (time, cpu)));
    trace.push_back((now, cpu));
    while trace.front().is_some_and(|(time, _)| *time < now - 90.) || trace.len() > 90 {
        trace.pop_front();
    }
}

//! Per-state gtop CPU use from a copy of perf.sqlite.
//! Reads a copy of perf.sqlite; the report format is fixed by its tests.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};

/// (state, seconds column, CPU-seconds column)
const STATES: [(&str, &str, &str); 5] = [
    ("visible", "visible_seconds", "cpu_visible_seconds"),
    ("occluded", "occluded_seconds", "cpu_occluded_seconds"),
    ("hidden", "hidden_seconds", "cpu_hidden_seconds"),
    ("minimized", "minimized_seconds", "cpu_minimized_seconds"),
    ("unknown", "unknown_seconds", "cpu_unknown_seconds"),
];

#[derive(Debug, PartialEq)]
pub struct StateSummary {
    pub hour: i64,
    pub version: String,
    pub state: String,
    pub load_bucket: String,
    pub minutes: usize,
    pub median_core_pct: f64,
    pub p90_core_pct: f64,
    pub p95_core_pct: f64,
}

#[derive(Debug, PartialEq)]
pub struct WorkSummary {
    pub hour: i64,
    pub version: String,
    pub load_bucket: String,
    pub intervals: u64,
    pub draws_per_min: f64,
    pub mean_draw_ms: Option<f64>,
    pub sampler_runs_per_min: f64,
    pub mean_sampler_ms: Option<f64>,
    pub mean_system_cpu_busy_pct: Option<f64>,
}

#[derive(Default)]
struct WorkGroup {
    interval_seconds: f64,
    intervals: u64,
    draw_count: f64,
    draw_total_ms: f64,
    sampler_runs: f64,
    sampler_total_ms: f64,
    system_cpu_busy_sum: f64,
    system_cpu_busy_count: u64,
}

/// Load bucket label for a one-minute load average.
pub fn load_bucket(value: Option<f64>) -> &'static str {
    let Some(value) = value else {
        return "unknown";
    };
    if value < 8.0 {
        "<8"
    } else if value < 20.0 {
        "8-20"
    } else if value < 40.0 {
        "20-40"
    } else {
        ">40"
    }
}

/// The sorted element at ceil(fraction * n) - 1, clamped at zero.
pub fn percentile(values: &[f64], fraction: f64) -> f64 {
    let mut ordered = values.to_vec();
    ordered.sort_by(f64::total_cmp);
    let rank = (fraction * ordered.len() as f64).ceil() as usize;
    ordered[rank.saturating_sub(1)]
}

/// Median as Python's statistics.median: the mean of the two middle values when n is even.
pub fn median(values: &[f64]) -> f64 {
    let mut ordered = values.to_vec();
    ordered.sort_by(f64::total_cmp);
    let middle = ordered.len() / 2;
    if ordered.len() % 2 == 1 {
        ordered[middle]
    } else {
        (ordered[middle - 1] + ordered[middle]) / 2.0
    }
}

/// Copy the source database read-only, so the report never writes to it.
pub fn copy_database(source: &Path, destination: &Path) -> Result<()> {
    let original = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("opening {} read-only", source.display()))?;
    let mut copy = Connection::open(destination)?;
    let backup = rusqlite::backup::Backup::new(&original, &mut copy)?;
    backup.run_to_completion(i32::MAX, Duration::from_millis(250), None)?;
    Ok(())
}

/// Group minute rows by UTC hour, app version and load bucket, as the Python report did.
pub fn summarize(db: &Connection) -> Result<(Vec<StateSummary>, Vec<WorkSummary>)> {
    let mut statement = db.prepare("SELECT * FROM perf_minute ORDER BY wall_seconds")?;
    let columns: Vec<String> = statement.column_names().map(str::to_owned).collect();
    let has = |name: &str| columns.iter().any(|column| column == name);
    let mut grouped: BTreeMap<(i64, String, String, String), Vec<f64>> = BTreeMap::new();
    let mut work: BTreeMap<(i64, String, String), WorkGroup> = BTreeMap::new();
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let wall: f64 = row.get("wall_seconds")?;
        let version: String = row.get("app_version")?;
        let mut seconds = [0.0_f64; 5];
        for (index, (_, seconds_column, _)) in STATES.iter().enumerate() {
            seconds[index] = row.get(*seconds_column)?;
        }
        // The whole minute belongs to its start hour, including minutes that end on a boundary.
        let start = if has("interval_start_seconds") {
            row.get::<_, f64>("interval_start_seconds")?
        } else {
            wall - seconds.iter().sum::<f64>()
        };
        let hour = (start / 3600.0).floor() as i64;
        let load: Option<f64> = if has("mean_load_1m") {
            row.get("mean_load_1m")?
        } else {
            None
        };
        let bucket = load_bucket(load).to_owned();
        let elapsed = wall - start;
        if elapsed > 0.0 {
            let summary = work
                .entry((hour, version.clone(), bucket.clone()))
                .or_default();
            summary.interval_seconds += elapsed;
            summary.intervals += 1;
            summary.draw_count += row.get::<_, f64>("draw_count")?;
            summary.draw_total_ms += row.get::<_, f64>("draw_total_ms")?;
            summary.sampler_runs += row.get::<_, f64>("sampler_runs")?;
            summary.sampler_total_ms += row.get::<_, f64>("sampler_total_ms")?;
            if has("mean_system_cpu_busy_percent")
                && let Some(busy) = row.get::<_, Option<f64>>("mean_system_cpu_busy_percent")?
            {
                summary.system_cpu_busy_sum += busy;
                summary.system_cpu_busy_count += 1;
            }
        }
        for (index, (state, _, cpu_column)) in STATES.iter().enumerate() {
            let seconds = seconds[index];
            // A window hidden for a moment is no minute of its own: its share
            // of the CPU says nothing and would weigh as much as a whole one.
            if seconds < 1.0 {
                continue;
            }
            let cpu: f64 = row.get(*cpu_column)?;
            let percent = cpu * 100.0 / seconds;
            grouped
                .entry((hour, version.clone(), (*state).to_owned(), bucket.clone()))
                .or_default()
                .push(percent);
        }
    }
    let states = grouped
        .into_iter()
        .map(
            |((hour, version, state, load_bucket), values)| StateSummary {
                hour,
                version,
                state,
                load_bucket,
                minutes: values.len(),
                median_core_pct: median(&values),
                p90_core_pct: percentile(&values, 0.90),
                p95_core_pct: percentile(&values, 0.95),
            },
        )
        .collect();
    let intervals = work
        .into_iter()
        .map(|((hour, version, load_bucket), summary)| WorkSummary {
            hour,
            version,
            load_bucket,
            intervals: summary.intervals,
            draws_per_min: summary.draw_count * 60.0 / summary.interval_seconds,
            mean_draw_ms: (summary.draw_count != 0.0)
                .then(|| summary.draw_total_ms / summary.draw_count),
            sampler_runs_per_min: summary.sampler_runs * 60.0 / summary.interval_seconds,
            mean_sampler_ms: (summary.sampler_runs != 0.0)
                .then(|| summary.sampler_total_ms / summary.sampler_runs),
            mean_system_cpu_busy_pct: (summary.system_cpu_busy_count != 0)
                .then(|| summary.system_cpu_busy_sum / summary.system_cpu_busy_count as f64),
        })
        .collect();
    Ok((states, intervals))
}

/// The report text: the state table, a blank line, then the work table.
pub fn render(states: &[StateSummary], work: &[WorkSummary]) -> String {
    let mut out = String::new();
    out.push_str("hour_utc\tversion\tstate\tload_bucket\tminutes\tmedian_core_pct\tp90_core_pct\tp95_core_pct\n");
    for row in states {
        let _ = writeln!(
            out,
            "{}\t{}\t{}\t{}\t{}\t{:.3}\t{:.3}\t{:.3}",
            row.hour,
            row.version,
            row.state,
            row.load_bucket,
            row.minutes,
            row.median_core_pct,
            row.p90_core_pct,
            row.p95_core_pct,
        );
    }
    out.push_str("\nhour_utc\tversion\tload_bucket\tintervals\tdraws_per_min\tmean_draw_ms\tsampler_runs_per_min\tmean_sampler_ms\tmean_system_cpu_busy_pct\n");
    let fmt =
        |value: Option<f64>| value.map_or_else(|| "NA".to_owned(), |value| format!("{value:.3}"));
    for row in work {
        let _ = writeln!(
            out,
            "{}\t{}\t{}\t{}\t{:.3}\t{}\t{:.3}\t{}\t{}",
            row.hour,
            row.version,
            row.load_bucket,
            row.intervals,
            row.draws_per_min,
            fmt(row.mean_draw_ms),
            row.sampler_runs_per_min,
            fmt(row.mean_sampler_ms),
            fmt(row.mean_system_cpu_busy_pct),
        );
    }
    out
}

pub fn run(database: &Path) -> Result<ExitCode> {
    if !database.is_file() {
        eprintln!(
            "error: argument database: database does not exist: {}",
            database.display()
        );
        return Ok(ExitCode::from(2));
    }
    let scratch = tempfile::Builder::new()
        .prefix("gtop-perf-report-")
        .tempdir()?;
    let copy = scratch.path().join("perf.sqlite");
    copy_database(database, &copy)?;
    let db = Connection::open(&copy)?;
    let (states, work) = summarize(&db)?;
    print!("{}", render(&states, &work));
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCHEMA: &str = include_str!("../../gtop-model/src/perf_schema.sql");

    /// One minute row: 18 numbers in column order, the version, the start, and load and busy.
    struct Minute {
        nums: [f64; 18],
        version: &'static str,
        start: f64,
        load: Option<f64>,
        busy: Option<f64>,
    }

    fn minute(
        nums: [f64; 18],
        version: &'static str,
        start: f64,
        load: Option<f64>,
        busy: Option<f64>,
    ) -> Minute {
        Minute {
            nums,
            version,
            start,
            load,
            busy,
        }
    }

    fn database(rows: &[Minute]) -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(SCHEMA).unwrap();
        for row in rows {
            let n = &row.nums;
            db.execute(
                "INSERT INTO perf_minute (
                    wall_seconds, process_cpu_seconds, visible_seconds, occluded_seconds,
                    hidden_seconds, minimized_seconds, unknown_seconds, cpu_visible_seconds,
                    cpu_occluded_seconds, cpu_hidden_seconds, cpu_minimized_seconds,
                    cpu_unknown_seconds, draw_count, draw_total_ms, sampler_runs,
                    sampler_total_ms, history_write_ms, refresh_interval_seconds,
                    app_version, app_commit, mean_load_1m, mean_system_cpu_busy_percent,
                    interval_start_seconds
                ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,'a',?20,?21,?22)",
                rusqlite::params![
                    n[0], n[1], n[2], n[3], n[4], n[5], n[6], n[7], n[8], n[9], n[10], n[11],
                    n[12], n[13], n[14], n[15], n[16], n[17], row.version, row.load, row.busy, row.start,
                ],
            )
            .unwrap();
        }
        db
    }

    #[test]
    fn report_splits_state_and_version_by_utc_hour() {
        let db = database(&[
            minute(
                [
                    3660., 0.8, 30., 0., 30., 0., 0., 0.6, 0., 0.2, 0., 0., 2., 1., 1., 2., 0.1, 3.,
                ],
                "1.0",
                3600.,
                Some(10.),
                Some(30.),
            ),
            minute(
                [
                    3720., 1.6, 30., 0., 30., 0., 0., 1.2, 0., 0.4, 0., 0., 2., 1., 1., 2., 0.1, 3.,
                ],
                "1.0",
                3600.,
                Some(10.),
                Some(50.),
            ),
            minute(
                [
                    7260., 0.5, 60., 0., 0., 0., 0., 0.5, 0., 0., 0., 0., 2., 1., 1., 2., 0.1, 3.,
                ],
                "2.0",
                7200.,
                Some(4.),
                Some(20.),
            ),
        ]);
        let (states, work) = summarize(&db).unwrap();
        let hidden = &states[0];
        assert_eq!(
            (
                hidden.hour,
                hidden.version.as_str(),
                hidden.state.as_str(),
                hidden.load_bucket.as_str()
            ),
            (1, "1.0", "hidden", "8-20")
        );
        assert_eq!(
            (
                hidden.minutes,
                hidden.median_core_pct,
                hidden.p90_core_pct,
                hidden.p95_core_pct
            ),
            (2, 1.0, 1.3333333333333333, 1.3333333333333333)
        );
        assert_eq!(
            (
                work[0].draws_per_min,
                work[0].mean_draw_ms,
                work[0].sampler_runs_per_min,
                work[0].mean_sampler_ms
            ),
            (4.0 / 3.0, Some(0.5), 2.0 / 3.0, Some(2.0))
        );
        assert_eq!(work[0].mean_system_cpu_busy_pct, Some(40.));
        let visible: Vec<&StateSummary> = states
            .iter()
            .filter(|row| row.version == "1.0" && row.state == "visible")
            .collect();
        assert_eq!(
            (
                visible[0].median_core_pct,
                visible[0].p90_core_pct,
                visible[0].p95_core_pct
            ),
            (3.0, 4.0, 4.0)
        );
        assert_eq!(states.iter().filter(|row| row.hour == 2).count(), 1);
        assert_eq!(work.iter().filter(|row| row.hour == 2).count(), 1);
    }

    #[test]
    fn boundary_ending_and_crossing_minutes_use_start_hour() {
        let db = database(&[
            minute(
                [
                    3600., 6., 60., 0., 0., 0., 0., 6., 0., 0., 0., 0., 0., 0., 0., 0., 0., 3.,
                ],
                "1",
                3540.,
                None,
                None,
            ),
            minute(
                [
                    3630., 6., 60., 0., 0., 0., 0., 6., 0., 0., 0., 0., 0., 0., 0., 0., 0., 3.,
                ],
                "1",
                3570.,
                None,
                None,
            ),
        ]);
        let (states, work) = summarize(&db).unwrap();
        assert_eq!(
            (
                states[0].hour,
                states[0].version.as_str(),
                states[0].state.as_str(),
                states[0].load_bucket.as_str()
            ),
            (0, "1", "visible", "unknown")
        );
        assert_eq!(
            (
                states[0].minutes,
                states[0].median_core_pct,
                states[0].p90_core_pct,
                states[0].p95_core_pct
            ),
            (2, 10., 10., 10.)
        );
        assert_eq!(
            (
                work[0].draws_per_min,
                work[0].mean_draw_ms,
                work[0].sampler_runs_per_min,
                work[0].mean_sampler_ms
            ),
            (0., None, 0., None)
        );
        assert_eq!(work[0].mean_system_cpu_busy_pct, None);
    }

    #[test]
    fn rates_use_summed_interval_seconds() {
        let db = database(&[
            minute(
                [
                    3660., 1., 60., 0., 0., 0., 0., 0.6, 0., 0., 0., 0., 120., 600., 20., 400., 0.,
                    3.,
                ],
                "1.0",
                3600.,
                Some(10.),
                Some(50.),
            ),
            minute(
                [
                    3780., 1., 120., 0., 0., 0., 0., 0.6, 0., 0., 0., 0., 120., 600., 40., 800.,
                    0., 3.,
                ],
                "1.0",
                3660.,
                Some(10.),
                Some(50.),
            ),
        ]);
        let (_, work) = summarize(&db).unwrap();
        assert_eq!(work[0].intervals, 2);
        assert_eq!(work[0].draws_per_min, 80.);
        assert_eq!(work[0].sampler_runs_per_min, 20.);
    }

    #[test]
    fn whole_interval_work_is_reported_once_without_state() {
        let db = database(&[minute(
            [
                3660., 1., 30., 0., 30., 0., 0., 0.6, 0., 0.4, 0., 0., 120., 600., 20., 400., 0.,
                3.,
            ],
            "1.0",
            3600.,
            Some(10.),
            Some(50.),
        )]);
        let (states, work) = summarize(&db).unwrap();
        let text = render(&states, &work);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[1..3],
            [
                "1\t1.0\thidden\t8-20\t1\t1.333\t1.333\t1.333",
                "1\t1.0\tvisible\t8-20\t1\t2.000\t2.000\t2.000",
            ]
        );
        assert_eq!(
            lines[4],
            "hour_utc\tversion\tload_bucket\tintervals\tdraws_per_min\tmean_draw_ms\tsampler_runs_per_min\tmean_sampler_ms\tmean_system_cpu_busy_pct"
        );
        assert_eq!(
            lines[5],
            "1\t1.0\t8-20\t1\t120.000\t5.000\t20.000\t20.000\t50.000"
        );
    }

    #[test]
    fn load_bucket_edges() {
        let values = [None, Some(7.9), Some(8.), Some(20.), Some(40.)];
        let labels: Vec<&str> = values.iter().map(|value| load_bucket(*value)).collect();
        assert_eq!(labels, ["unknown", "<8", "8-20", "20-40", ">40"]);
    }

    #[test]
    fn report_prints_load_and_performance_columns() {
        let db = database(&[minute(
            [
                3660., 1., 60., 0., 0., 0., 0., 0.6, 0., 0., 0., 0., 30., 90., 60., 120., 0., 3.,
            ],
            "1",
            3600.,
            Some(25.),
            Some(60.),
        )]);
        let (states, work) = summarize(&db).unwrap();
        assert_eq!(
            render(&states, &work).lines().collect::<Vec<_>>(),
            [
                "hour_utc\tversion\tstate\tload_bucket\tminutes\tmedian_core_pct\tp90_core_pct\tp95_core_pct",
                "1\t1\tvisible\t20-40\t1\t1.000\t1.000\t1.000",
                "",
                "hour_utc\tversion\tload_bucket\tintervals\tdraws_per_min\tmean_draw_ms\tsampler_runs_per_min\tmean_sampler_ms\tmean_system_cpu_busy_pct",
                "1\t1\t20-40\t1\t30.000\t3.000\t60.000\t2.000\t60.000",
            ]
        );
    }
}

//! Check a replayed history database against the fixture it came from.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use rusqlite::types::Value as SqlValue;
use serde_json::{Value, json};

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Dense,
    Sparse,
}

impl clap::ValueEnum for Mode {
    fn value_variants<'a>() -> &'a [Self] {
        &[Mode::Dense, Mode::Sparse]
    }

    fn to_possible_value(&self) -> Option<clap::builder::PossibleValue> {
        Some(match self {
            Mode::Dense => clap::builder::PossibleValue::new("dense"),
            Mode::Sparse => clap::builder::PossibleValue::new("sparse"),
        })
    }
}

pub struct Args {
    /// dense replays one fixture day for 1440 minutes; sparse replays the fixture as recorded.
    pub mode: Mode,
    /// Fixture JSON.
    pub input: PathBuf,
    /// Directory that holds history.sqlite from the replay.
    pub directory: PathBuf,
    /// Number of days to replay.
    pub days: i64,
    /// Seed database for an incremental audit.
    pub seed: Option<PathBuf>,
}

impl Args {
    /// Adds the positionals and the seed flag of the history-audit task.
    pub fn augment(command: clap::Command) -> clap::Command {
        command
            .arg(
                clap::Arg::new("mode")
                    .value_name("MODE")
                    .help("dense replays one fixture day for 1440 minutes; sparse replays the fixture as recorded")
                    .required(true)
                    .value_parser(clap::value_parser!(Mode)),
            )
            .arg(crate::positional_path("input", "INPUT", "Fixture JSON"))
            .arg(crate::positional_path("directory", "DIRECTORY", "Directory that holds history.sqlite from the replay"))
            .arg(
                clap::Arg::new("days")
                    .value_name("DAYS")
                    .help("Number of days to replay")
                    .required(true)
                    .value_parser(clap::value_parser!(i64)),
            )
            .arg(
                clap::Arg::new("seed")
                    .long("seed")
                    .value_name("SEED")
                    .help("Seed database for an incremental audit")
                    .value_parser(clap::value_parser!(PathBuf)),
            )
    }

    /// Reads the parsed positionals and the seed flag back into the struct.
    pub fn from_matches(matches: &clap::ArgMatches) -> Self {
        Self {
            mode: crate::arg_value(matches, "mode"),
            input: crate::arg_value(matches, "input"),
            directory: crate::arg_value(matches, "directory"),
            days: crate::arg_value(matches, "days"),
            seed: matches.get_one::<PathBuf>("seed").cloned(),
        }
    }
}

/// One fixture minute: its CPU and GPU totals, and per process (cpu, gpu, peak memory, peak cpu).
struct Bucket {
    minute: i64,
    seconds: f64,
    processes: Vec<(String, [f64; 4])>,
}

fn close(a: f64, b: f64, relative: f64) -> bool {
    (a - b).abs() <= relative * b.abs().max(1.0)
}

/// Decode a presence blob: LEB128 deltas over sorted ids. Each id must be new.
pub fn decode_presence(blob: &[u8]) -> Result<HashSet<i64>> {
    let mut previous: i64 = 0;
    let mut delta: i64 = 0;
    let mut shift: u32 = 0;
    let mut ids = HashSet::new();
    for &byte in blob {
        ensure!(shift < 56, "presence delta is too long");
        delta |= i64::from(byte & 127) << shift;
        if byte < 128 {
            previous += delta;
            ensure!(ids.insert(previous), "duplicate presence id {previous}");
            delta = 0;
            shift = 0;
        } else {
            shift += 7;
        }
    }
    ensure!(shift == 0, "presence blob ends in the middle of a value");
    Ok(ids)
}

fn parse_fixture(input: &Path) -> Result<(Vec<Bucket>, i64)> {
    let fixture: Value = serde_json::from_slice(&fs::read(input)?)?;
    let buckets = fixture["buckets"]
        .as_array()
        .context("fixture has no buckets")?;
    let mut parsed = Vec::new();
    for bucket in buckets {
        let processes = bucket["processes"]
            .as_object()
            .context("bucket processes")?
            .iter()
            .map(|(name, process)| {
                let field = |key: &str| process[key].as_f64().unwrap_or_default();
                (
                    name.clone(),
                    [
                        field("cpu_seconds"),
                        field("gpu_seconds"),
                        field("peak_memory"),
                        field("peak_cpu"),
                    ],
                )
            })
            .collect();
        parsed.push(Bucket {
            minute: bucket["minute"].as_i64().context("bucket minute")?,
            seconds: bucket["seconds"].as_f64().context("bucket seconds")?,
            processes,
        });
    }
    let first = parsed.first().context("fixture has no buckets")?.minute;
    Ok((parsed, first))
}

pub fn run(args: &Args) -> Result<()> {
    let (source, first) = parse_fixture(&args.input)?;
    let mut anchor: i64 = 100_800;
    let seed = match &args.seed {
        Some(path) => Some(open_read_only(&resolve(path)?)?),
        None => None,
    };
    if let Some(seed) = &seed {
        let latest: Option<i64> = seed.query_row(
            "SELECT MAX(minute) FROM system WHERE resolution=1",
            [],
            |row| row.get(0),
        )?;
        anchor = latest.context("seed has no fine minutes")? + 1;
    }
    let last_offset = source
        .last()
        .map(|bucket| bucket.minute - first)
        .unwrap_or_default();
    let now = anchor
        + (args.days - 1) * 1440
        + if args.mode == Mode::Dense {
            1439
        } else {
            last_offset
        };
    let cutoff = (now - 7 * 1440).div_euclid(10) * 10;
    let expired = (now - 30 * 1440).div_euclid(10) * 10;
    // (offset, seconds, cpu, gpu) for each minute of one replayed day.
    let weights: Vec<(i64, f64, f64, f64)> = if args.mode == Mode::Dense {
        let first_bucket = &source[0];
        let cpu: f64 = first_bucket
            .processes
            .iter()
            .map(|(_, values)| values[0])
            .sum();
        let gpu: f64 = first_bucket
            .processes
            .iter()
            .map(|(_, values)| values[1])
            .sum();
        (0..1440).map(|offset| (offset, 60.0, cpu, gpu)).collect()
    } else {
        source
            .iter()
            .map(|bucket| {
                let cpu: f64 = bucket.processes.iter().map(|(_, values)| values[0]).sum();
                let gpu: f64 = bucket.processes.iter().map(|(_, values)| values[1]).sum();
                (bucket.minute - first, bucket.seconds, cpu, gpu)
            })
            .collect()
    };
    let mut expected = [0.0_f64; 4];
    let mut fine: i64 = 0;
    let mut coarse: BTreeSet<i64> = BTreeSet::new();
    if let Some(seed) = &seed {
        let (recorded, seconds): (f64, f64) = seed.query_row(
            "SELECT COALESCE(SUM(recorded),0),COALESCE(SUM(seconds),0) FROM system WHERE resolution IN (1,10) AND minute>=?1",
            [expired],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let (cpu, gpu): (f64, f64) = seed.query_row(
            "SELECT TOTAL(cpu_seconds),TOTAL(gpu_seconds) FROM process WHERE resolution IN (1,10) AND minute>=?1",
            [expired],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        expected = [recorded, seconds, cpu, gpu];
        fine = seed.query_row(
            "SELECT COUNT(*) FROM system WHERE resolution=1 AND minute>=?1",
            [cutoff],
            |row| row.get(0),
        )?;
        let mut statement = seed.prepare(
            "SELECT DISTINCT minute/10*10 FROM system WHERE resolution IN (1,10) AND minute>=?1 AND minute<?2",
        )?;
        for row in statement.query_map([expired, cutoff], |row| row.get::<_, i64>(0))? {
            coarse.insert(row?);
        }
    }
    for day in 0..args.days {
        for &(offset, seconds, cpu, gpu) in &weights {
            let minute = anchor + day * 1440 + offset;
            if minute < expired {
                continue;
            }
            expected[0] += 1.0;
            expected[1] += seconds;
            expected[2] += cpu;
            expected[3] += gpu;
            if minute >= cutoff {
                fine += 1;
            } else {
                coarse.insert(minute.div_euclid(10) * 10);
            }
        }
    }

    let path = resolve(&args.directory.join("history.sqlite"))?;
    let db = open_read_only(&path)?;
    let integrity: String = db.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    ensure!(integrity == "ok", "integrity_check returned {integrity}");
    let (recorded_sql, seconds_sql): (SqlValue, f64) = db.query_row(
        "SELECT SUM(recorded),SUM(seconds) FROM system WHERE resolution IN (1,10)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let (cpu_actual, gpu_actual): (f64, f64) = db.query_row(
        "SELECT TOTAL(cpu_seconds),TOTAL(gpu_seconds) FROM process WHERE resolution IN (1,10)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let recorded_actual = match &recorded_sql {
        SqlValue::Integer(number) => *number as f64,
        SqlValue::Real(number) => *number,
        _ => 0.0,
    };
    let actual = [recorded_actual, seconds_sql, cpu_actual, gpu_actual];
    for (a, b) in actual.iter().zip(expected.iter()) {
        ensure!(
            close(*a, *b, 1e-8),
            "replayed totals {actual:?} differ from expected {expected:?}"
        );
    }
    let fine_rows: i64 = db.query_row(
        "SELECT COUNT(*) FROM system WHERE resolution=1",
        [],
        |row| row.get(0),
    )?;
    ensure!(fine_rows == fine, "fine minute count {fine_rows} != {fine}");
    let coarse_rows: i64 = db.query_row(
        "SELECT COUNT(*) FROM system WHERE resolution=10",
        [],
        |row| row.get(0),
    )?;
    ensure!(
        coarse_rows == coarse.len() as i64,
        "coarse bin count {coarse_rows} != {}",
        coarse.len()
    );

    let mut hours: HashMap<(i64, i64), (f64, f64, SqlValue, SqlValue)> = HashMap::new();
    let mut statement = db.prepare("SELECT minute,name_id,cpu_seconds,gpu_seconds,peak_memory,peak_cpu FROM process WHERE resolution=60")?;
    for row in statement.query_map([], |row| {
        Ok((
            (row.get(0)?, row.get(1)?),
            (row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?),
        ))
    })? {
        let (key, (cpu, gpu, memory, peak)) = row?;
        hours.insert(key, (cpu, gpu, memory, peak));
    }
    let mut groups = Vec::new();
    let mut statement = db.prepare(
        "SELECT minute/60*60,name_id,TOTAL(cpu_seconds),TOTAL(gpu_seconds),MAX(peak_memory),MAX(peak_cpu) FROM process WHERE resolution=1 GROUP BY minute/60,name_id",
    )?;
    for row in statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, f64>(2)?,
            row.get::<_, f64>(3)?,
            row.get::<_, SqlValue>(4)?,
            row.get::<_, SqlValue>(5)?,
        ))
    })? {
        groups.push(row?);
    }
    ensure!(
        groups.len() == hours.len(),
        "hourly group count {} != {}",
        groups.len(),
        hours.len()
    );
    for (minute, name, cpu, gpu, memory, peak) in &groups {
        let Some((hour_cpu, hour_gpu, hour_memory, hour_peak)) = hours.get(&(*minute, *name))
        else {
            anyhow::bail!("no hourly row for minute {minute} name {name}");
        };
        ensure!(
            close(*hour_cpu, *cpu, 1e-8) && close(*hour_gpu, *gpu, 1e-8),
            "hourly totals differ at {minute}"
        );
        ensure!(
            hour_memory == memory && hour_peak == peak,
            "hourly maxima differ at {minute}"
        );
    }

    let mut presence: HashMap<(i64, i64), HashSet<i64>> = HashMap::new();
    let mut statement = db.prepare("SELECT resolution,minute,ids FROM presence")?;
    for row in statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, Vec<u8>>(2)?,
        ))
    })? {
        let (resolution, minute, blob) = row?;
        presence.insert((resolution, minute), decode_presence(&blob)?);
    }
    let mut expected_hourly: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
    for (&(resolution, minute), ids) in &presence {
        if resolution == 1 {
            expected_hourly
                .entry(minute / 60 * 60)
                .or_default()
                .extend(ids.iter().copied());
        }
    }
    for &(minute, name) in hours.keys() {
        if let Some(ids) = expected_hourly.get_mut(&minute) {
            ids.remove(&name);
        }
    }
    let expected_nonzero: BTreeMap<i64, BTreeSet<i64>> = expected_hourly
        .into_iter()
        .filter(|(_, ids)| !ids.is_empty())
        .collect();
    let actual_hourly: BTreeMap<i64, BTreeSet<i64>> = presence
        .iter()
        .filter(|((resolution, _), ids)| *resolution == 60 && !ids.is_empty())
        .map(|((_, minute), ids)| (*minute, ids.iter().copied().collect()))
        .collect();
    ensure!(
        expected_nonzero == actual_hourly,
        "hourly presence sets differ"
    );

    let mut name_ids: HashMap<String, i64> = HashMap::new();
    let mut statement = db.prepare("SELECT name,id FROM names")?;
    for row in statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })? {
        let (name, id) = row?;
        name_ids.insert(name, id);
    }
    let latest_minutes: Vec<i64> = {
        let mut statement = db.prepare(
            "SELECT minute FROM system WHERE resolution=1 AND minute>=?1 ORDER BY minute LIMIT 3",
        )?;
        let rows = statement.query_map([anchor], |row| row.get::<_, i64>(0))?;
        rows.collect::<std::result::Result<_, _>>()?
    };
    for minute in latest_minutes {
        let original = if args.mode == Mode::Dense {
            &source[0]
        } else {
            let wanted = (minute - anchor).rem_euclid(1440);
            source
                .iter()
                .find(|bucket| bucket.minute - first == wanted)
                .context("no fixture minute for this replay minute")?
        };
        let mut rows: HashMap<String, [f64; 4]> = HashMap::new();
        let mut statement = db.prepare(
            "SELECT n.name,p.cpu_seconds,p.gpu_seconds,p.peak_memory,p.peak_cpu FROM process p JOIN names n ON n.id=p.name_id WHERE p.resolution=1 AND p.minute=?1",
        )?;
        for row in statement.query_map([minute], |row| {
            Ok((
                row.get::<_, String>(0)?,
                [
                    row.get::<_, f64>(1)?,
                    row.get::<_, f64>(2)?,
                    row.get::<_, f64>(3)?,
                    row.get::<_, f64>(4)?,
                ],
            ))
        })? {
            let (name, values) = row?;
            rows.insert(name, values);
        }
        let present = presence.get(&(1, minute));
        for (name, _) in &original.processes {
            let id = *name_ids
                .get(name)
                .with_context(|| format!("no id for {name}"))?;
            if present.is_some_and(|ids| ids.contains(&id)) {
                rows.insert(name.clone(), [0.0, 0.0, 0.0, 0.0]);
            }
        }
        let row_names: BTreeSet<&String> = rows.keys().collect();
        let original_names: BTreeSet<&String> =
            original.processes.iter().map(|(name, _)| name).collect();
        ensure!(
            row_names == original_names,
            "process names differ at minute {minute}"
        );
        for (name, values) in &original.processes {
            let replayed = rows[name];
            for (a, b) in replayed.iter().zip(values.iter()) {
                ensure!(
                    close(*a, *b, 1e-6),
                    "process {name} differs at minute {minute}"
                );
            }
        }
    }

    let wal = PathBuf::from(format!("{}-wal", path.display()));
    let free_pages: i64 = db.query_row("PRAGMA freelist_count", [], |row| row.get(0))?;
    let report = json!({
        "mode": match args.mode { Mode::Dense => "dense", Mode::Sparse => "sparse" },
        "days": args.days,
        "seed": args.seed.as_ref().map(|path| path.display().to_string()),
        "n": 1,
        "bytes": fs::metadata(&path)?.len(),
        "wal_bytes": fs::metadata(&wal).map(|meta| meta.len()).unwrap_or(0),
        "free_pages": free_pages,
        "recorded_minutes": sql_json(recorded_sql),
        "seconds": seconds_sql,
        "cpu_work": cpu_actual,
        "gpu_work": gpu_actual,
        "fine_minutes": fine,
        "coarse_bins": coarse.len(),
        "hourly_nonzero_rows": hours.len(),
        "hourly_presence_bins": actual_hourly.len(),
        "errors": 0,
        "integrity": "ok",
    });
    fs::write(
        args.directory.join("audit.json"),
        pretty_with_newline(&report)?,
    )?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_sorted_varint_deltas() {
        // ids 3, 130, 131: deltas 3, 127, 1
        let ids = decode_presence(&[3, 127, 1]).unwrap();
        assert_eq!(ids, HashSet::from([3, 130, 131]));
    }

    #[test]
    fn rejects_a_truncated_value() {
        assert!(decode_presence(&[0x80]).is_err());
    }
}

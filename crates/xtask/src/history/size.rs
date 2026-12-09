//! Repeat a copied day 30 times, run the production retention, and report sizes.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use rusqlite::Connection;
use serde_json::{Value, json};

use super::*;

pub fn run(root: &Path, input: &Path, seed: &Path, output: &Path) -> Result<()> {
    fs::create_dir_all(output)?;
    let path = output.join("history.sqlite");
    ensure_fresh(&path)?;
    copy_database(&seed.join("history.sqlite"), &path)?;
    let (original_system, original_process) = synthesize(&path)?;
    let anchor: i64 = {
        let db = Connection::open(&path)?;
        db.query_row("SELECT MAX(minute) FROM system", [], |row| row.get(0))?
    };
    let retained = proc::checked_stdout(
        std::process::Command::new(bench_binary(root))
            .arg("retain")
            .arg(resolve(input)?)
            .arg(resolve(output)?)
            .arg(anchor.to_string()),
    )?;
    ensure!(
        truthy(serde_json::from_str::<Value>(&retained)?.get("retained")),
        "retention did not finish"
    );

    let db = Connection::open(&path)?;
    let mut counts = serde_json::Map::new();
    for resolution in [1_i64, 10, 60] {
        let system: (i64, SqlNumber, SqlNumber) = db.query_row(
            "SELECT COUNT(*),COALESCE(SUM(recorded),0),COALESCE(SUM(seconds),0) FROM system WHERE resolution=?1",
            [resolution],
            |row| Ok((row.get(0)?, SqlNumber::from(row.get::<_, rusqlite::types::Value>(1)?), SqlNumber::from(row.get::<_, rusqlite::types::Value>(2)?))),
        )?;
        let process: (i64, SqlNumber, SqlNumber) = db.query_row(
            "SELECT COUNT(*),COALESCE(SUM(cpu_seconds),0),COALESCE(SUM(gpu_seconds),0) FROM process WHERE resolution=?1",
            [resolution],
            |row| Ok((row.get(0)?, SqlNumber::from(row.get::<_, rusqlite::types::Value>(1)?), SqlNumber::from(row.get::<_, rusqlite::types::Value>(2)?))),
        )?;
        counts.insert(
            resolution.to_string(),
            json!({
                "system": [system.0, system.1.json(), system.2.json()],
                "process": [process.0, process.1.json(), process.2.json()],
            }),
        );
    }
    let minute_sum =
        |resolution: &str| counts[resolution]["system"][1].as_f64().unwrap_or_default();
    let actual_minutes = minute_sum("1") + minute_sum("10");
    ensure!(
        actual_minutes == original_system.0 as f64 * 30.0,
        "replayed minutes {actual_minutes} != 30 days"
    );
    for (index, expected_base) in [(1_usize, original_process.1), (2, original_process.2)] {
        let expected = expected_base * 30.0;
        let actual = counts["1"]["process"][index].as_f64().unwrap_or_default()
            + counts["10"]["process"][index].as_f64().unwrap_or_default();
        ensure!(
            (actual - expected).abs() <= expected.abs() * 1e-8,
            "process totals differ: {actual} != {expected}"
        );
    }
    let integrity: String = db.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    ensure!(integrity == "ok", "integrity_check returned {integrity}");
    checkpoint(&db)?;
    let before = sizes(&db, &path)?;
    db.execute_batch("VACUUM")?;
    checkpoint(&db)?;
    let after = sizes(&db, &path)?;
    let sidecar = |suffix: &str| -> u64 {
        let sidecar_path = PathBuf::from(format!("{}{suffix}", path.display()));
        fs::metadata(sidecar_path)
            .map(|meta| meta.len())
            .unwrap_or(0)
    };
    let report = json!({
        "days": 30,
        "n": 1,
        "copied_fixture": resolve(input)?.display().to_string(),
        "repeated_day": true,
        "continuous_uptime": false,
        "replays_individual_minute_commits": false,
        "counts": counts,
        "before_vacuum": before,
        "after_vacuum": after,
        "sidecars": {"-wal": sidecar("-wal"), "-shm": sidecar("-shm")},
        "verified": true,
    });
    fs::write(output.join("size.json"), pretty_with_newline(&report)?)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

/// A SQLite number that keeps its integer or real type for the report.
#[derive(Clone, Copy)]
pub struct SqlNumber(f64, bool);

impl SqlNumber {
    fn json(self) -> Value {
        if self.1 {
            json!(self.0 as i64)
        } else {
            json!(self.0)
        }
    }
}

impl From<rusqlite::types::Value> for SqlNumber {
    fn from(value: rusqlite::types::Value) -> Self {
        match value {
            rusqlite::types::Value::Integer(number) => SqlNumber(number as f64, true),
            rusqlite::types::Value::Real(number) => SqlNumber(number, false),
            _ => SqlNumber(0.0, false),
        }
    }
}

/// Seed totals: (minutes, seconds) of the system rows, and (rows, cpu, gpu) of the process rows.
type SeedTotals = ((i64, f64), (i64, f64, f64));

/// Copy the seed's fine rows over 29 more days, with a per-day shift, and record the seed totals.
fn synthesize(path: &Path) -> Result<SeedTotals> {
    let db = Connection::open(path)?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")?;
    db.execute_batch(
        "CREATE TEMP TABLE seed_system AS SELECT * FROM system WHERE resolution=1;
         CREATE TEMP TABLE seed_process AS SELECT * FROM process WHERE resolution=1;
         CREATE TEMP TABLE seed_presence AS SELECT * FROM presence WHERE resolution=1;",
    )?;
    let original_system: (i64, f64) =
        db.query_row("SELECT COUNT(*),SUM(seconds) FROM seed_system", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
    let original_process: (i64, f64, f64) = db.query_row(
        "SELECT COUNT(*),SUM(cpu_seconds),SUM(gpu_seconds) FROM seed_process",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    db.execute_batch(
        "DELETE FROM process WHERE resolution<>1;
         DELETE FROM system WHERE resolution<>1;
         DELETE FROM presence WHERE resolution<>1;
         DELETE FROM rollup_meta;
         UPDATE meta SET compacted_before=0;",
    )?;
    for day in 1..30_i64 {
        let shift = day * 1440;
        db.execute(
            "INSERT INTO system SELECT resolution,minute-?1,recorded,seconds,cpu,memory,gpu,gpu_seconds,temperature,temp_seconds,peak_cpu,peak_memory,peak_gpu,peak_temp FROM seed_system",
            [shift],
        )?;
        db.execute("INSERT INTO process SELECT resolution,minute-?1,name_id,cpu_seconds,gpu_seconds,peak_memory,peak_cpu FROM seed_process", [shift])?;
        db.execute(
            "INSERT INTO presence SELECT resolution,minute-?1,ids FROM seed_presence",
            [shift],
        )?;
        println!("synthesized day {}", day + 1);
        use std::io::Write;
        std::io::stdout().flush()?;
    }
    Ok((
        original_system,
        (original_process.0, original_process.1, original_process.2),
    ))
}

fn checkpoint(db: &Connection) -> Result<()> {
    db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    Ok(())
}

fn sizes(db: &Connection, path: &Path) -> Result<Value> {
    let meta = fs::metadata(path).context("reading the database size")?;
    let free_pages: i64 = db.query_row("PRAGMA freelist_count", [], |row| row.get(0))?;
    Ok(json!({
        "bytes": meta.len(),
        "allocated_bytes": meta.blocks() * 512,
        "free_pages": free_pages,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_and_real_sums_keep_their_type() {
        assert_eq!(
            SqlNumber::from(rusqlite::types::Value::Integer(7)).json(),
            json!(7)
        );
        assert_eq!(
            SqlNumber::from(rusqlite::types::Value::Real(7.5)).json(),
            json!(7.5)
        );
    }
}

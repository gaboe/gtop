//! Compare storage layouts for the history database.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Result, ensure};
use rusqlite::Connection;
use serde_json::{Value, json};

use super::*;

/// (label, drop all-zero rows and store presence, integer memory, no name index, page size, incremental vacuum)
const VARIANTS: [(&str, bool, bool, bool, u32, bool); 6] = [
    ("numeric_affinity", false, false, false, 4096, false),
    ("no_name_index", false, false, true, 4096, false),
    ("zero_presence", true, false, true, 4096, false),
    ("integer_memory", true, true, true, 4096, false),
    ("page8192", true, true, true, 8192, true),
    ("page16384", true, true, true, 16384, true),
];

const ZERO: &str = "cpu_seconds=0 AND gpu_seconds=0 AND peak_memory=0 AND peak_cpu=0";

/// Varint delta encoding of sorted ids, as the presence aggregate wrote it.
pub fn encode_presence(ids: &mut [i64]) -> Vec<u8> {
    ids.sort_unstable();
    let mut out = Vec::new();
    let mut previous = 0_i64;
    for &value in ids.iter() {
        let mut delta = value - previous;
        previous = value;
        while delta >= 128 {
            out.push(((delta & 127) | 128) as u8);
            delta >>= 7;
        }
        out.push(delta as u8);
    }
    out
}

pub fn run(source: &Path, output: &Path) -> Result<()> {
    ensure!(
        !output.exists(),
        "output directory already exists: {}",
        output.display()
    );
    fs::create_dir_all(output)?;
    let original_path = output.join("original.sqlite");
    let source_db = open_read_only(&resolve(source)?)?;
    let mut original = Connection::open(&original_path)?;
    rusqlite::backup::Backup::new(&source_db, &mut original)?.run_to_completion(
        i32::MAX,
        std::time::Duration::from_millis(250),
        None,
    )?;
    original.execute_batch("VACUUM")?;
    drop(original);
    let mut reports = vec![json!({
        "variant": "original",
        "bytes": fs::metadata(&original_path)?.len(),
        "source_bytes": fs::metadata(source)?.len(),
        "errors": 0,
    })];
    for (label, zeros, memory, no_index, page_size, incremental) in VARIANTS {
        let path = output.join(format!("{label}.sqlite"));
        let report = build_variant(
            source,
            &path,
            label,
            zeros,
            memory,
            no_index,
            page_size,
            incremental,
        )?;
        reports.push(report.clone());
        fs::write(
            output.join("summary.json"),
            pretty_with_newline(&Value::Array(reports.clone()))?,
        )?;
        println!("{}", serde_json::to_string(&report)?);
        use std::io::Write;
        std::io::stdout().flush()?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn build_variant(
    source: &Path,
    path: &Path,
    label: &str,
    zeros: bool,
    memory: bool,
    no_index: bool,
    page_size: u32,
    incremental: bool,
) -> Result<Value> {
    let source_path = resolve(source)?;
    let db = Connection::open(path)?;
    db.execute_batch(&format!(
        "PRAGMA page_size={page_size}; PRAGMA auto_vacuum={};",
        if incremental { 2 } else { 0 }
    ))?;
    db.execute(
        "ATTACH DATABASE ?1 AS source",
        [source_path.display().to_string()],
    )?;
    let tables: Vec<(String, String)> = {
        let mut statement = db.prepare("SELECT name,sql FROM source.sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect::<std::result::Result<_, _>>()?
    };
    let decoded_memory = "CASE WHEN peak_memory>=0 THEN peak_memory*1024 ELSE -peak_memory END";
    let stored_memory = "CASE WHEN peak_memory%1024=0 THEN peak_memory/1024 ELSE -peak_memory END";
    for (name, sql) in &tables {
        let create = if name == "process" {
            sql.replace(" REAL", " NUMERIC")
        } else {
            sql.clone()
        };
        db.execute_batch(&create)?;
        if name == "process" {
            let condition = if zeros {
                format!("NOT({ZERO})")
            } else {
                "1".to_owned()
            };
            let memory_expression = if memory { stored_memory } else { "peak_memory" };
            db.execute_batch(&format!(
                "INSERT INTO process SELECT resolution,minute,name_id,cpu_seconds,gpu_seconds,{memory_expression},peak_cpu FROM source.process WHERE {condition}"
            ))?;
        } else {
            db.execute_batch(&format!(
                "INSERT INTO \"{name}\" SELECT * FROM source.\"{name}\""
            ))?;
        }
    }
    let mut presence_count = 0_u64;
    if zeros {
        db.execute_batch("CREATE TABLE presence(resolution INTEGER, minute INTEGER, ids BLOB, PRIMARY KEY(resolution,minute)) WITHOUT ROWID")?;
        let mut groups: BTreeMap<(i64, i64), Vec<i64>> = BTreeMap::new();
        let mut statement = db.prepare(&format!(
            "SELECT resolution,minute,name_id FROM source.process WHERE {ZERO}"
        ))?;
        for row in statement.query_map([], |row| {
            Ok((
                (row.get::<_, i64>(0)?, row.get::<_, i64>(1)?),
                row.get::<_, i64>(2)?,
            ))
        })? {
            let (key, name_id) = row?;
            groups.entry(key).or_default().push(name_id);
        }
        drop(statement);
        for ((resolution, minute), mut ids) in groups {
            let blob = encode_presence(&mut ids);
            presence_count += blob.iter().filter(|byte| **byte < 128).count() as u64;
            db.execute(
                "INSERT INTO presence(resolution,minute,ids) VALUES (?1,?2,?3)",
                rusqlite::params![resolution, minute, blob],
            )?;
        }
    }
    if !no_index {
        db.execute_batch("CREATE INDEX process_name_minute ON process(name_id,resolution,minute)")?;
    }
    db.execute_batch("VACUUM")?;
    let integrity: String = db.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    ensure!(integrity == "ok", "integrity_check returned {integrity}");

    let original: (i64, f64, f64, f64, f64) = db.query_row(
        "SELECT COUNT(*),SUM(cpu_seconds),SUM(gpu_seconds),MAX(peak_memory),MAX(peak_cpu) FROM source.process",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
    )?;
    let actual_memory = if memory {
        decoded_memory
    } else {
        "peak_memory"
    };
    let actual: (i64, f64, f64, f64, f64) = db.query_row(
        &format!("SELECT COUNT(*),SUM(cpu_seconds),SUM(gpu_seconds),MAX({actual_memory}),MAX(peak_cpu) FROM process"),
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
    )?;
    let source_filter = if zeros {
        format!("WHERE NOT({ZERO})")
    } else {
        String::new()
    };
    let columns = "resolution,minute,name_id,cpu_seconds,gpu_seconds,peak_memory,peak_cpu";
    let expected_rows = format!("SELECT {columns} FROM source.process {source_filter}");
    let actual_rows = format!(
        "SELECT resolution,minute,name_id,cpu_seconds,gpu_seconds,{actual_memory},peak_cpu FROM process"
    );
    let missing: i64 = db.query_row(
        &format!("SELECT COUNT(*) FROM ({expected_rows} EXCEPT {actual_rows})"),
        [],
        |row| row.get(0),
    )?;
    let extra: i64 = db.query_row(
        &format!("SELECT COUNT(*) FROM ({actual_rows} EXCEPT {expected_rows})"),
        [],
        |row| row.get(0),
    )?;
    ensure!(
        missing == 0 && extra == 0,
        "{label}: rows differ from the source"
    );
    ensure!(
        original.0 == actual.0 + presence_count as i64,
        "{label}: row count plus presence does not match the source"
    );
    let pairs = [
        (original.1, actual.1),
        (original.2, actual.2),
        (original.3, actual.3),
        (original.4, actual.4),
    ];
    for (a, b) in pairs {
        ensure!(
            (a - b).abs() <= 1e-8 * a.abs().max(1.0),
            "{label}: totals differ"
        );
    }
    let bytes = fs::metadata(path)?.len();
    drop(db);
    Ok(
        json!({"variant": label, "bytes": bytes, "rows": actual.0, "presence": presence_count, "errors": 0}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_encodes_sorted_deltas_as_varints() {
        let mut ids = vec![131, 3, 130];
        assert_eq!(encode_presence(&mut ids), vec![3, 127, 1]);
        let mut big = vec![300];
        assert_eq!(encode_presence(&mut big), vec![0xAC, 0x02]);
    }

    #[test]
    fn presence_round_trips_through_the_decoder() {
        let mut ids = vec![5, 9, 400, 401, 90_000];
        let blob = encode_presence(&mut ids);
        let decoded = super::super::audit::decode_presence(&blob).unwrap();
        assert_eq!(decoded, ids.into_iter().collect());
    }
}

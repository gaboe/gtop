//! History benchmark tools: they drive tools/history-bench/target/release/gtop-history-bench
//! and check its SQLite output. Ports of tools/history-bench/*.py.

pub mod audit;
pub mod levers;
pub mod profile;
pub mod run;
pub mod size;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Map, Value, json};

use crate::proc;

/// The benchmark binary that tools/history-bench builds with cargo.
pub fn bench_binary(root: &Path) -> PathBuf {
    root.join("tools/history-bench/target/release/gtop-history-bench")
}

/// The path as Python's Path.resolve() gave it: symlinks followed, and a missing last part allowed.
pub fn resolve(path: &Path) -> Result<PathBuf> {
    if path.exists() {
        return fs::canonicalize(path).with_context(|| format!("resolving {}", path.display()));
    }
    let name = path
        .file_name()
        .with_context(|| format!("{} has no file name", path.display()))?;
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    Ok(fs::canonicalize(parent)?.join(name))
}

/// The last minute of the fixture, which every tool passes to the benchmark as its anchor.
pub fn fixture_anchor(input: &Path) -> Result<i64> {
    let fixture: Value = serde_json::from_slice(
        &fs::read(input).with_context(|| format!("reading {}", input.display()))?,
    )?;
    fixture["buckets"]
        .as_array()
        .context("fixture has no buckets")?
        .iter()
        .map(|bucket| bucket["minute"].as_i64().context("bucket minute"))
        .try_fold(i64::MIN, |best, minute| {
            minute.map(|minute| best.max(minute))
        })
}

/// Python truthiness of an optional JSON value.
pub fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64().is_some_and(|number| number != 0.0),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(items)) => !items.is_empty(),
    }
}

/// A read-only connection, as the tools open every database they only inspect.
pub fn open_read_only(path: &Path) -> Result<Connection> {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("opening {} read-only", path.display()))
}

/// Copy a database file with the SQLite backup API.
pub fn copy_database(source: &Path, destination: &Path) -> Result<()> {
    let original = open_read_only(source)?;
    let mut copy = Connection::open(destination)?;
    rusqlite::backup::Backup::new(&original, &mut copy)?.run_to_completion(
        i32::MAX,
        std::time::Duration::from_millis(250),
        None,
    )?;
    Ok(())
}

/// Convert an SQLite value to JSON, keeping integers as integers.
pub fn sql_json(value: SqlValue) -> Value {
    match value {
        SqlValue::Null => Value::Null,
        SqlValue::Integer(number) => json!(number),
        SqlValue::Real(number) => json!(number),
        SqlValue::Text(text) => json!(text),
        SqlValue::Blob(bytes) => json!(bytes.len()),
    }
}

/// Run the benchmark binary, check its JSON lines, and return them.
pub fn run_bench(
    root: &Path,
    mode: &str,
    input: &Path,
    directory: &Path,
    anchor: i64,
) -> Result<Vec<Value>> {
    let output = proc::checked_stdout(
        Command::new(bench_binary(root))
            .arg(mode)
            .arg(resolve(input)?)
            .arg(resolve(directory)?)
            .arg(anchor.to_string()),
    )?;
    let records: Vec<Value> = output
        .lines()
        .map(serde_json::from_str)
        .collect::<std::result::Result<_, _>>()?;
    let last = records.last();
    ensure!(
        truthy(last.and_then(|record| record.get("verified")))
            || truthy(last.and_then(|record| record.get("prepared"))),
        "benchmark {mode} did not verify: {records:?}"
    );
    Ok(records)
}

/// The median of JSON numbers: the element itself for an odd count, else the mean as a float.
pub fn value_median(values: &[Value]) -> Value {
    let mut ordered: Vec<&Value> = values.iter().collect();
    ordered.sort_by(|a, b| number(a).total_cmp(&number(b)));
    let middle = ordered.len() / 2;
    if ordered.len() % 2 == 1 {
        ordered[middle].clone()
    } else {
        json!((number(ordered[middle - 1]) + number(ordered[middle])) / 2.0)
    }
}

/// The first smallest or largest element, as Python's min and max return it.
pub fn value_extreme(values: &[Value], largest: bool) -> Value {
    let mut best: Option<&Value> = None;
    for value in values {
        best = Some(match best {
            None => value,
            Some(held) => {
                let (candidate, current) = (number(value), number(held));
                if (largest && candidate > current) || (!largest && candidate < current) {
                    value
                } else {
                    held
                }
            }
        });
    }
    best.cloned().unwrap_or(Value::Null)
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or_default()
}

/// The JSON object with one field added or replaced, keeping order.
pub fn with_fields(record: &Value, fields: &[(&str, Value)]) -> Map<String, Value> {
    let mut object = record.as_object().cloned().unwrap_or_default();
    for (key, value) in fields {
        object.insert((*key).to_owned(), value.clone());
    }
    object
}

/// Pretty JSON with the trailing newline the Python tools wrote.
pub fn pretty_with_newline(value: &Value) -> Result<String> {
    Ok(serde_json::to_string_pretty(value)? + "\n")
}

pub fn ensure_fresh(path: &Path) -> Result<()> {
    if path.exists() {
        bail!("Use a fresh output directory.");
    }
    Ok(())
}

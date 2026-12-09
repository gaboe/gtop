//! Alternate fresh-process JSON and SQLite trials on a copied fixture.

use std::fs;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::*;

pub fn run(root: &Path, input: &Path, output: &Path, trials: u64) -> Result<()> {
    fs::create_dir_all(output)?;
    let anchor = fixture_anchor(input)?;
    let seed = output.join("seed");
    ensure!(!seed.exists(), "Use a fresh output directory.");
    let prepared = run_bench(root, "prepare", input, &seed, anchor)?;
    let mut measurements: Vec<Value> = Vec::new();
    for trial in 0..trials {
        let modes = if trial % 2 == 0 {
            ["json", "sqlite"]
        } else {
            ["sqlite", "json"]
        };
        for mode in modes {
            let directory = output.join(format!("{trial}-{mode}"));
            fs::create_dir(&directory)
                .with_context(|| format!("creating {}", directory.display()))?;
            if mode == "sqlite" {
                copy_database(
                    &seed.join("history.sqlite"),
                    &directory.join("history.sqlite"),
                )?;
            }
            for record in run_bench(root, mode, input, &directory, anchor)? {
                measurements.push(Value::Object(with_fields(
                    &record,
                    &[("mode", json!(mode)), ("trial", json!(trial))],
                )));
            }
            fs::write(
                output.join("measurements.json"),
                pretty_with_newline(&Value::Array(measurements.clone()))?,
            )?;
            println!("trial {} {mode} verified", trial + 1);
            std::io::stdout().flush()?;
        }
    }
    let mut summary = Vec::new();
    for mode in ["json", "sqlite"] {
        for operation in ["startup", "append_minute", "view_1h", "view_24h"] {
            let rows: Vec<&Value> = measurements
                .iter()
                .filter(|row| {
                    row["mode"] == mode
                        && row.get("operation").and_then(Value::as_str) == Some(operation)
                })
                .collect();
            ensure!(
                rows.len() as u64 == trials,
                "expected {trials} rows for {mode} {operation}"
            );
            let mut record = json!({"mode": mode, "operation": operation, "n": rows.len()});
            for metric in ["cpu_ms", "wall_ms"] {
                let values: Vec<Value> = rows.iter().map(|row| row[metric].clone()).collect();
                record[metric] = json!({
                    "median": value_median(&values),
                    "min": value_extreme(&values, false),
                    "max": value_extreme(&values, true),
                });
            }
            summary.push(record);
        }
    }
    let input_bytes = fs::read(input)?;
    let report = json!({
        "input": resolve(input)?.display().to_string(),
        "sha256": hex::encode(Sha256::digest(&input_bytes)),
        "anchor": anchor,
        "prepared": prepared,
        "summary": summary,
        "errors": 0,
        "load": loadavg(),
        "cores": std::thread::available_parallelism().map(|count| count.get()).unwrap_or(1),
    });
    fs::write(output.join("summary.json"), pretty_with_newline(&report)?)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn loadavg() -> [f64; 3] {
    let mut values = [0.0_f64; 3];
    // SAFETY: getloadavg writes at most the three doubles that the buffer holds.
    unsafe {
        libc::getloadavg(values.as_mut_ptr(), 3);
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn median_of_an_odd_count_keeps_the_element() {
        assert_eq!(value_median(&[json!(3), json!(1), json!(2)]), json!(2));
    }

    #[test]
    fn median_of_an_even_count_is_a_float_mean() {
        assert_eq!(value_median(&[json!(1), json!(2)]), json!(1.5));
    }

    #[test]
    fn extremes_return_the_first_match() {
        assert_eq!(
            value_extreme(&[json!(2), json!(1), json!(1)], false),
            json!(1)
        );
        assert_eq!(value_extreme(&[json!(2), json!(2.0)], true), json!(2));
    }
}

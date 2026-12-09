//! Mutation-test the Rust lines changed since the base.

use std::env;
use std::path::Path;
use std::process::{Command, ExitCode};

use anyhow::{Context, Result};
use tempfile::Builder;

pub fn run(root: &Path, extra: &[String]) -> Result<ExitCode> {
    let base = env::var("MUTANTS_BASE")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "origin/main".to_owned());
    let out = Builder::new()
        .prefix("gtop-mutants-diff.")
        .tempdir_in("/private/tmp")
        .context("creating the mutants output directory")?
        .keep();
    println!("mutants: output in {}", out.display());
    let status = Command::new("mutants-run")
        .current_dir(root)
        .args(["diff", "--base", &base, "--", "--output"])
        .arg(&out)
        .args(extra)
        .status()
        .context("starting mutants-run")?;
    Ok(ExitCode::from(
        status.code().unwrap_or(1).clamp(0, 255) as u8
    ))
}

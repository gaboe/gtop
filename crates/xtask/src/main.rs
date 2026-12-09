//! Repository tasks for gtop. Run `cargo xtask <task> --help`.
//! Each task replaces a script that used to live under crates/gtop, scripts,
//! crates/gtop-core/benches or tools/history-bench.

mod compare;
mod draw_benchmark;
mod history;
mod mutants_diff;
mod package_macos;
mod perf_report;
mod proc;
mod visible_idle;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "xtask", about = "gtop repository tasks")]
struct Cli {
    #[command(subcommand)]
    task: Task,
}

#[derive(Subcommand)]
enum Task {
    /// Build, ad-hoc sign and print gtop.app.
    PackageMacos,
    /// Mutation-test the lines changed since MUTANTS_BASE.
    /// Arguments after the task go to cargo mutants, for example: `cargo xtask mutants-diff -- -- column_widths::`.
    MutantsDiff {
        #[arg(allow_hyphen_values = true, trailing_var_arg = true)]
        extra: Vec<String>,
    },
    /// Summarize a copy of perf.sqlite.
    PerfReport {
        /// Path to perf.sqlite.
        database: PathBuf,
    },
    /// Alternate release tick_cost binaries and compare CPU cost.
    Compare(compare::Args),
    /// Sample a running, frontmost gtop for one minute.
    VisibleIdle(visible_idle::Args),
    /// Run the full Monitor draw benchmark on a patched GPUI copy.
    DrawBenchmark(draw_benchmark::Args),
    /// Alternate fresh-process JSON and SQLite trials.
    HistoryRun {
        /// Fixture JSON.
        input: PathBuf,
        /// Fresh output directory.
        output: PathBuf,
        #[arg(long, default_value_t = 5)]
        trials: u64,
    },
    /// Sample one benchmark child with sample(1).
    HistoryProfile {
        /// Fixture JSON.
        input: PathBuf,
        /// Seed store directory.
        store: PathBuf,
        /// Output directory.
        output: PathBuf,
        /// Storage format to profile.
        #[arg(value_parser = ["json", "sqlite"])]
        mode: String,
    },
    /// Check a replayed history database against its fixture.
    HistoryAudit(history::audit::Args),
    /// Repeat a day 30 times and measure sizes.
    HistorySize {
        /// Fixture JSON.
        input: PathBuf,
        /// Seed directory that holds history.sqlite.
        seed: PathBuf,
        /// Fresh output directory.
        output: PathBuf,
    },
    /// Measure storage layout variants of a history database.
    HistorySizeLevers {
        /// Source history.sqlite.
        source: PathBuf,
        /// Fresh output directory.
        output: PathBuf,
    },
}

/// The repository root: this crate lives at crates/xtask.
fn repo_root() -> Result<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .context("finding the repository root")
}

fn main() -> ExitCode {
    match real_main() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::from(1)
        }
    }
}

/// The arguments after the task name, exactly as typed. clap would drop one `--`,
/// and the script passed its arguments through unchanged.
fn after_task(args: &[String], task: &str) -> Vec<String> {
    args.iter()
        .position(|arg| arg == task)
        .map(|index| args[index + 1..].to_vec())
        .unwrap_or_default()
}

fn real_main() -> Result<ExitCode> {
    let raw: Vec<String> = std::env::args().collect();
    let cli = Cli::parse();
    let root = repo_root()?;
    match cli.task {
        Task::PackageMacos => package_macos::run(&root),
        Task::MutantsDiff { .. } => mutants_diff::run(&root, &after_task(&raw, "mutants-diff")),
        Task::PerfReport { database } => perf_report::run(&database),
        Task::Compare(args) => compare::run(&args),
        Task::VisibleIdle(args) => visible_idle::run(&args),
        Task::DrawBenchmark(args) => draw_benchmark::run(&root, &args),
        Task::HistoryRun {
            input,
            output,
            trials,
        } => history::run::run(&root, &input, &output, trials).map(|()| ExitCode::SUCCESS),
        Task::HistoryProfile {
            input,
            store,
            output,
            mode,
        } => {
            history::profile::run(&root, &input, &store, &output, &mode).map(|()| ExitCode::SUCCESS)
        }
        Task::HistoryAudit(args) => history::audit::run(&args).map(|()| ExitCode::SUCCESS),
        Task::HistorySize {
            input,
            seed,
            output,
        } => history::size::run(&root, &input, &seed, &output).map(|()| ExitCode::SUCCESS),
        Task::HistorySizeLevers { source, output } => {
            history::levers::run(&source, &output).map(|()| ExitCode::SUCCESS)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutants_diff_passes_its_arguments_through_in_order() {
        let cli =
            Cli::try_parse_from(["xtask", "mutants-diff", "--", "--", "column_widths::"]).unwrap();
        assert!(matches!(cli.task, Task::MutantsDiff { .. }));
        let raw = ["xtask", "mutants-diff", "--", "--", "column_widths::"].map(String::from);
        assert_eq!(
            after_task(&raw, "mutants-diff"),
            ["--", "--", "column_widths::"]
        );
    }
}

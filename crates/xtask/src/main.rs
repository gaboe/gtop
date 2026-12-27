//! Repository tasks for gtop. Run `cargo xtask <task> --help`.

mod compare;
mod draw_benchmark;
mod nsh_compare;
mod package_macos;
mod perf_report;
mod proc;
mod sample_buckets;
mod visible_idle;

use std::any::Any;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Arg, ArgMatches, Command};

/// The parsed command line: one task.
struct Cli {
    task: Task,
}

enum Task {
    /// Build, ad-hoc sign and print gtop.app.
    PackageMacos,
    /// Summarize a copy of perf.sqlite.
    PerfReport {
        /// Path to perf.sqlite.
        database: PathBuf,
    },
    /// Alternate release tick_cost binaries and compare CPU cost.
    Compare(compare::Args),
    /// Sample a running, frontmost gtop for one minute.
    VisibleIdle(visible_idle::Args),
    /// Alternate gtop and gtop-nsh in ABBA order and summarize their cost. Opens windows: run at the desk only.
    NshCompare(nsh_compare::Args),
    /// Sort the busy samples of a macOS sample profile into one bucket per NSH fix.
    NshSampleBuckets(sample_buckets::Args),
    /// Run the full Monitor draw benchmark on a patched GPUI copy.
    DrawBenchmark(draw_benchmark::Args),
}

impl Cli {
    /// The clap command: one subcommand per task, with the flags each task takes.
    fn command() -> Command {
        Command::new("xtask")
            .about("gtop repository tasks")
            .subcommand_required(true)
            .arg_required_else_help(true)
            .subcommand(Command::new("package-macos").about("Build, ad-hoc sign and print gtop.app"))
            .subcommand(
                Command::new("perf-report")
                    .about("Summarize a copy of perf.sqlite")
                    .arg(positional_path("database", "DATABASE", "Path to perf.sqlite")),
            )
            .subcommand(compare::Args::augment(
                Command::new("compare").about("Alternate release tick_cost binaries and compare CPU cost"),
            ))
            .subcommand(visible_idle::Args::augment(
                Command::new("visible-idle").about("Sample a running, frontmost gtop for one minute"),
            ))
            .subcommand(nsh_compare::Args::augment(
                Command::new("nsh-compare").about("Alternate gtop and gtop-nsh in ABBA order and summarize their cost. Opens windows: run at the desk only"),
            ))
            .subcommand(sample_buckets::Args::augment(
                Command::new("nsh-sample-buckets").about("Sort the busy samples of a macOS sample profile into one bucket per NSH fix"),
            ))
            .subcommand(draw_benchmark::Args::augment(
                Command::new("draw-benchmark").about("Run the full Monitor draw benchmark on a patched GPUI copy"),
            ))
    }

    /// Reads the parsed command line back into the task it names.
    fn from_matches(matches: &ArgMatches) -> Self {
        let Some((name, sub)) = matches.subcommand() else {
            unreachable!("clap requires a subcommand")
        };
        let task = match name {
            "package-macos" => Task::PackageMacos,
            "perf-report" => Task::PerfReport {
                database: arg_value(sub, "database"),
            },
            "compare" => Task::Compare(compare::Args::from_matches(sub)),
            "visible-idle" => Task::VisibleIdle(visible_idle::Args::from_matches(sub)),
            "nsh-compare" => Task::NshCompare(nsh_compare::Args::from_matches(sub)),
            "nsh-sample-buckets" => Task::NshSampleBuckets(sample_buckets::Args::from_matches(sub)),
            "draw-benchmark" => Task::DrawBenchmark(draw_benchmark::Args::from_matches(sub)),
            other => unreachable!("clap rejects the unknown task {other}"),
        };
        Self { task }
    }

    /// Parses the process arguments. Help and usage errors print and exit as clap does.
    fn parse() -> Self {
        Self::from_matches(&Self::command().get_matches())
    }
}

/// A required positional argument that holds a path.
pub(crate) fn positional_path(
    name: &'static str,
    value_name: &'static str,
    help: &'static str,
) -> Arg {
    Arg::new(name)
        .value_name(value_name)
        .help(help)
        .required(true)
        .value_parser(clap::value_parser!(PathBuf))
}

/// The value of an argument that clap has already checked for presence and type.
pub(crate) fn arg_value<T>(matches: &ArgMatches, id: &str) -> T
where
    T: Any + Clone + Send + Sync + 'static,
{
    matches
        .get_one::<T>(id)
        .cloned()
        .unwrap_or_else(|| unreachable!("clap checks the argument {id}"))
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

fn real_main() -> Result<ExitCode> {
    let cli = Cli::parse();
    let root = repo_root()?;
    match cli.task {
        Task::PackageMacos => package_macos::run(&root),
        Task::PerfReport { database } => perf_report::run(&database),
        Task::Compare(args) => compare::run(&args),
        Task::VisibleIdle(args) => visible_idle::run(&args),
        Task::NshCompare(args) => nsh_compare::run(&root, &args),
        Task::NshSampleBuckets(args) => sample_buckets::run(&args),
        Task::DrawBenchmark(args) => draw_benchmark::run(&root, &args),
    }
}

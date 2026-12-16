//! Repository tasks for gtop. Run `cargo xtask <task> --help`.
//! Each task replaces a script that used to live under crates/gtop, scripts,
//! crates/gtop-core/benches or tools/history-bench.

mod compare;
mod draw_benchmark;
mod history;
mod mutants_diff;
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
use clap::builder::PossibleValuesParser;
use clap::{Arg, ArgAction, ArgMatches, Command};

/// The parsed command line: one task.
struct Cli {
    task: Task,
}

enum Task {
    /// Build, ad-hoc sign and print gtop.app.
    PackageMacos,
    /// Mutation-test the lines changed since MUTANTS_BASE.
    /// Arguments after the task go to cargo mutants, for example: `cargo xtask mutants-diff -- -- column_widths::`.
    /// Only the variant is needed: mutants_diff reads the raw arguments, because clap drops one `--`.
    MutantsDiff,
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
    /// Alternate fresh-process JSON and SQLite trials.
    HistoryRun {
        /// Fixture JSON.
        input: PathBuf,
        /// Fresh output directory.
        output: PathBuf,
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

#[cfg(test)]
use std::ffi::OsString;

impl Cli {
    /// The clap command: one subcommand per task, with the flags each task takes.
    fn command() -> Command {
        Command::new("xtask")
            .about("gtop repository tasks")
            .subcommand_required(true)
            .arg_required_else_help(true)
            .subcommand(Command::new("package-macos").about("Build, ad-hoc sign and print gtop.app"))
            .subcommand(
                Command::new("mutants-diff")
                    .about("Mutation-test the lines changed since MUTANTS_BASE. Arguments after the task go to cargo mutants, for example: `cargo xtask mutants-diff -- -- column_widths::`")
                    .arg(
                        Arg::new("extra")
                            .value_name("EXTRA")
                            .action(ArgAction::Append)
                            .num_args(0..)
                            .allow_hyphen_values(true)
                            .trailing_var_arg(true),
                    ),
            )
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
            .subcommand(
                Command::new("history-run")
                    .about("Alternate fresh-process JSON and SQLite trials")
                    .arg(positional_path("input", "INPUT", "Fixture JSON"))
                    .arg(positional_path("output", "OUTPUT", "Fresh output directory"))
                    .arg(
                        Arg::new("trials")
                            .long("trials")
                            .value_name("TRIALS")
                            .default_value("5")
                            .value_parser(clap::value_parser!(u64)),
                    ),
            )
            .subcommand(
                Command::new("history-profile")
                    .about("Sample one benchmark child with sample(1)")
                    .arg(positional_path("input", "INPUT", "Fixture JSON"))
                    .arg(positional_path("store", "STORE", "Seed store directory"))
                    .arg(positional_path("output", "OUTPUT", "Output directory"))
                    .arg(
                        Arg::new("mode")
                            .value_name("MODE")
                            .help("Storage format to profile")
                            .required(true)
                            .value_parser(PossibleValuesParser::new(["json", "sqlite"])),
                    ),
            )
            .subcommand(history::audit::Args::augment(
                Command::new("history-audit").about("Check a replayed history database against its fixture"),
            ))
            .subcommand(
                Command::new("history-size")
                    .about("Repeat a day 30 times and measure sizes")
                    .arg(positional_path("input", "INPUT", "Fixture JSON"))
                    .arg(positional_path("seed", "SEED", "Seed directory that holds history.sqlite"))
                    .arg(positional_path("output", "OUTPUT", "Fresh output directory")),
            )
            .subcommand(
                Command::new("history-size-levers")
                    .about("Measure storage layout variants of a history database")
                    .arg(positional_path("source", "SOURCE", "Source history.sqlite"))
                    .arg(positional_path("output", "OUTPUT", "Fresh output directory")),
            )
    }

    /// Reads the parsed command line back into the task it names.
    fn from_matches(matches: &ArgMatches) -> Self {
        let Some((name, sub)) = matches.subcommand() else {
            unreachable!("clap requires a subcommand")
        };
        let task = match name {
            "package-macos" => Task::PackageMacos,
            "mutants-diff" => Task::MutantsDiff,
            "perf-report" => Task::PerfReport {
                database: arg_value(sub, "database"),
            },
            "compare" => Task::Compare(compare::Args::from_matches(sub)),
            "visible-idle" => Task::VisibleIdle(visible_idle::Args::from_matches(sub)),
            "nsh-compare" => Task::NshCompare(nsh_compare::Args::from_matches(sub)),
            "nsh-sample-buckets" => Task::NshSampleBuckets(sample_buckets::Args::from_matches(sub)),
            "draw-benchmark" => Task::DrawBenchmark(draw_benchmark::Args::from_matches(sub)),
            "history-run" => Task::HistoryRun {
                input: arg_value(sub, "input"),
                output: arg_value(sub, "output"),
                trials: arg_value(sub, "trials"),
            },
            "history-profile" => Task::HistoryProfile {
                input: arg_value(sub, "input"),
                store: arg_value(sub, "store"),
                output: arg_value(sub, "output"),
                mode: arg_value(sub, "mode"),
            },
            "history-audit" => Task::HistoryAudit(history::audit::Args::from_matches(sub)),
            "history-size" => Task::HistorySize {
                input: arg_value(sub, "input"),
                seed: arg_value(sub, "seed"),
                output: arg_value(sub, "output"),
            },
            "history-size-levers" => Task::HistorySizeLevers {
                source: arg_value(sub, "source"),
                output: arg_value(sub, "output"),
            },
            other => unreachable!("clap rejects the unknown task {other}"),
        };
        Self { task }
    }

    /// Parses the process arguments. Help and usage errors print and exit as clap does.
    fn parse() -> Self {
        Self::from_matches(&Self::command().get_matches())
    }

    /// Parses an argument list without exiting, so tests can check the errors.
    #[cfg(test)]
    fn try_parse_from<I, T>(args: I) -> std::result::Result<Self, clap::Error>
    where
        I: IntoIterator<Item = T>,
        T: Into<OsString> + Clone,
    {
        Ok(Self::from_matches(
            &Self::command().try_get_matches_from(args)?,
        ))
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
        Task::MutantsDiff => mutants_diff::run(&root, &after_task(&raw, "mutants-diff")),
        Task::PerfReport { database } => perf_report::run(&database),
        Task::Compare(args) => compare::run(&args),
        Task::VisibleIdle(args) => visible_idle::run(&args),
        Task::NshCompare(args) => nsh_compare::run(&root, &args),
        Task::NshSampleBuckets(args) => sample_buckets::run(&args),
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
        assert!(matches!(cli.task, Task::MutantsDiff));
        let raw = ["xtask", "mutants-diff", "--", "--", "column_widths::"].map(String::from);
        assert_eq!(
            after_task(&raw, "mutants-diff"),
            ["--", "--", "column_widths::"]
        );
    }
}

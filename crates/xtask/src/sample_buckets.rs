//! `cargo xtask nsh-sample-buckets <sample.txt>`: sorts the busy samples of a macOS
//! `sample` profile of gtop-nsh into one bucket per NSH fix, and prints the busy
//! samples per thread. A node's own samples are its count minus its children's
//! counts; a leaf that waits rather than works is not busy.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};

/// Leaf functions that wait for a thread, a lock or a message. Their samples are not busy time.
const WAIT_LEAVES: [&str; 12] = [
    "__workq_kernreturn",
    "__psynch_cvwait",
    "__psynch_mutexwait",
    "mach_msg2_trap",
    "mach_msg_trap",
    "__semwait_signal",
    "kevent",
    "semaphore_wait_trap",
    "semaphore_timedwait_trap",
    "__ulock_wait",
    "poll",
    "syscall_thread_switch",
];

/// One bucket per NSH fix, in match order. A busy sample lands in the first bucket
/// whose fragments all occur in its stack (any frame may hold each fragment).
const BUCKETS: [(&str, &[&str]); 6] = [
    ("A one typesetter per text", &["GetTypesetter"]),
    (
        "C framesetter per text",
        &["CTFramesetterCreateWithAttributedString"],
    ),
    (
        "B one-line widths",
        &["layout_root", "measure_leaf|leaf_measure"],
    ),
    ("R raster memset", &["raster", "_platform_memset"]),
    ("R pool take", &["Pool>::take"]),
    ("M arc drop in apply_batch", &["apply_batch", "drop", "Arc"]),
];

/// The parsed flags of the task.
pub struct Args {
    /// The text file that `sample` wrote.
    pub sample: PathBuf,
}

impl Args {
    /// Adds the positional argument of the task.
    pub fn augment(command: clap::Command) -> clap::Command {
        command.arg(
            clap::Arg::new("sample")
                .value_name("SAMPLE")
                .help("The text file that sample(1) wrote")
                .required(true)
                .value_parser(clap::value_parser!(PathBuf)),
        )
    }

    /// Reads the parsed flags back into the struct.
    pub fn from_matches(matches: &clap::ArgMatches) -> Self {
        Self {
            sample: crate::arg_value(matches, "sample"),
        }
    }
}

/// One sampled stack: the frames from the thread root to the leaf, and the samples the leaf owns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stack {
    /// The thread's label from its root line.
    pub thread: String,
    /// Demangled function names, root first, leaf last.
    pub frames: Vec<String>,
    /// Samples at the leaf that no child accounts for.
    pub samples: u64,
}

/// A call-graph node that is still open while the lines after it arrive.
struct Open {
    column: usize,
    count: u64,
    children: u64,
    thread: String,
    frame: String,
}

/// Splits one call-graph line into its drawing width, its sample count and its symbol.
/// The drawing (spaces, `+`, `!`, `|`, `:`) grows by two columns per level, so the width is the depth.
fn node(line: &str) -> Option<(usize, u64, &str)> {
    let column = line
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'+' | b'!' | b'|' | b':'))
        .count();
    let (count, symbol) = line[column..].split_once(' ')?;
    Some((column, count.parse().ok()?, symbol.trim_start()))
}

/// The function name of a node: the text before its binary, demangled when it is a Rust symbol.
fn frame_name(symbol: &str) -> String {
    let name = symbol.split("  (in ").next().unwrap_or(symbol).trim();
    rustc_demangle::try_demangle(name)
        .map_or_else(|_| name.to_owned(), |demangled| format!("{demangled:#}"))
}

/// Records every open node at `column` or deeper as a stack, then closes it.
fn close(open: &mut Vec<Open>, column: usize, out: &mut Vec<Stack>) {
    while open.last().is_some_and(|top| top.column >= column) {
        let frames: Vec<String> = open.iter().map(|node| node.frame.clone()).collect();
        let Some(node) = open.pop() else { break };
        let own = node.count.saturating_sub(node.children);
        if own > 0 {
            out.push(Stack {
                thread: node.thread.clone(),
                frames,
                samples: own,
            });
        }
        if let Some(parent) = open.last_mut() {
            parent.children += node.count;
        }
    }
}

/// Reads the call graph of a `sample` report into its stacks. Blank lines end a thread's tree.
pub fn parse(text: &str) -> Vec<Stack> {
    let mut stacks = Vec::new();
    let mut open: Vec<Open> = Vec::new();
    let mut thread = String::new();
    let mut in_graph = false;
    for line in text.lines() {
        if !in_graph {
            in_graph = line.starts_with("Call graph:");
            continue;
        }
        if line.starts_with("Total number in stack") {
            break;
        }
        let Some((column, count, symbol)) = node(line) else {
            if line.trim().is_empty() {
                close(&mut open, 0, &mut stacks);
            }
            continue;
        };
        close(&mut open, column, &mut stacks);
        let frame = frame_name(symbol);
        if column == 4 {
            thread = symbol
                .split_whitespace()
                .next()
                .unwrap_or("?")
                .trim_end_matches(':')
                .to_owned();
        }
        open.push(Open {
            column,
            count,
            children: 0,
            thread: thread.clone(),
            frame,
        });
    }
    close(&mut open, 0, &mut stacks);
    stacks
}

/// Whether a stack ends in a wait rather than work.
fn is_wait(stack: &Stack) -> bool {
    stack
        .frames
        .last()
        .is_some_and(|leaf| WAIT_LEAVES.contains(&leaf.as_str()))
}

/// The busy samples in each bucket, with the total and the busy samples in no bucket.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Tally {
    /// All busy samples (every stack that is not a wait).
    pub busy: u64,
    /// Busy samples per bucket name, in BUCKETS order.
    pub buckets: Vec<(&'static str, u64)>,
    /// Busy samples that match no bucket.
    pub unbucketed: u64,
    /// Busy samples per thread label.
    pub threads: BTreeMap<String, u64>,
}

/// Sorts the busy stacks into the buckets: the first bucket whose fragments all occur wins.
/// A fragment written `a|b` occurs when either part does.
pub fn tally(stacks: &[Stack]) -> Tally {
    let mut result = Tally {
        buckets: BUCKETS.iter().map(|(name, _)| (*name, 0)).collect(),
        ..Tally::default()
    };
    for stack in stacks.iter().filter(|stack| !is_wait(stack)) {
        result.busy += stack.samples;
        *result.threads.entry(stack.thread.clone()).or_default() += stack.samples;
        let matched = BUCKETS.iter().position(|(_, fragments)| {
            fragments.iter().all(|fragment| {
                fragment
                    .split('|')
                    .any(|part| stack.frames.iter().any(|frame| frame.contains(part)))
            })
        });
        match matched {
            Some(index) => result.buckets[index].1 += stack.samples,
            None => result.unbucketed += stack.samples,
        }
    }
    result
}

/// Prints the busy samples per bucket and the busiest threads of one profile.
pub fn run(args: &Args) -> Result<ExitCode> {
    let text = fs::read_to_string(&args.sample)
        .with_context(|| format!("reading {}", args.sample.display()))?;
    let tally = tally(&parse(&text));
    println!("busy samples: {} (wait leaves left out)", tally.busy);
    println!("per bucket:");
    for (name, samples) in &tally.buckets {
        println!("  {samples:>5}  {name}");
    }
    println!("  {:>5}  in no bucket", tally.unbucketed);
    println!("busiest threads:");
    let mut threads: Vec<(&String, &u64)> = tally.threads.iter().collect();
    threads.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    for (thread, samples) in threads.iter().take(15) {
        println!("  {samples:>5}  {thread}");
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny report: one thread, a GetTypesetter node with a memset child, and a wait.
    const SMALL: &str = "Analysis of sampling gtop-nsh
----

Call graph:
    10 Thread_1   DispatchQueue_1: main  (serial)
    + 10 start  (in dyld) + 1  [0x1]
    +   7 TFramesetterAttrString::GetTypesetter() const  (in CoreText) + 1  [0x2]
    +     4 _platform_memset  (in libsystem_platform.dylib) + 1  [0x3]
    +   3 __psynch_cvwait  (in libsystem_pthread.dylib) + 1  [0x4]

Total number in stack (recursive counted multiple, when >=5):
";

    #[test]
    fn a_node_owns_its_count_minus_its_children() {
        let stacks = parse(SMALL);
        let own: Vec<(&str, u64)> = stacks
            .iter()
            .map(|stack| {
                (
                    stack.frames.last().map_or("", String::as_str),
                    stack.samples,
                )
            })
            .collect();
        assert_eq!(
            own,
            vec![
                ("_platform_memset", 4),
                ("TFramesetterAttrString::GetTypesetter() const", 3),
                ("__psynch_cvwait", 3),
            ]
        );
        assert!(stacks.iter().all(|stack| stack.thread == "Thread_1"));
    }

    #[test]
    fn waits_are_not_busy_and_busy_samples_count_in_every_bucket_on_their_stack() {
        let tally = tally(&parse(SMALL));
        assert_eq!(tally.busy, 7);
        assert_eq!(tally.buckets[0], ("A one typesetter per text", 7));
        assert_eq!(tally.unbucketed, 0);
        assert_eq!(tally.threads.get("Thread_1"), Some(&7));
    }

    #[test]
    fn rust_frames_show_their_demangled_path() {
        let name = frame_name(
            "_RNvMsa_NtNtCsf8I59qVYuDg_18nsh_platform_macos4text6rasterNtB5_4Pool4take  (in gtop-nsh) + 2516",
        );
        assert_eq!(name, "<nsh_platform_macos::text::raster::Pool>::take");
    }
}

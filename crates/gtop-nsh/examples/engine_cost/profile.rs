//! Splits the CPU time of a sample by what `/usr/bin/sample` saw the process run.

use std::collections::BTreeMap;
use std::process::{Child, Command, Stdio};

/// The prepared sample anywhere in a stack: `cpu_ms` leaves it out, so the split
/// does too.
const PREPARED: [&str; 2] = ["prepared_sample", "snapshot_at"];

/// The counting of the batches, which this probe runs for itself. Symbols are as
/// `sample` prints them, mangled.
const COUNTING: &str = "11engine_cost5count";

/// The parts, and what names a frame of each. The innermost frame that names one wins.
const PARTS: [(&str, &[&str]); 6] = [
    // The headless host: a window run has the platform in its place.
    ("probe", &["11nsh_testing"]),
    (
        "canvas",
        &[
            "_painter",
            "Painter",
            "6canvas",
            "changed_drawing",
            "mounted_drawing",
            "8gtop_nsh3vfd",
            "8gtop_nsh4glow",
        ],
    ),
    (
        "text",
        &[
            "ApproxText",
            "prepare",
            "measure_text",
            "layout_text",
            "AttributedText",
        ],
    ),
    ("layout", &["5taffy", "4core6layout", "layout_tree"]),
    (
        "model_and_sort",
        &[
            "process_order",
            "10gtop_model7history",
            "10gtop_model4perf",
            "sqlite",
            "now_json",
            "take_sample",
        ],
    ),
    (
        "signals_and_jsx",
        &[
            "8reactive",
            "8gtop_nsh",
            "10gtop_model",
            "nsh_js",
            "JS_",
            "js_",
            "8nsh_core",
        ],
    ),
];

/// Frames a thread sits in while it waits: no CPU.
const WAITS: [&str; 11] = [
    "semaphore_wait_trap",
    "semaphore_timedwait_trap",
    "__psynch_cvwait",
    "__psynch_mutexwait",
    "__ulock_wait",
    "mach_msg",
    "kevent",
    "__semwait_signal",
    "__workq_kernreturn",
    "swtch_pri",
    "__select",
];

pub struct Sampler {
    child: std::cell::RefCell<Child>,
    file: tempfile::NamedTempFile,
}

impl Sampler {
    pub fn start(seconds: u64) -> Self {
        let file = tempfile::NamedTempFile::new().expect("a file for the samples");
        let child = Command::new("/usr/bin/sample")
            .args([&std::process::id().to_string(), &seconds.to_string(), "1"])
            .arg("-mayDie")
            .arg("-file")
            .arg(file.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("/usr/bin/sample");
        Self {
            child: child.into(),
            file,
        }
    }

    pub fn running(&self) -> bool {
        matches!(self.child.borrow_mut().try_wait(), Ok(None))
    }

    /// The JSON of the CPU ms of each part, `cpu` ms in all.
    pub fn split(&self, cpu: f64) -> String {
        let status = self.child.borrow_mut().wait().expect("/usr/bin/sample");
        assert!(status.success(), "/usr/bin/sample failed: {status}");
        let text = std::fs::read_to_string(self.file.path()).expect("the samples");
        let parts = parts_of(&text);
        let busy: u64 = parts.values().sum();
        assert!(busy > 0, "/usr/bin/sample saw the probe do nothing");
        let mut out: Vec<String> = parts
            .iter()
            .map(|(part, n)| format!("\"{part}\":{:.3}", cpu * *n as f64 / busy as f64))
            .collect();
        out.push(format!("\"busy_samples\":{busy}"));
        format!("{{{}}}", out.join(","))
    }
}

/// The samples of each part in the call graph of a `sample` report.
fn parts_of(report: &str) -> BTreeMap<&'static str, u64> {
    let mut parts = BTreeMap::new();
    // The frames above the line read: depth, name, samples, samples in callees.
    let mut stack: Vec<(usize, &str, u64, u64)> = Vec::new();
    let graph = report
        .lines()
        .skip_while(|line| !line.starts_with("Call graph:"))
        .skip(1)
        .take_while(|line| !line.trim().is_empty());
    for line in graph.chain(std::iter::once("")) {
        let depth = line.find(|c: char| c.is_ascii_digit()).unwrap_or(0);
        let mut words = line[depth..].splitn(2, ' ');
        let samples: u64 = words.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        let name = words.next().unwrap_or("");
        while stack.last().is_some_and(|frame| frame.0 >= depth) {
            let (_, leaf, total, below) = stack.pop().expect("a frame");
            let own = total.saturating_sub(below);
            let frames = || std::iter::once(leaf).chain(stack.iter().rev().map(|f| f.1));
            let waits = WAITS.iter().any(|wait| leaf.contains(wait));
            let prepared = || frames().any(|f| PREPARED.iter().any(|name| f.contains(name)));
            if own > 0 && !waits && !prepared() {
                let counting = frames().any(|f| f.contains(COUNTING));
                let part = if counting { "probe" } else { part_of(frames()) };
                *parts.entry(part).or_insert(0) += own;
            }
        }
        if samples > 0 {
            if let Some(parent) = stack.last_mut() {
                parent.3 += samples;
            }
            stack.push((depth, name, samples, 0));
        }
    }
    parts
}

fn part_of<'a>(frames: impl Iterator<Item = &'a str>) -> &'static str {
    for frame in frames {
        // A frame reads "name  (in binary) + offset  [address]".
        let name = frame.split("  (in ").next().unwrap_or(frame);
        for (part, names) in PARTS {
            if names.iter().any(|n| name.contains(n)) {
                return part;
            }
        }
    }
    "other"
}

//! The CPU of one sample of the full NSH app on the headless engine, with no
//! AppKit, a fixed source and a history in a new folder.
//! `(cd crates/gtop-nsh && nsh build --release)`, then
//! `cargo run --release -p gtop-nsh --example engine_cost -- [--samples 200] [--input NAME] [--profile 20]`
//! Prints one JSON line for each input: `still` (no value changes), `idle` (most
//! processes do nothing), `all` (every value changes) and `hot` (`idle` with one
//! process over 400 %), and as the app is used: `sort` (`all` with a press on the CPU
//! header before each sample), `details` (`idle` with a row's details open) and
//! `span` (`idle` on the 1 H history). The app's clock and the history's are manual
//! and move together, so each sample follows the one before at once and holds the
//! work of one interval, that of each minute included.
//!
//! Per sample: the CPU ms of the process less what the prepared sample costs (the
//! headless host is still in it; `--profile` shows its share as `probe`), the
//! texts sent (and those whose string, or whole content, the view already showed),
//! the canvases gtop drew, sent and drew for nothing, and the commits (batches).
//! `--profile SECONDS` (macOS) then samples the process with `/usr/bin/sample` and
//! splits that CPU time by the innermost frame that names a part. It needs the line
//! tables: `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only CARGO_PROFILE_RELEASE_STRIP=false`.

#[path = "engine_cost/profile.rs"]
mod profile;

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use gtop_core::Snapshot;
use gtop_model::{format, perf, test_data};
use gtop_nsh::refresh::{AppConfig, DEFAULT_INTERVAL, Probe, Source};
use nsh_core::{
    ApproxTextEngine, AttachmentAlignments, AttributedText, Bounds, MountItem, NodeId, Point,
    Points, Size, TextEngine, TextLayout, TextLine, TextOptions, TextPosition, prelude::*,
    time::Clock,
};
use nsh_engine::{App, Bundle, EngineConfig, Limits};
use nsh_testing::Headless;

const INPUTS: [&str; 7] = ["still", "idle", "all", "hot", "sort", "details", "span"];
/// The Unix time the history's clock starts at.
const START: u64 = 1_800_000_000;
/// A process row of the live table.
const ROW: &str = "label:/ PID [0-9]+ / >> nth=0";
const PROCESSES: u32 = 600;
const CORES: u32 = 12;
/// Samples taken before the count starts.
const WARMUP: u64 = 10;

static INPUT: AtomicU32 = AtomicU32::new(0);
static SAMPLE: AtomicU32 = AtomicU32::new(0);
static PREPARES: AtomicU64 = AtomicU64::new(0);
static MEASURES: AtomicU64 = AtomicU64::new(0);

/// What the platform got.
#[derive(Default)]
struct Mounted {
    commits: u64,
    canvases: u64,
    texts: u64,
    same_string: u64,
    same_content: u64,
    /// The text and the box each text view shows.
    shown: HashMap<NodeId, (Arc<AttributedText>, Bounds<Points>)>,
}

/// The prepared sample the app reads next. Pure but for the tick count.
#[inline(never)]
fn prepared_sample() -> Snapshot {
    let input = INPUT.load(Ordering::Relaxed);
    let tick = match input {
        0 => 0,
        _ => SAMPLE.fetch_add(1, Ordering::Relaxed),
    };
    snapshot_at(INPUTS[input as usize], tick)
}

fn snapshot_at(input: &str, tick: u32) -> Snapshot {
    let every = input == "all" || input == "sort";
    let mut snapshot = test_data::snapshot();
    let processes = (1..=PROCESSES)
        .map(|pid| {
            let cpu = match pid % 10 {
                _ if every => ((pid * 37 + tick * 11) % 97) as f32 + pid as f32 / 1000.0,
                0 => 5.0 + ((pid * 37 + tick * 53 / 7) % 90) as f32 / 4.0,
                1 | 2 => 0.1 * ((pid + tick) % 3 + 1) as f32,
                _ => 0.0,
            };
            let mut process = test_data::process(pid, &format!("proc{pid:03}"), cpu);
            // A size in MB that stays, and bytes under it that move with the samples.
            let moved = if every {
                u64::from(tick) * 3_000_000
            } else {
                0
            };
            let noise = u64::from((pid + tick) % 5) * 1024;
            process.memory_usage = u64::from(pid) * 1_000_000 + moved + noise;
            process.run_time = if every { u64::from(tick) * 61 } else { 3600 };
            if input == "hot" && pid == 7 {
                process.cpu_usage = 450.0;
            }
            process
        })
        .collect();
    *Arc::make_mut(&mut snapshot.processes) = processes;
    let stats = &mut snapshot.stats;
    stats.cpu_usage = (0..CORES)
        .map(|core| match input {
            "still" => 20.0,
            _ => ((core * 7 + tick * 13) % 60) as f32 + 0.25,
        })
        .collect();
    stats.uptime = 90_000 + if every { u64::from(tick) * 61 } else { 0 };
    if input != "still" {
        stats.memory_used += u64::from(tick % 3) * 4096;
        stats.network_rx_bytes = u64::from(tick % 7) * 1_500;
        stats.network_tx_bytes = u64::from(tick % 5) * 900;
        stats.load_avg = [1.0 + (tick % 4) as f64 / 100.0, 1.5, 2.0];
    }
    snapshot
}

/// The approximate text engine of the headless run, with a count of its `prepare`
/// and `measure` calls: each is one text typeset or measured by the core.
struct Counting;

impl TextEngine for Counting {
    type Prepared = <ApproxTextEngine as TextEngine>::Prepared;

    fn prepare(&self, text: &AttributedText) -> Self::Prepared {
        PREPARES.fetch_add(1, Ordering::Relaxed);
        ApproxTextEngine.prepare(text)
    }

    fn prepare_aligned(
        &self,
        text: &AttributedText,
        alignments: &AttachmentAlignments,
    ) -> Self::Prepared {
        PREPARES.fetch_add(1, Ordering::Relaxed);
        ApproxTextEngine.prepare_aligned(text, alignments)
    }

    fn prepare_with(
        &self,
        text: &AttributedText,
        alignments: &AttachmentAlignments,
        options: &TextOptions,
    ) -> Self::Prepared {
        PREPARES.fetch_add(1, Ordering::Relaxed);
        ApproxTextEngine.prepare_with(text, alignments, options)
    }

    fn first_baseline(&self, prepared: &Self::Prepared, width: Points) -> Option<Points> {
        ApproxTextEngine.first_baseline(prepared, width)
    }

    fn measure(&self, prepared: &Self::Prepared, max_width: Option<Points>) -> Size<Points> {
        MEASURES.fetch_add(1, Ordering::Relaxed);
        ApproxTextEngine.measure(prepared, max_width)
    }

    fn breaks_lines_greedily(&self) -> bool {
        ApproxTextEngine.breaks_lines_greedily()
    }

    fn draws_colors_from_text(&self) -> bool {
        ApproxTextEngine.draws_colors_from_text()
    }

    fn uniform_input_line_height(&self) -> bool {
        ApproxTextEngine.uniform_input_line_height()
    }

    fn supports_input_font_features(&self) -> bool {
        ApproxTextEngine.supports_input_font_features()
    }

    fn layout(&self, prepared: &Self::Prepared, size: Size<Points>) -> TextLayout {
        ApproxTextEngine.layout(prepared, size)
    }

    fn lines(&self, layout: &TextLayout) -> Vec<TextLine> {
        ApproxTextEngine.lines(layout)
    }

    fn attachments(&self, layout: &TextLayout) -> Vec<Option<Point<Points>>> {
        ApproxTextEngine.attachments(layout)
    }

    fn hit_test(&self, layout: &TextLayout, point: Point<Points>) -> TextPosition {
        ApproxTextEngine.hit_test(layout, point)
    }

    fn caret_rect(&self, layout: &TextLayout, position: TextPosition) -> Option<Bounds<Points>> {
        ApproxTextEngine.caret_rect(layout, position)
    }

    fn range_rects(&self, layout: &TextLayout, range: Range<u32>, out: &mut Vec<Bounds<Points>>) {
        ApproxTextEngine.range_rects(layout, range, out);
    }

    fn register_font(&self, data: &[u8]) -> Result<(), String> {
        ApproxTextEngine.register_font(data)
    }
}

struct Args {
    samples: u64,
    input: Option<String>,
    profile: Option<u64>,
}

fn main() {
    let args = arguments();
    // The app's settings are made once a process, so each input runs in its own.
    let Some(input) = args.input else {
        let exe = std::env::current_exe().expect("the path of this probe");
        for input in INPUTS {
            let mut run = std::process::Command::new(&exe);
            run.args(["--input", input, "--samples", &args.samples.to_string()]);
            if let Some(seconds) = args.profile {
                run.args(["--profile", &seconds.to_string()]);
            }
            assert!(run.status().expect("a run of one input").success());
        }
        return;
    };
    let at = INPUTS.iter().position(|name| *name == input);
    INPUT.store(
        at.expect("--input names one of INPUTS") as u32,
        Ordering::Relaxed,
    );
    measure(&input, args.samples, args.profile);
}

fn measure(input: &str, samples: u64, profile_for: Option<u64>) {
    format::stop_clock(START);
    let support = tempfile::tempdir().expect("a temporary support folder");
    let probe = Arc::new(Probe::default());
    gtop_nsh::tsx::prepare(
        AppConfig {
            source: Source::Fixture {
                snapshot: prepared_sample,
            },
            support_dir: support.path().to_path_buf(),
            interval: DEFAULT_INTERVAL,
            probe: probe.clone(),
        },
        |_| None,
    );
    let dir = std::env::var_os("GTOP_NSH_BUNDLE_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join(".nsh/out"),
        PathBuf::from,
    );
    let bundle = Bundle::read(&dir.join("bundle.js"))
        .expect("the TSX app: build it with `(cd crates/gtop-nsh && nsh build --release)`");
    let viewport = Size::new(px(1480.0), px(930.0));
    let mut config = EngineConfig {
        viewport,
        ui_sets: gtop_nsh::ui_sets(),
        limits: Limits::standalone(),
        ..EngineConfig::new(App::from(bundle))
    };
    config.__set_first_window_size(viewport);
    config.clock = Clock::manual(SystemTime::UNIX_EPOCH + Duration::from_secs(START));
    let mut app = Headless::start_with_text_engine(config, || Counting).unwrap();
    let mounted = Arc::new(Mutex::new(Mounted::default()));
    let seen = mounted.clone();
    app.observe(move |_, batch| count(&mut seen.lock().unwrap(), &batch.items));
    app.first_render().unwrap();
    let mut intervals = 0;
    let mut run = |app: &mut Headless, samples: u64| {
        let end = probe.ticks.load(Ordering::Acquire) + samples;
        while probe.ticks.load(Ordering::Acquire) < end {
            if input == "sort" {
                app.press("id:header-cpu").expect("the CPU header");
            }
            intervals += 1;
            format::stop_clock(START + intervals * DEFAULT_INTERVAL.as_secs());
            step(app, &probe);
        }
    };
    run(&mut app, WARMUP);
    let opened = match input {
        "details" => Some((ROW, "id:close-details")),
        "span" => Some(("id:view-1h", "id:history-table")),
        _ => None,
    };
    if let Some((press, shows)) = opened {
        app.press(press).expect("what opens the view");
        app.wait_for(shows).expect("the opened view");
        run(&mut app, WARMUP);
    }

    let before = counters(&mounted.lock().unwrap());
    let cpu0 = perf::process_cpu_seconds();
    run(&mut app, samples);
    let cpu = cpu0
        .zip(perf::process_cpu_seconds())
        .map_or(f64::NAN, |(a, b)| (b - a) * 1000.0 / samples as f64);
    let after = counters(&mounted.lock().unwrap());
    let per = |i: usize| (after[i] - before[i]) as f64 / samples as f64;

    // What the prepared sample itself costs, which the app never pays.
    let harness0 = perf::process_cpu_seconds();
    for _ in 0..samples {
        std::hint::black_box(prepared_sample());
    }
    let harness = harness0
        .zip(perf::process_cpu_seconds())
        .map_or(f64::NAN, |(a, b)| (b - a) * 1000.0 / samples as f64);

    let split = profile_for.map(|seconds| {
        let sampler = profile::Sampler::start(seconds);
        while sampler.running() {
            run(&mut app, 1);
        }
        sampler.split(cpu - harness)
    });
    println!(
        "{{\"probe\":\"engine_cost\",\"input\":\"{input}\",\"samples\":{samples},\"cpu_ms\":{:.3},\"harness_ms\":{harness:.3},\"texts\":{:.1},\"texts_same_string\":{:.1},\"texts_same_content\":{:.1},\"canvases_drawn\":{:.1},\"canvases_sent\":{:.1},\"canvases_drawn_for_nothing\":{:.1},\"commits\":{:.1},\"prepares\":{:.1},\"measures\":{:.1},\"split_ms\":{}}}",
        cpu - harness,
        per(0),
        per(1),
        per(2),
        per(3),
        per(4),
        per(3) - per(4),
        per(5),
        per(6),
        per(7),
        split.unwrap_or_else(|| "null".to_owned()),
    );
}

/// One interval on the manual clock, and then the sample it started.
fn step(app: &mut Headless, probe: &Probe) {
    let ticks = probe.ticks.load(Ordering::Acquire);
    app.wait(DEFAULT_INTERVAL).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while probe.ticks.load(Ordering::Acquire) == ticks {
        assert!(Instant::now() < deadline, "a sample never came");
        app.wait(Duration::ZERO).unwrap();
        // Asleep, so the wait costs no CPU.
        std::thread::sleep(Duration::from_micros(200));
    }
}

fn count(mounted: &mut Mounted, items: &[MountItem]) {
    mounted.commits += u64::from(!items.is_empty());
    for item in items {
        match item {
            MountItem::Canvas { .. } => mounted.canvases += 1,
            MountItem::Text {
                id, text, content, ..
            } => {
                mounted.texts += 1;
                if let Some((before, area)) = mounted.shown.insert(*id, (text.clone(), *content)) {
                    mounted.same_string += u64::from(before.text == text.text);
                    mounted.same_content += u64::from(before == *text && area == *content);
                }
            }
            MountItem::Delete { id } => {
                mounted.shown.remove(id);
            }
            _ => {}
        }
    }
}

fn counters(mounted: &Mounted) -> [u64; 8] {
    [
        mounted.texts,
        mounted.same_string,
        mounted.same_content,
        gtop_nsh::vfd::DRAWINGS.load(Ordering::Relaxed),
        mounted.canvases,
        mounted.commits,
        PREPARES.load(Ordering::Relaxed),
        MEASURES.load(Ordering::Relaxed),
    ]
}

/// `--samples N` (200 when absent), `--input NAME` (every input when absent) and
/// `--profile SECONDS`.
fn arguments() -> Args {
    let mut args = std::env::args().skip(1);
    let mut out = Args {
        samples: 200,
        input: None,
        profile: None,
    };
    while let Some(arg) = args.next() {
        let mut value = || args.next().expect("a value after the flag");
        match arg.as_str() {
            "--samples" => out.samples = value().parse().expect("a whole number"),
            "--input" => out.input = Some(value()),
            "--profile" => out.profile = Some(value().parse().expect("whole seconds")),
            _ => panic!("the flags are --samples N, --input NAME and --profile SECONDS"),
        }
    }
    out
}

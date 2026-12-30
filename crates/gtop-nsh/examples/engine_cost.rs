//! P3 of the NSH comparison: the full NSH app on the headless engine, with no AppKit.
//! `(cd crates/gtop-nsh && nsh build --release)`, then
//! `cargo run --release -p gtop-nsh --example engine_cost -- --seconds 120 [--active]`
//! Prints one JSON line: the time to the first layout and to the first process row,
//! samples taken, the CPU cost per app second, and per
//! tick the views NSH created and deleted, the canvases it redrew and the texts
//! it prepared and measured (counted at the text engine and on the mount batches). The NSH
//! platform cost is the windowed run minus this line. `--active` presses a sort
//! header, a process row, its close button and the history spans, one every two
//! seconds; without it the live view is left alone.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use gtop_model::perf;
use gtop_nsh::refresh::{AppConfig, DEFAULT_INTERVAL, Probe, Source};
use nsh_core::{
    ApproxTextEngine, AttachmentAlignments, AttributedText, Bounds, MountItem, Point, Points, Size,
    TextEngine, TextLayout, TextLine, TextOptions, TextPosition, prelude::*,
};
use nsh_engine::{App, Bundle, EngineConfig, Limits};
use nsh_testing::Headless;

/// A process row of the live table.
const ROW: &str = "label:/ PID [0-9]+ / >> nth=0";
/// What `--active` presses, in turn: a sort, a row, its close button, a span of
/// the history and back.
const STEPS: [&str; 6] = [
    "id:header-memory",
    ROW,
    "id:close-details",
    "id:view-1h",
    "id:view-live",
    "id:header-cpu",
];
const STEP_EVERY: Duration = Duration::from_secs(2);

/// Texts prepared and measured by the engine, views created and deleted by the batches.
static PREPARES: AtomicU64 = AtomicU64::new(0);
static MEASURES: AtomicU64 = AtomicU64::new(0);
static CREATES: AtomicU64 = AtomicU64::new(0);
static DELETES: AtomicU64 = AtomicU64::new(0);
/// Canvas drawings sent to the platform.
static CANVASES: AtomicU64 = AtomicU64::new(0);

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

fn main() {
    let (seconds, active) = arguments();
    let support = tempfile::tempdir().expect("a temporary support folder");
    let probe = Arc::new(Probe::default());
    gtop_nsh::tsx::prepare(
        AppConfig {
            source: Source::System,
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
    let start = Instant::now();
    let bundle = Bundle::read(&dir.join("bundle.js"))
        .expect("the TSX app: build it with `(cd crates/gtop-nsh && nsh build --release)`");
    let config = EngineConfig {
        viewport: Size::new(px(1480.0), px(930.0)),
        ui_sets: gtop_nsh::ui_sets(),
        limits: Limits::standalone(),
        ..EngineConfig::new(App::from(bundle))
    };
    let mut app = Headless::start_with_text_engine(config, || Counting).unwrap();
    app.observe(|_, batch| {
        for item in &batch.items {
            match item {
                MountItem::Create { .. } => CREATES.fetch_add(1, Ordering::Relaxed),
                MountItem::Delete { .. } => DELETES.fetch_add(1, Ordering::Relaxed),
                MountItem::Canvas { .. } => CANVASES.fetch_add(1, Ordering::Relaxed),
                _ => 0,
            };
        }
    });
    app.first_render().unwrap();
    app.wait_for(ROW).unwrap();
    let first_row = start.elapsed();
    app.wait(Duration::from_secs(5)).unwrap();
    let first_layout = probe
        .first_layout
        .lock()
        .unwrap()
        .map(|(at, _)| at.duration_since(start));

    let ticks_before = probe.ticks.load(Ordering::Acquire);
    let counts = counters();
    let (cpu0, started) = (perf::process_cpu_seconds(), Instant::now());
    let mut missed_steps = 0_u32;
    if active {
        let end = started + Duration::from_secs(seconds);
        let mut steps = STEPS.iter().cycle();
        while Instant::now() < end {
            // A step the screen does not offer, such as the close button of a row
            // that left, is counted and skipped.
            let step = steps.next().expect("a cycle has no end");
            missed_steps += u32::from(app.press(step).is_err());
            app.wait(STEP_EVERY.min(end.saturating_duration_since(Instant::now())))
                .unwrap();
        }
    } else {
        app.wait(Duration::from_secs(seconds)).unwrap();
    }
    let wall = started.elapsed().as_secs_f64();
    let ticks = probe.ticks.load(Ordering::Acquire) - ticks_before;
    let cpu = cpu0
        .zip(perf::process_cpu_seconds())
        .map(|(before, after)| after - before);
    let after = counters();
    let [creates, deletes, prepares, measures, canvases] =
        std::array::from_fn(|i| after[i] - counts[i]);
    let number =
        |value: Option<f64>| value.map_or("null".to_owned(), |value| format!("{value:.3}"));
    let per_tick = |count: u64| format!("{:.1}", count as f64 / ticks.max(1) as f64);
    println!(
        "{{\"probe\":\"engine_cost\",\"active\":{active},\"missed_steps\":{missed_steps},\"first_layout_ms\":{},\"first_row_ms\":{:.1},\"seconds\":{seconds},\"ticks\":{ticks},\"wall_seconds\":{wall:.3},\"cpu_seconds\":{},\"cpu_ms_per_s\":{},\"creates\":{creates},\"deletes\":{deletes},\"prepares\":{prepares},\"measures\":{measures},\"canvases\":{canvases},\"creates_per_tick\":{},\"deletes_per_tick\":{},\"prepares_per_tick\":{},\"measures_per_tick\":{},\"canvases_per_tick\":{}}}",
        number(first_layout.map(|at| at.as_secs_f64() * 1000.0)),
        first_row.as_secs_f64() * 1000.0,
        number(cpu),
        number(cpu.map(|cpu| cpu * 1000.0 / wall)),
        per_tick(creates),
        per_tick(deletes),
        per_tick(prepares),
        per_tick(measures),
        per_tick(canvases),
    );
}

/// Creates, deletes, prepares, measures and canvas drawings counted so far.
fn counters() -> [u64; 5] {
    [&CREATES, &DELETES, &PREPARES, &MEASURES, &CANVASES].map(|count| count.load(Ordering::Relaxed))
}

/// The value of `--seconds`, 60 when absent, and whether `--active` is given.
fn arguments() -> (u64, bool) {
    let mut args = std::env::args().skip(1);
    let (mut seconds, mut active) = (60, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--active" => active = true,
            "--seconds" => {
                seconds = args
                    .next()
                    .and_then(|value| value.parse().ok())
                    .expect("--seconds takes a whole number");
            }
            _ => panic!("the flags are --seconds N and --active"),
        }
    }
    (seconds, active)
}

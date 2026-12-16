//! P3 of the NSH comparison: the full NSH app on the headless engine, with no AppKit.
//! `cargo run --release -p gtop-nsh --example engine_cost -- --seconds 120`
//! Prints one JSON line: samples taken, the CPU cost per app second, and per
//! tick the views NSH created and deleted, the canvases it redrew and the texts
//! it prepared and measured (counted at the text engine and on the mount batches). The NSH
//! platform cost is the windowed run minus this line.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use gtop_model::perf;
use gtop_nsh::refresh::{AppConfig, DEFAULT_INTERVAL, Probe, Source};
use nsh_core::{
    ApproxTextEngine, AttachmentAlignments, AttributedText, Bounds, MountItem, Point, Points, Size,
    TextEngine, TextLayout, TextLine, TextOptions, TextPosition, prelude::*,
};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root};

/// The probe and the support folder the component reads; set before the engine starts.
static PROBE: OnceLock<Arc<Probe>> = OnceLock::new();
static SUPPORT: OnceLock<PathBuf> = OnceLock::new();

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

#[component]
fn Engine() -> impl IntoElement {
    gtop_nsh::screen(AppConfig {
        source: Source::System,
        support_dir: SUPPORT.get().cloned().unwrap_or_default(),
        interval: DEFAULT_INTERVAL,
        probe: PROBE.get().cloned().unwrap_or_default(),
    })
}

fn main() {
    let seconds = seconds_arg();
    let support = tempfile::tempdir().expect("a temporary support folder");
    let probe = Arc::new(Probe::default());
    let _ = SUPPORT.set(support.path().to_path_buf());
    let _ = PROBE.set(probe.clone());
    let config = EngineConfig {
        viewport: Size::new(px(1480.0), px(930.0)),
        ..EngineConfig::new(windowed_root::<Engine>())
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
    app.wait(Duration::from_secs(5)).unwrap();

    let ticks_before = probe.ticks.load(Ordering::Acquire);
    let counts = counters();
    let (cpu0, started) = (perf::process_cpu_seconds(), Instant::now());
    app.wait(Duration::from_secs(seconds)).unwrap();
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
        "{{\"probe\":\"engine_cost\",\"seconds\":{seconds},\"ticks\":{ticks},\"wall_seconds\":{wall:.3},\"cpu_seconds\":{},\"cpu_ms_per_s\":{},\"creates\":{creates},\"deletes\":{deletes},\"prepares\":{prepares},\"measures\":{measures},\"canvases\":{canvases},\"creates_per_tick\":{},\"deletes_per_tick\":{},\"prepares_per_tick\":{},\"measures_per_tick\":{},\"canvases_per_tick\":{}}}",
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

/// The value of `--seconds`, 60 when absent.
fn seconds_arg() -> u64 {
    let mut args = std::env::args().skip(1);
    let mut seconds = 60;
    while let Some(arg) = args.next() {
        assert_eq!(arg, "--seconds", "the only flag is --seconds N");
        seconds = args
            .next()
            .and_then(|value| value.parse().ok())
            .expect("--seconds takes a whole number");
    }
    seconds
}

//! S5: the tower, the column at the left of the rack. It shows the CPU banks,
//! memory with its breakdown, the disk, the GPU, the temperatures and fans, the
//! battery, gtop's own cost and the uptime and network line.
//!
//! A well is made once per palette, with its dot mesh. Each reading in it is a
//! region of its own that reads one value cut from the newest sample (see
//! [`reading`]), and each meter is a canvas that follows its value. A sample
//! then remakes only the readings whose value changed; the frame, the title and
//! the wells stay.

use gtop_core::{CpuBanks, CpuTopology, Snapshot, monitoring::MemoryBreakdown};
use gtop_model::{
    model::{bytes, duration},
    palette::{CpuScale, Tokens},
    rack_model::{
        CORE_BANK_GAP, CORE_BANK_ROW_WIDTH, CORE_CELL_GAP, battery_readouts, core_bank_share,
        core_label, core_label_stride, fan_readout, gtop_self_cpu, hybrid_bank_widths,
        memory_items, memory_share, purgeable_label,
    },
};
use nsh_core::{element::IntoElements, prelude::*};

use crate::{
    app::AppModel,
    disk,
    theme::{JETBRAINS_MONO, SILKSCREEN},
    vfd::{bar_of, core_bank, label, label_of, lit, lit_unit, screws, segments_of, well},
};

mod windows;
use windows::*;

/// Segments of every meter in the tower.
const METER_SEGMENTS: usize = 40;
/// Height of a meter, in points.
const METER_HEIGHT: f32 = 8.0;

/// The tower: a scrolling column of readings that fills the tower slot.
pub fn tower(model: &AppModel) -> impl IntoElement {
    let (tokens, snapshot) = (model.tokens, model.snapshot);
    let title = computed(move || {
        snapshot.with(|s| {
            s.as_ref().map(|s| {
                s.stats
                    .gpus
                    .first()
                    .map(|gpu| gpu.name.to_uppercase())
                    .unwrap_or_else(|| "SYSTEM MONITOR".into())
            })
        })
    });

    let frame = view()
        .test_id("tower-frame")
        .relative()
        // The frame fills the slot when the readings are shorter than it.
        .min_h(relative(1.0))
        .flex_col()
        .gap(px(8.))
        .px(px(12.))
        .pt(px(14.))
        .pb(px(12.))
        .bg(move || rgb(tokens.get().base.plate))
        .border_1()
        .border_color(move || rgb(tokens.get().rule))
        .child(dynamic(move || screws(&tokens.get(), "tower")))
        .child(dynamic(move || title_view(tokens, title.get())))
        .child(cpu_window(model))
        .child(memory_window(model))
        .child(disk_window(model))
        .child(gpu_window(model))
        .child(temperature_window(model))
        .child(battery_window(model))
        // The footer sits at the foot of the frame, below any spare height.
        .child(view().flex_1())
        .child(footer(model));
    scroll().flex_1().min_h(px(0.0)).child(frame)
}

/// A region that shows `build` of the value `pick` cuts from the newest sample,
/// and nothing before the first one. The region is made again when that value or
/// the palette changes, not when another part of the sample does: `pick` is a
/// memo, and a sample that leaves its value equal wakes nothing.
fn reading<T: PartialEq + 'static, E: IntoElements>(
    model: &AppModel,
    pick: impl Fn(&Snapshot) -> T + 'static,
    build: impl Fn(&T) -> E + 'static,
) -> AnyElement {
    let value = picked(model, pick);
    dynamic(move || {
        value.with(|value| {
            value
                .as_ref()
                .map_or_else(Vec::new, |value| build(value).into_elements())
        })
    })
}

/// What `pick` cuts from the newest sample, `None` before the first one; it
/// changes only when the cut does.
fn picked<T: PartialEq + 'static>(
    model: &AppModel,
    pick: impl Fn(&Snapshot) -> T + 'static,
) -> Memo<Option<T>> {
    let snapshot = model.snapshot;
    computed(move || snapshot.with(|snapshot| snapshot.as_deref().map(&pick)))
}

/// A meter over the whole width that draws again when the value `pick` cuts from
/// the sample changes (a percent), and when the palette changes.
fn meter(model: &AppModel, height: f32, pick: impl Fn(&Snapshot) -> f32 + 'static) -> CanvasView {
    let (tokens, value) = (model.tokens, picked(model, pick));
    segments_of(
        move || value.get().unwrap_or(0.),
        METER_SEGMENTS,
        height,
        move || tokens.get(),
    )
}

/// A readout well. The well, its border and its dot mesh are made again only when
/// the palette changes (or when `decorate` reads something that does); its
/// `body` is the readings, each a region of its own. Before the first sample it
/// is an empty view.
fn well_section(
    model: &AppModel,
    decorate: impl Fn(View) -> View + 'static,
    body: impl Fn() -> Vec<AnyElement> + 'static,
) -> AnyElement {
    let (tokens, snapshot) = (model.tokens, model.snapshot);
    let ready = computed(move || snapshot.with(Option::is_some));
    dynamic(move || {
        if ready.get() {
            decorate(well(&tokens.get()))
                .children(body())
                .into_element()
        } else {
            view().into_element()
        }
    })
}

/// The name of the first GPU, or the system monitor's, with a line while the
/// first sample is missing.
fn title_view(tokens: Signal<Tokens>, name: Option<String>) -> View {
    let title = view()
        .pl(px(20.))
        .pb(px(2.))
        .flex_col()
        .child(label(name.as_deref().unwrap_or("SYSTEM MONITOR"), tokens));
    match name {
        Some(_) => title,
        None => title.child(text("Reading system information")),
    }
}

fn cpu_window(model: &AppModel) -> AnyElement {
    let (tokens, model) = (model.tokens, model.clone());
    let section = model.clone();
    well_section(
        &section,
        |well| well.gap(px(2.)),
        move || {
            vec![
                reading(
                    &model,
                    |s| {
                        let cores = s.stats.cpu_usage.len();
                        (
                            s.cpu_topology.label(cores),
                            format!("{:.1}", s.stats.load_avg[0]),
                        )
                    },
                    move |(topology, load)| {
                        view()
                            .flex_row()
                            .justify_between()
                            .child(label(topology, tokens))
                            .child(label(&format!("LOAD {load}"), tokens))
                    },
                ),
                reading(
                    &model,
                    |s| {
                        let cores = s.stats.cpu_usage.len();
                        let cpu = s.stats.cpu_usage.iter().sum::<f32>() / cores.max(1) as f32;
                        (format!("{cpu:3.0}"), cpu > 85.)
                    },
                    move |(value, hot)| lit_unit(value.clone(), '%', 42., *hot, &tokens.get()),
                ),
                core_banks(&model),
            ]
        },
    )
}

/// The P and E banks of a hybrid chip, or one bank of every core. The banks are
/// made again only when the chip's topology or core count changes (once); their
/// bars and averages follow the sample.
fn core_banks(model: &AppModel) -> AnyElement {
    let model = model.clone();
    let snapshot = model.snapshot;
    reading(
        &model.clone(),
        |s| (s.cpu_topology, s.stats.cpu_usage.len()),
        move |&(topology, logical): &(CpuTopology, usize)| {
            let usage = snapshot.with_untracked(|s| {
                s.as_ref()
                    .map(|s| s.stats.cpu_usage.clone())
                    .unwrap_or_default()
            });
            let banks = view().flex_row().gap(px(CORE_BANK_GAP));
            let scale = {
                let settings = model.settings;
                move || settings.with(|s| s.cpu_scale)
            };
            match topology.banks(&usage) {
                CpuBanks::Hybrid {
                    fast,
                    slow,
                    letters: [fast_letter, slow_letter],
                } => {
                    let (fast_width, slow_width) = hybrid_bank_widths(fast.len(), slow.len());
                    banks
                        .child(core_bank_view(
                            &model,
                            Bank {
                                name: format!("{fast_letter} CORES"),
                                prefix: fast_letter.to_string(),
                                cores: fast.iter().map(|&(core, _)| core).collect(),
                                logical,
                                width: fast_width,
                            },
                            scale,
                        ))
                        .child(core_bank_view(
                            &model,
                            Bank {
                                name: format!("{slow_letter} CORES"),
                                prefix: slow_letter.to_string(),
                                cores: slow.iter().map(|&(core, _)| core).collect(),
                                logical,
                                width: slow_width,
                            },
                            scale,
                        ))
                }
                CpuBanks::Cores(cores) => banks.child(core_bank_view(
                    &model,
                    Bank {
                        name: "CORES".into(),
                        prefix: String::new(),
                        cores: (0..cores.len()).collect(),
                        logical,
                        width: CORE_BANK_ROW_WIDTH,
                    },
                    || CpuScale::Mac,
                )),
            }
        },
    )
}

/// One bank of cores: which cores, how it is named and labelled, and how wide.
struct Bank {
    name: String,
    prefix: String,
    /// The logical core of each bar, in order.
    cores: Vec<usize>,
    logical: usize,
    width: f32,
}

/// One bank: its name and average, then all its bars on one canvas, then a
/// label under every core the width has room for.
fn core_bank_view(model: &AppModel, bank: Bank, scale: impl Fn() -> CpuScale + 'static) -> View {
    let (tokens, snapshot) = (model.tokens, model.snapshot);
    let Bank {
        name,
        prefix,
        cores,
        logical,
        width,
    } = bank;
    let count = cores.len();
    let values = computed(move || {
        snapshot.with(|s| {
            s.as_ref().map_or_else(Vec::new, |s| {
                cores
                    .iter()
                    .map(|&core| (core, s.stats.cpu_usage.get(core).copied().unwrap_or(0.)))
                    .collect::<Vec<_>>()
            })
        })
    });
    let stride = core_label_stride(&prefix, count, width);
    let t = tokens.get();
    let mut captions = view().flex_row().gap(px(CORE_CELL_GAP));
    for number in 0..count {
        let caption = if number % stride == 0 {
            core_label(&prefix, number)
        } else {
            String::new()
        };
        captions = captions.child(
            view().flex_1().min_w(px(0.0)).child(
                text(caption)
                    .font_family(JETBRAINS_MONO)
                    .text_size(px(8.))
                    .text_color(rgb(t.silk_dim))
                    .text_center()
                    .whitespace_nowrap(),
            ),
        );
    }
    view()
        .w(px(width))
        .flex_none()
        .flex_col()
        .child(
            view()
                .flex_row()
                .justify_between()
                .child(label(&name, tokens))
                .child(label_of(
                    move || {
                        let average = values.with(|v| core_bank_share(v, logical, scale()));
                        format!("{average:.0}%")
                    },
                    tokens,
                )),
        )
        .child(core_bank(
            move || values.with(|v| v.iter().map(|&(_, value)| value).collect()),
            width,
            move || tokens.get(),
        ))
        .child(captions)
}

/// The memory gauge and its swap readout. With a breakdown it is a button that
/// opens and closes the seven items and the overlapping counters.
fn memory_window(model: &AppModel) -> AnyElement {
    let (tokens, snapshot, open) = (model.tokens, model.snapshot, model.memory_open);
    let has_breakdown = computed(move || {
        snapshot.with(|s| {
            s.as_ref()
                .is_some_and(|s| s.stats.memory_breakdown.is_some())
        })
    });
    let breakdown = computed(move || {
        snapshot.with(|s| {
            s.as_ref().and_then(|s| {
                s.stats
                    .memory_breakdown
                    .map(|memory| (memory, s.stats.memory_total.max(1)))
            })
        })
    });
    let model = model.clone();
    let section = model.clone();
    well_section(
        &section,
        move |well| {
            if has_breakdown.get() {
                well.test_id("memory-window")
                    .cursor(Cursor::Pointer)
                    .on_press(move || open.set(!open.get_untracked()))
            } else {
                well
            }
        },
        move || {
            vec![
                reading(
                    &model,
                    |s| {
                        let stats = &s.stats;
                        let (used, total) = (stats.memory_used, stats.memory_total.max(1));
                        (
                            format!("{:.1}", used as f64 / 1e9),
                            used as f64 / total as f64 > 0.92,
                            format!("{:.1}", stats.swap_used as f64 / 1e9),
                        )
                    },
                    move |(used, hot, swap)| {
                        view()
                            .flex_row()
                            .gap(px(10.))
                            .child(view().flex_1().child(label("MEM GB", tokens)).child(lit(
                                used.clone(),
                                22.,
                                *hot,
                                &tokens.get(),
                            )))
                            .child(readout("Swap GB", swap.clone(), tokens))
                    },
                ),
                meter(&model, METER_HEIGHT, |s| {
                    s.stats.memory_used as f32 / s.stats.memory_total.max(1) as f32 * 100.
                })
                .into_element(),
                dynamic(move || {
                    if !open.get() {
                        return None;
                    }
                    breakdown
                        .get()
                        .map(|(memory, total)| memory_breakdown_rows(memory, total, tokens))
                }),
                dynamic(move || {
                    has_breakdown.get().then(|| {
                        let hint = if open.get() {
                            "CLICK OR PRESS B TO COLLAPSE"
                        } else {
                            "CLICK OR PRESS B FOR BREAKDOWN"
                        };
                        view().child(label(hint, tokens))
                    })
                }),
            ]
        },
    )
}

fn memory_breakdown_rows(memory: MemoryBreakdown, total: u64, tokens: Signal<Tokens>) -> View {
    let mut rows = view().flex_col().gap(px(2.)).child(memory_group(
        "PHYSICAL PAGES",
        memory.total_bytes(),
        total,
        tokens,
    ));
    for (name, value) in memory_items(memory) {
        rows = rows.child(memory_row(name, value, total, tokens));
    }
    rows.child(label("OVERLAPPING COUNTERS · NOT ADDED", tokens))
        .child(memory_row(
            "of which Purgeable",
            memory.purgeable,
            total,
            tokens,
        ))
        .child(memory_row(
            "of which File cache",
            memory.file_cache,
            total,
            tokens,
        ))
}

fn memory_group(name: &str, value: u64, total: u64, tokens: Signal<Tokens>) -> View {
    view()
        .flex_row()
        .justify_between()
        .pt(px(3.))
        .child(label(name, tokens).text_color(move || rgb(tokens.get().base.silk)))
        .child(label(
            &format!(
                "{} · {:>4.1}%",
                bytes(value),
                memory_share(value, total) * 100.
            ),
            tokens,
        ))
}

fn memory_row(name: &str, value: u64, total: u64, tokens: Signal<Tokens>) -> View {
    let t = &tokens.get();
    let share = memory_share(value, total);
    view()
        .flex_col()
        .gap(px(2.))
        .py(px(1.))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .child(view().flex_1().child(label(name, tokens)))
                .child(
                    view()
                        .w(px(68.))
                        .child(label(&bytes(value), tokens).text_right()),
                )
                .child(
                    view().w(px(42.)).child(
                        text(format!("{:>4.1}%", share * 100.))
                            .text_color(rgb(t.silk_dim))
                            .text_right(),
                    ),
                ),
        )
        .child(bar_of(move || share, 3.0, move || tokens.get()))
}

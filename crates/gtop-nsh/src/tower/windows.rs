//! The disk, GPU, temperature and battery windows and the footer.

use super::*;

/// The disk's free space. A press on it opens the disk explorer.
pub(super) fn disk_window(model: &AppModel) -> AnyElement {
    let tokens = model.tokens;
    let (opener, readings) = (model.clone(), model.clone());
    well_section(
        model,
        move |well| {
            let t = tokens.get();
            let (well_color, rule_hi) = (t.well, t.rule_hi);
            let model = opener.clone();
            well.test_id("disk-open")
                .cursor(Cursor::Pointer)
                .on_press(move || disk::open_disk(&model))
                .hover(move |style| style.bg(rgb(well_color)).border_color(rgb(rule_hi)))
        },
        move || {
            vec![
                label("SSD GB", tokens).into_element(),
                reading(
                    &readings,
                    |s| {
                        let stats = &s.stats;
                        let value = if stats.disk_total_bytes > 0 {
                            format!(
                                "{:.0} / {:.0}",
                                stats.disk_used_bytes as f64 / 1e9,
                                stats.disk_total_bytes as f64 / 1e9
                            )
                        } else {
                            "N/A".into()
                        };
                        let fill =
                            stats.disk_used_bytes as f64 / stats.disk_total_bytes.max(1) as f64;
                        (value, fill > 0.92)
                    },
                    move |(value, hot)| lit(value.clone(), 22., *hot, &tokens.get()),
                ),
                meter(&readings, METER_HEIGHT, |s| {
                    s.stats.disk_used_bytes as f32 / s.stats.disk_total_bytes.max(1) as f32 * 100.
                })
                .into_element(),
                reading(
                    &readings,
                    |s| purgeable_label(s.stats.disk_purgeable_bytes),
                    move |purgeable| purgeable.as_deref().map(|text| label(text, tokens)),
                ),
                view()
                    .test_id("disk-open-hint")
                    .child(label("CLICK OR PRESS D FOR DISK", tokens))
                    .into_element(),
            ]
        },
    )
}

pub(super) fn gpu_window(model: &AppModel) -> AnyElement {
    let (tokens, model) = (model.tokens, model.clone());
    let section = model.clone();
    well_section(
        &section,
        |well| well,
        move || {
            vec![
                reading(
                    &model,
                    |s| {
                        let gpu = s.stats.gpus.first();
                        (
                            gpu.and_then(|gpu| gpu.utilization)
                                .map(|v| format!("{v:3.0}%"))
                                .unwrap_or_else(|| "N/A".into()),
                            gpu.and_then(|gpu| gpu.memory_used)
                                .map(|v| format!("{:.1}", v as f64 / 1e9))
                                .unwrap_or_else(|| "N/A".into()),
                        )
                    },
                    move |(util, memory)| {
                        view()
                            .flex_row()
                            .gap(px(10.))
                            .child(readout("GPU", util.clone(), tokens))
                            .child(readout("VRAM GB", memory.clone(), tokens))
                    },
                ),
                meter(&model, METER_HEIGHT, |s| {
                    s.stats
                        .gpus
                        .first()
                        .and_then(|gpu| gpu.utilization)
                        .unwrap_or(0.)
                })
                .into_element(),
            ]
        },
    )
}

/// Four limited temperatures, then the fans when there are any.
pub(super) fn temperature_window(model: &AppModel) -> AnyElement {
    let (tokens, model) = (model.tokens, model.clone());
    let section = model.clone();
    well_section(
        &section,
        |well| well,
        move || {
            vec![
                label("TEMPERATURE °C", tokens).into_element(),
                reading(
                    &model,
                    |s| {
                        TEMPERATURES.map(|(name, _)| {
                            s.stats
                                .temperatures
                                .iter()
                                .find(|v| v.name == name)
                                .map(|v| v.celsius)
                        })
                    },
                    move |values| {
                        let t = &tokens.get();
                        view()
                            .flex_row()
                            .gap(px(8.))
                            .children(TEMPERATURES.iter().zip(values).map(
                                |(&(name, limit), value)| {
                                    let reading = match value {
                                        Some(value) => {
                                            lit(format!("{value:2.0}"), 22., *value > limit, t)
                                        }
                                        None => lit("N/A", 22., false, t),
                                    };
                                    view().flex_1().child(reading).child(label(
                                        if name == "Battery" { "BAT" } else { name },
                                        tokens,
                                    ))
                                },
                            ))
                    },
                ),
                reading(
                    &model,
                    |s| {
                        s.stats
                            .fans
                            .iter()
                            .map(|fan| {
                                let (reading, hot) = fan_readout(fan);
                                (reading, hot, fan.index)
                            })
                            .collect::<Vec<_>>()
                    },
                    move |fans| {
                        if fans.is_empty() {
                            return Vec::new();
                        }
                        let t = &tokens.get();
                        vec![
                            label("FAN RPM", tokens).into_element(),
                            view()
                                .flex_row()
                                .gap(px(8.))
                                .children(fans.iter().map(|(reading, hot, index)| {
                                    view()
                                        .flex_1()
                                        .child(lit(reading.clone(), 22., *hot, t))
                                        .child(label(
                                            &format!("FAN {}", u16::from(*index) + 1),
                                            tokens,
                                        ))
                                }))
                                .into_element(),
                        ]
                    },
                ),
            ]
        },
    )
}

/// The temperatures the tower shows, with the limit above which each is hot.
pub(super) const TEMPERATURES: [(&str, f32); 4] =
    [("CPU", 90.), ("GPU", 90.), ("SSD", 70.), ("Battery", 45.)];

/// The battery's charge, its state and the system and battery power. Nothing
/// without a battery.
pub(super) fn battery_window(model: &AppModel) -> AnyElement {
    let (snapshot, model) = (model.snapshot, model.clone());
    let has_power =
        computed(move || snapshot.with(|s| s.as_ref().is_some_and(|s| s.stats.power.is_some())));
    dynamic(move || {
        if has_power.get() {
            battery_well(&model)
        } else {
            view().into_element()
        }
    })
}

pub(super) fn battery_well(model: &AppModel) -> AnyElement {
    let (tokens, model) = (model.tokens, model.clone());
    let section = model.clone();
    well_section(
        &section,
        |well| well,
        move || {
            let percent = |s: &Snapshot| s.stats.power.as_ref().map_or(0, |p| p.percent);
            let readouts = |s: &Snapshot| {
                s.stats
                    .power
                    .as_ref()
                    .map(battery_readouts)
                    .unwrap_or_default()
            };
            vec![
                view()
                    .flex_col()
                    .gap(px(4.))
                    .child(view().flex_row().items_center().gap(px(8.)).child(reading(
                        &model,
                        percent,
                        move |percent| readout("BATTERY", format!("{percent}%"), tokens),
                    )))
                    .child(meter(&model, METER_HEIGHT, move |s| percent(s) as f32))
                    .into_element(),
                reading(&model, readouts, move |[state, _, _]| {
                    readout("STATE", state.clone(), tokens)
                }),
                reading(&model, readouts, move |[_, system_watts, battery_watts]| {
                    view()
                        .flex_row()
                        .gap(px(8.))
                        .child(readout("NTB W", system_watts.clone(), tokens))
                        .child(readout("BAT W", battery_watts.clone(), tokens))
                }),
            ]
        },
    )
}

/// gtop's own CPU and memory, then the uptime and the network totals. The
/// GTOP SELF block waits for the first sample, as the GPUI tower does.
pub(super) fn footer(model: &AppModel) -> View {
    let (tokens, snapshot, owned) = (model.tokens, model.snapshot, model.clone());
    let ready = computed(move || snapshot.with(Option::is_some));
    view()
        .flex_col()
        .gap(px(8.))
        .test_id("tower-footer")
        .child(dynamic(move || {
            if ready.get() {
                gtop_self(&owned).into_element()
            } else {
                view().into_element()
            }
        }))
        .child(reading(
            model,
            |s| format!("UP {}", duration(s.stats.uptime)),
            move |up| label(up, tokens).whitespace_nowrap(),
        ))
        .child(reading(
            model,
            |s| {
                format!(
                    "NET ↓ {}/s ↑ {}/s",
                    bytes(s.stats.network_rx_bytes),
                    bytes(s.stats.network_tx_bytes)
                )
            },
            move |net| label(net, tokens).whitespace_nowrap(),
        ))
}

/// The GTOP SELF block of the footer: gtop's own CPU, memory and tick.
fn gtop_self(model: &AppModel) -> View {
    let (tokens, tick_ms, settings) = (model.tokens, model.tick_ms, model.settings);
    // The text, so a time that shows the same makes nothing again.
    let tick = computed(move || format!("{:.1}", tick_ms.get()));
    let own = |s: &Snapshot| s.processes.iter().position(|p| p.pid == std::process::id());
    view()
        .flex_col()
        .gap(px(5.))
        .px(px(4.))
        .pt(px(4.))
        .child(label("● GTOP SELF", tokens).text_color(move || rgb(tokens.get().base.silk)))
        .child(
            view()
                .flex_row()
                .gap(px(10.))
                .child(reading(
                    model,
                    move |s| {
                        gtop_self_cpu(
                            own(s).map(|at| s.processes[at].cpu_usage),
                            s.stats.cpu_usage.len(),
                            settings.with(|settings| settings.cpu_scale),
                        )
                    },
                    move |value| cost("CPU", value.clone(), "%", tokens),
                ))
                .child(reading(
                    model,
                    move |s| {
                        let memory = settings.with(|settings| settings.memory);
                        own(s)
                            .map(|at| {
                                format!("{:.0}", memory.shown(&s.processes[at]) as f64 / 1_000_000.)
                            })
                            .unwrap_or_else(|| "N/A".into())
                    },
                    move |value| cost("MEM", value.clone(), "MB", tokens),
                ))
                .child(dynamic(move || cost("TICK", tick.get(), "MS", tokens))),
        )
}

/// A name, its value in the status green, and its unit.
pub(super) fn cost(name: &str, value: String, unit: &str, tokens: Signal<Tokens>) -> View {
    let t = &tokens.get();
    view()
        .flex_row()
        .items_baseline()
        .gap(px(4.))
        .child(label(name, tokens))
        .child(
            text(value)
                .font_family(SILKSCREEN)
                .text_size(px(10.))
                .text_color(rgb(t.base.ok)),
        )
        .child(label(unit, tokens))
}

/// A reading with its name above it. A value ending in % or degrees keeps its
/// unit glyph.
pub(super) fn readout(name: &str, value: String, tokens: Signal<Tokens>) -> View {
    let t = &tokens.get();
    let display = if let Some(number) = value.strip_suffix('%') {
        lit_unit(number.to_string(), '%', 22., false, t)
    } else if let Some(number) = value.strip_suffix('°') {
        lit_unit(number.to_string(), '°', 22., false, t)
    } else {
        lit(value, 22., false, t)
    };
    view()
        .flex_1()
        .child(label(&name.to_uppercase(), tokens))
        .child(display)
}

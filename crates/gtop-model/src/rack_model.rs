//! Pure rack readouts: the numbers, labels and glyph geometry that the
//! GPUI tower draws. Nothing here builds a view.

use crate::palette;
use gtop_core::monitoring::{BatteryState, MemoryBreakdown, Power};

pub fn settings_escape_closes(key: &str, settings_open: bool, editing: bool) -> bool {
    key == "escape" && settings_open && !editing
}

pub fn toggles_memory_breakdown(key: &str) -> bool {
    key == "b"
}

pub fn gtop_self_cpu(cpu: Option<f32>, logical_cpus: usize, scale: palette::CpuScale) -> String {
    cpu.map(|value| crate::model::format_cpu_share(value as f64, logical_cpus, scale))
        .unwrap_or_else(|| "N/A".into())
}

pub fn battery_readouts(power: &Power) -> [String; 3] {
    let state = match power.state {
        BatteryState::Charging {
            minutes_to_full: Some(minutes),
        } => format!("FULL IN {}:{:02}", minutes / 60, minutes % 60),
        BatteryState::Charging {
            minutes_to_full: None,
        } => "CHARGING".into(),
        BatteryState::Discharging {
            minutes_to_empty: Some(minutes),
        } => format!("EMPTY IN {}:{:02}", minutes / 60, minutes % 60),
        BatteryState::Discharging {
            minutes_to_empty: None,
        } => "ON BATTERY".into(),
        BatteryState::Full => "FULL".into(),
        BatteryState::NotCharging => "NOT CHARGING".into(),
    };
    [
        state,
        power
            .system_watts
            .map(|watts| format!("{watts:.1}"))
            .unwrap_or_else(|| "N/A".into()),
        power
            .battery_watts
            .map(|watts| format!("{watts:+.1}"))
            .unwrap_or_else(|| "N/A".into()),
    ]
}

pub const UNIT_GLYPH_TOP: f32 = 0.155;

pub const UNIT_GLYPH_HEIGHT: f32 = 0.69;

pub const UNIT_GLYPH_WIDTH_RATIO: f32 = 10. / 14.;

#[derive(Clone, Copy)]
pub struct UnitGlyphBounds {
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

pub fn unit_glyph_bounds(size: f32) -> UnitGlyphBounds {
    let height = size * UNIT_GLYPH_HEIGHT;
    UnitGlyphBounds {
        top: size * UNIT_GLYPH_TOP,
        width: height * UNIT_GLYPH_WIDTH_RATIO,
        height,
    }
}

pub const UNIT_GLYPHS: [(char, [&str; 7]); 2] = [
    (
        '%',
        [
            "11000", "11001", "00010", "00100", "01000", "10011", "00011",
        ],
    ),
    (
        '°',
        [
            "01100", "10010", "10010", "01100", "00000", "00000", "00000",
        ],
    ),
];

pub fn core_time(seconds: f64) -> String {
    let minutes = seconds / 60.;
    if minutes >= 60. {
        format!("{} h {:02} min", minutes as u64 / 60, minutes as u64 % 60)
    } else {
        format!("{minutes:.1} min")
    }
}

pub fn vfd_digit_width(size: f32, characters: usize) -> f32 {
    size * 0.72 * characters.max(3) as f32
}

pub fn segment_fill(value: f32, n: usize) -> usize {
    if !value.is_finite() || n == 0 {
        return 0;
    }
    (value.clamp(0., 100.) / 100. * n as f32).round() as usize
}

pub const CPU_SEGMENT_GAP: f32 = 2.;

pub const CPU_OVERFLOW_WIDTH: f32 = 11.;

pub const CPU_OVERFLOW_GAP: f32 = 2.;

pub const CPU_MIN_SEGMENT_WIDTH: f32 = 1.;

pub fn cpu_segment_count(n: usize, width: f32, overflow: bool) -> usize {
    let reserved = if overflow {
        CPU_OVERFLOW_WIDTH + CPU_OVERFLOW_GAP
    } else {
        0.
    };
    let available = (width - reserved).max(0.);
    let fit = ((available + CPU_SEGMENT_GAP) / (CPU_MIN_SEGMENT_WIDTH + CPU_SEGMENT_GAP)).floor()
        as usize;
    n.min(fit)
}

pub fn core_label(prefix: &str, number: usize) -> String {
    format!("{prefix}{}", number + 1)
}

pub const CORE_BANK_ROW_WIDTH: f32 = 248.;

pub const CORE_BANK_MIN_WIDTH: f32 = 96.;

pub const CORE_BANK_FLEX_BASIS: f32 = 40.;

pub const CORE_BANK_GAP: f32 = 8.;

pub const CORE_CELL_GAP: f32 = 2.;

pub const CORE_LABEL_GLYPH_WIDTH: f32 = 4.8;

pub fn core_label_stride(prefix: &str, count: usize, bank_width: f32) -> usize {
    if count == 0 {
        return 1;
    }

    let label_width = core_label(prefix, count - 1).len() as f32 * CORE_LABEL_GLYPH_WIDTH;
    let cell_width = (bank_width - CORE_CELL_GAP * (count - 1) as f32) / count as f32;
    let label_center_spacing = cell_width + CORE_CELL_GAP;
    (label_width / label_center_spacing).ceil().max(1.) as usize
}

pub fn core_bank_share(
    values: &[(usize, f32)],
    logical_cpus: usize,
    scale: palette::CpuScale,
) -> f32 {
    let divisor = match scale {
        palette::CpuScale::Mac => logical_cpus.max(1),
        palette::CpuScale::Core => values.len().max(1),
    };
    values.iter().map(|(_, value)| value).sum::<f32>() / divisor as f32
}

pub fn hybrid_bank_widths(fast_count: usize, slow_count: usize) -> (f32, f32) {
    let total_count = (fast_count + slow_count).max(1) as f32;
    let available_width = CORE_BANK_ROW_WIDTH - CORE_BANK_GAP;
    let free_space = available_width - 2. * CORE_BANK_FLEX_BASIS;
    let mut fast_width = CORE_BANK_FLEX_BASIS + free_space * fast_count as f32 / total_count;
    let mut slow_width = available_width - fast_width;

    if fast_width < CORE_BANK_MIN_WIDTH {
        fast_width = CORE_BANK_MIN_WIDTH;
        slow_width = available_width - fast_width;
    } else if slow_width < CORE_BANK_MIN_WIDTH {
        slow_width = CORE_BANK_MIN_WIDTH;
        fast_width = available_width - slow_width;
    }

    (fast_width, slow_width)
}

/// Fan speed text, and whether the fan runs above 90 % of its top speed
pub fn fan_readout(fan: &gtop_core::monitoring::Fan) -> (String, bool) {
    if fan.rpm < 1. {
        return ("OFF".into(), false);
    }
    let hot = fan.max_rpm.is_some_and(|max| fan.rpm > max * 0.9);
    (format!("{:.0}", fan.rpm), hot)
}

pub fn memory_items(memory: MemoryBreakdown) -> [(&'static str, u64); 7] {
    [
        ("Wired", memory.wired),
        ("Active", memory.active),
        ("Compressed", memory.compressed),
        ("Inactive", memory.inactive),
        ("Speculative", memory.speculative),
        ("Free", memory.free),
        ("Other", memory.other),
    ]
}

pub fn memory_share(value: u64, total: u64) -> f32 {
    value as f32 / total.max(1) as f32
}

pub fn purgeable_label(bytes: u64) -> Option<String> {
    if bytes == 0 {
        None
    } else if bytes < 1_000_000_000 {
        Some("+<1 GB PURGEABLE".into())
    } else {
        Some(format!("+{:.0} GB PURGEABLE", bytes as f64 / 1e9))
    }
}

#[cfg(test)]
mod cpu_segment_tests {
    use super::{core_bank_share, segment_fill};

    #[test]
    pub fn hybrid_bank_label_uses_whole_mac_cpu_count() {
        let p_cores = [(0, 100.), (1, 100.)];
        assert_eq!(
            core_bank_share(&p_cores, 4, crate::palette::CpuScale::Mac),
            50.
        );
        assert_eq!(
            core_bank_share(&p_cores, 4, crate::palette::CpuScale::Core),
            100.
        );
        let e_cores = [(2, 0.), (3, 0.)];
        assert_eq!(
            core_bank_share(&e_cores, 4, crate::palette::CpuScale::Mac),
            0.
        );
        assert_eq!(
            core_bank_share(&e_cores, 4, crate::palette::CpuScale::Core),
            0.
        );
        assert_eq!(core_bank_share(&[], 4, crate::palette::CpuScale::Mac), 0.);
    }

    #[test]
    pub fn cpu_bar_fill_uses_one_core_as_full_scale() {
        assert_eq!(segment_fill(0., 18), 0);
        assert_eq!(segment_fill(54., 18), 10);
        assert_eq!(segment_fill(100., 18), 18);
        assert_eq!(segment_fill(104., 18), 18);
        assert_eq!(segment_fill(400., 18), 18);
        assert_eq!(segment_fill(f32::NAN, 18), 0);
        assert_eq!(segment_fill(-4., 18), 0);
    }
}

#[cfg(test)]
mod pure_tests {
    use super::*;
    #[test]
    fn memory_rows_partition_total_without_adding_attributes() {
        let memory = crate::test_data::snapshot().stats.memory_breakdown.unwrap();
        let rows = memory_items(memory);
        assert_eq!(
            rows.map(|(name, _)| name),
            [
                "Wired",
                "Active",
                "Compressed",
                "Inactive",
                "Speculative",
                "Free",
                "Other"
            ]
        );
        assert_eq!(
            rows.map(|(_, value)| value).into_iter().sum::<u64>(),
            32 << 30
        );
        assert_eq!(memory.total_bytes(), 32 << 30);
        assert_eq!(memory_share(8, 32), 0.25);
        assert!(toggles_memory_breakdown("b"));
        assert!(!toggles_memory_breakdown("m"));
    }

    #[test]
    fn fan_readout_shows_off_speed_and_hot_above_ninety_percent() {
        let fan = |rpm, max_rpm| gtop_core::monitoring::Fan {
            index: 0,
            rpm,
            max_rpm,
        };
        let read = |rpm, max| fan_readout(&fan(rpm, max));
        assert_eq!(read(0., Some(6000.)), ("OFF".into(), false));
        assert_eq!(read(0.5, Some(6000.)), ("OFF".into(), false));
        assert_eq!(read(2400.4, Some(6000.)), ("2400".into(), false));
        assert_eq!(read(5400., Some(6000.)), ("5400".into(), false));
        assert_eq!(read(5401., Some(6000.)), ("5401".into(), true));
        assert_eq!(read(7900., None), ("7900".into(), false));
    }

    #[test]
    fn battery_window_readouts_show_charge_time_and_signed_watts() {
        assert_eq!(
            battery_readouts(&Power {
                percent: 80,
                state: BatteryState::Charging {
                    minutes_to_full: Some(85),
                },
                system_watts: Some(70.411),
                battery_watts: Some(12.3),
                adapter_watts: Some(90),
            }),
            ["FULL IN 1:25", "70.4", "+12.3"]
        );
        assert_eq!(
            battery_readouts(&Power {
                percent: 80,
                state: BatteryState::Discharging {
                    minutes_to_empty: Some(240),
                },
                system_watts: Some(70.411),
                battery_watts: Some(-9.6),
                adapter_watts: None,
            }),
            ["EMPTY IN 4:00", "70.4", "-9.6"]
        );
        assert_eq!(
            battery_readouts(&Power {
                percent: 80,
                state: BatteryState::Charging {
                    minutes_to_full: None,
                },
                system_watts: Some(70.4),
                battery_watts: Some(12.3),
                adapter_watts: Some(90),
            }),
            ["CHARGING", "70.4", "+12.3"]
        );
        assert_eq!(
            battery_readouts(&Power {
                percent: 80,
                state: BatteryState::Discharging {
                    minutes_to_empty: None,
                },
                system_watts: Some(9.6),
                battery_watts: Some(-9.6),
                adapter_watts: None,
            }),
            ["ON BATTERY", "9.6", "-9.6"]
        );
    }

    #[test]
    fn purgeable_label_hides_zero_and_shows_small_positive_values() {
        assert_eq!(purgeable_label(0), None);
        assert_eq!(purgeable_label(1), Some("+<1 GB PURGEABLE".into()));
        assert_eq!(purgeable_label(27_926_528), Some("+<1 GB PURGEABLE".into()));
        assert_eq!(
            purgeable_label(1_000_000_000),
            Some("+1 GB PURGEABLE".into())
        );
    }

    #[test]
    fn core_labels_number_each_bank_from_one() {
        assert_eq!(super::core_label("P", 0), "P1");
        assert_eq!(super::core_label("P", 9), "P10");
        assert_eq!(super::core_label("E", 0), "E1");
        assert_eq!(super::core_label("E", 3), "E4");
        assert_eq!(super::core_label("", 0), "1");
    }

    #[test]
    fn core_label_stride_keeps_labels_inside_their_cells() {
        assert_eq!(super::core_label_stride("P", 12, 144.), 2);
        assert_eq!(super::core_label_stride("P", 24, 144.), 3);
        assert_eq!(super::core_label_stride("E", 4, 96.), 1);
        assert_eq!(super::core_label_stride("", 0, 248.), 1);
    }

    #[test]
    fn settings_escape_closes_from_button_focus_but_keeps_text_editing_behavior() {
        assert!(super::settings_escape_closes("escape", true, false));
        assert!(!super::settings_escape_closes("escape", true, true));
        assert!(!super::settings_escape_closes("enter", true, false));
    }

    #[test]
    fn vfd_unit_glyphs_match_the_5_by_7_design() {
        assert_eq!(
            UNIT_GLYPHS,
            [
                (
                    '%',
                    ["11000", "11001", "00010", "00100", "01000", "10011", "00011"]
                ),
                (
                    '°',
                    ["01100", "10010", "10010", "01100", "00000", "00000", "00000"]
                ),
            ]
        );
    }

    #[test]
    fn vfd_digit_box_keeps_three_and_four_character_values_on_one_line() {
        assert!((vfd_digit_width(42., 3) - 90.72).abs() < 0.001);
        assert!((vfd_digit_width(22., 4) - 63.36).abs() < 0.001);
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
use super::{BatteryState, Power};
#[cfg(any(target_os = "macos", test))]
use std::time::{Duration, Instant};

#[cfg(any(target_os = "macos", test))]
pub(super) type PowerSourceTimes = (Option<i64>, Option<i64>);

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BatteryPowerState {
    pub(super) is_charging: Option<bool>,
    pub(super) external_connected: Option<bool>,
}

#[derive(Clone, Copy)]
pub(crate) enum PowerSourceTimeRead {
    Cached,
    Fresh,
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy)]
struct CachedPowerSourceTimes {
    state: BatteryPowerState,
    read_at: Instant,
    times: PowerSourceTimes,
}

#[cfg(any(target_os = "macos", test))]
#[derive(Default)]
pub(super) struct PowerSourceTimeCache {
    cached: Option<CachedPowerSourceTimes>,
}

#[cfg(any(target_os = "macos", test))]
impl PowerSourceTimeCache {
    pub(super) fn read(
        &mut self,
        state: BatteryPowerState,
        now: Instant,
        read: PowerSourceTimeRead,
        source: impl FnOnce() -> PowerSourceTimes,
    ) -> PowerSourceTimes {
        if matches!(read, PowerSourceTimeRead::Cached) {
            if let Some(cached) = self.cached.filter(|cached| {
                cached.state == state && now.duration_since(cached.read_at) < Duration::from_secs(5)
            }) {
                return cached.times;
            }
        }

        let times = source();
        self.cached = Some(CachedPowerSourceTimes {
            state,
            read_at: now,
            times,
        });
        times
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct RawBattery {
    pub current_capacity: Option<i64>,
    pub max_capacity: Option<i64>,
    pub battery_installed: Option<bool>,
    pub is_charging: Option<bool>,
    pub external_connected: Option<bool>,
    pub fully_charged: Option<bool>,
    pub time_to_full: Option<i64>,
    pub time_to_empty: Option<i64>,
    pub voltage_mv: Option<i64>,
    pub amperage_ma: Option<i64>,
    pub adapter_watts: Option<i64>,
    pub system_load_mw: Option<i64>,
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
pub(super) fn power(raw: &RawBattery) -> Option<Power> {
    if raw.battery_installed == Some(false) {
        return None;
    }
    let current_capacity = raw.current_capacity?;
    let max_capacity = raw.max_capacity.filter(|value| *value > 0)?;
    let percent = if current_capacity <= 0 {
        0
    } else {
        ((i128::from(current_capacity) * 100 + i128::from(max_capacity) / 2)
            / i128::from(max_capacity))
        .clamp(0, 100) as u8
    };
    let minutes = |value: Option<i64>| {
        value
            .filter(|minutes| *minutes > 0)
            .and_then(|minutes| u32::try_from(minutes).ok())
    };
    let state = match (raw.external_connected, raw.fully_charged, raw.is_charging) {
        (Some(true), Some(true), _) => BatteryState::Full,
        (_, _, Some(true)) => BatteryState::Charging {
            minutes_to_full: minutes(raw.time_to_full),
        },
        _ if raw.amperage_ma.is_some_and(|amperage| amperage < 0) => BatteryState::Discharging {
            minutes_to_empty: minutes(raw.time_to_empty),
        },
        (Some(false), _, _) => BatteryState::Discharging {
            minutes_to_empty: minutes(raw.time_to_empty),
        },
        (Some(true), _, _) => BatteryState::NotCharging,
        _ => return None,
    };
    let battery_watts = raw
        .voltage_mv
        .zip(raw.amperage_ma)
        .map(|(voltage, amperage)| (voltage as f64 * amperage as f64 / 1_000_000.) as f32);
    let system_watts = raw
        .system_load_mw
        .filter(|watts| *watts > 0)
        .map(|watts| watts as f32 / 1_000.)
        .or_else(|| {
            if raw.external_connected != Some(false)
                || !matches!(&state, BatteryState::Discharging { .. })
            {
                return None;
            }
            raw.voltage_mv
                .zip(raw.amperage_ma)
                .map(|(voltage, amperage)| {
                    (voltage as f64 * amperage.unsigned_abs() as f64 / 1_000_000.) as f32
                })
        });

    Some(Power {
        percent,
        state,
        system_watts,
        battery_watts,
        adapter_watts: raw
            .adapter_watts
            .filter(|watts| *watts > 0)
            .and_then(|watts| u32::try_from(watts).ok()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn power_state(is_charging: bool, external_connected: bool) -> BatteryPowerState {
        BatteryPowerState {
            is_charging: Some(is_charging),
            external_connected: Some(external_connected),
        }
    }

    fn parsed_state(state: BatteryPowerState, times: PowerSourceTimes) -> BatteryState {
        power(&RawBattery {
            is_charging: state.is_charging,
            external_connected: state.external_connected,
            time_to_full: times.0,
            time_to_empty: times.1,
            ..raw()
        })
        .unwrap()
        .state
    }

    fn raw() -> RawBattery {
        RawBattery {
            current_capacity: Some(80),
            max_capacity: Some(100),
            battery_installed: Some(true),
            is_charging: Some(true),
            external_connected: Some(true),
            fully_charged: Some(false),
            time_to_full: Some(85),
            time_to_empty: Some(240),
            voltage_mv: Some(12_000),
            amperage_ma: Some(1_000),
            adapter_watts: Some(90),
            system_load_mw: Some(70_411),
        }
    }

    #[test]
    fn parses_charging_power_and_adapter_readings() {
        assert_eq!(
            power(&raw()),
            Some(Power {
                percent: 80,
                state: BatteryState::Charging {
                    minutes_to_full: Some(85),
                },
                system_watts: Some(70.411),
                battery_watts: Some(12.),
                adapter_watts: Some(90),
            })
        );
    }

    #[test]
    fn parses_discharging_power_with_signed_battery_watts() {
        let raw = RawBattery {
            is_charging: Some(false),
            external_connected: Some(false),
            system_load_mw: None,
            amperage_ma: Some(-800),
            ..raw()
        };
        assert_eq!(
            power(&raw),
            Some(Power {
                percent: 80,
                state: BatteryState::Discharging {
                    minutes_to_empty: Some(240),
                },
                system_watts: Some(9.6),
                battery_watts: Some(-9.6),
                adapter_watts: Some(90),
            })
        );
    }

    #[test]
    fn distinguishes_full_from_external_power_without_charging() {
        let mut raw = raw();
        raw.is_charging = Some(false);
        raw.fully_charged = Some(true);
        assert_eq!(power(&raw).unwrap().state, BatteryState::Full);

        raw.fully_charged = Some(false);
        assert_eq!(power(&raw).unwrap().state, BatteryState::NotCharging);
    }

    #[test]
    fn ignores_unknown_and_missing_times_and_optional_readings() {
        let raw = RawBattery {
            time_to_full: Some(-1),
            time_to_empty: None,
            voltage_mv: None,
            amperage_ma: None,
            adapter_watts: None,
            system_load_mw: Some(0),
            ..raw()
        };
        assert_eq!(
            power(&raw),
            Some(Power {
                percent: 80,
                state: BatteryState::Charging {
                    minutes_to_full: None,
                },
                system_watts: None,
                battery_watts: None,
                adapter_watts: None,
            })
        );
    }

    #[test]
    fn ignores_zero_negative_and_out_of_range_power_source_times() {
        for time in [Some(-1), Some(0), Some(i64::MAX), None] {
            let raw = RawBattery {
                time_to_full: time,
                ..raw()
            };
            assert_eq!(
                power(&raw).map(|value| value.state),
                Some(BatteryState::Charging {
                    minutes_to_full: None,
                })
            );
        }

        let raw = RawBattery {
            is_charging: Some(false),
            external_connected: Some(false),
            time_to_empty: Some(0),
            ..raw()
        };
        assert_eq!(
            power(&raw).map(|value| value.state),
            Some(BatteryState::Discharging {
                minutes_to_empty: None,
            })
        );
    }

    #[test]
    fn refreshes_charging_estimate_after_unplug_and_replug() {
        let start = Instant::now();
        let mut cache = PowerSourceTimeCache::default();
        let mut readings = [(Some(85), None), (None, Some(240)), (Some(-1), None)].into_iter();

        let times = cache.read(
            power_state(true, true),
            start,
            PowerSourceTimeRead::Cached,
            || readings.next().unwrap(),
        );
        assert_eq!(
            parsed_state(power_state(true, true), times),
            BatteryState::Charging {
                minutes_to_full: Some(85),
            }
        );

        let times = cache.read(
            power_state(false, false),
            start + Duration::from_secs(1),
            PowerSourceTimeRead::Cached,
            || readings.next().unwrap(),
        );
        assert_eq!(
            parsed_state(power_state(false, false), times),
            BatteryState::Discharging {
                minutes_to_empty: Some(240),
            }
        );

        let times = cache.read(
            power_state(true, true),
            start + Duration::from_secs(2),
            PowerSourceTimeRead::Cached,
            || readings.next().unwrap(),
        );
        assert_eq!(
            parsed_state(power_state(true, true), times),
            BatteryState::Charging {
                minutes_to_full: None,
            }
        );
    }

    #[test]
    fn refreshes_discharge_estimate_after_plug_and_unplug() {
        let start = Instant::now();
        let mut cache = PowerSourceTimeCache::default();
        let mut readings = [(None, Some(240)), (Some(85), None), (None, Some(-1))].into_iter();

        let times = cache.read(
            power_state(false, false),
            start,
            PowerSourceTimeRead::Cached,
            || readings.next().unwrap(),
        );
        assert_eq!(
            parsed_state(power_state(false, false), times),
            BatteryState::Discharging {
                minutes_to_empty: Some(240),
            }
        );

        let times = cache.read(
            power_state(true, true),
            start + Duration::from_secs(1),
            PowerSourceTimeRead::Cached,
            || readings.next().unwrap(),
        );
        assert_eq!(
            parsed_state(power_state(true, true), times),
            BatteryState::Charging {
                minutes_to_full: Some(85),
            }
        );

        let times = cache.read(
            power_state(false, false),
            start + Duration::from_secs(2),
            PowerSourceTimeRead::Cached,
            || readings.next().unwrap(),
        );
        assert_eq!(
            parsed_state(power_state(false, false), times),
            BatteryState::Discharging {
                minutes_to_empty: None,
            }
        );
    }

    #[test]
    fn reuses_same_state_estimate_inside_five_seconds() {
        let start = Instant::now();
        let mut cache = PowerSourceTimeCache::default();
        let mut calls = 0;

        let first = cache.read(
            power_state(true, true),
            start,
            PowerSourceTimeRead::Cached,
            || {
                calls += 1;
                (Some(85), None)
            },
        );
        let second = cache.read(
            power_state(true, true),
            start + Duration::from_millis(4_999),
            PowerSourceTimeRead::Cached,
            || {
                calls += 1;
                (Some(90), None)
            },
        );

        assert_eq!(first, (Some(85), None));
        assert_eq!(second, first);
        assert_eq!(calls, 1);
    }

    #[test]
    fn refreshes_same_state_estimate_after_five_seconds() {
        let start = Instant::now();
        let mut cache = PowerSourceTimeCache::default();
        let mut calls = 0;

        let first = cache.read(
            power_state(true, true),
            start,
            PowerSourceTimeRead::Cached,
            || {
                calls += 1;
                (Some(85), None)
            },
        );
        let second = cache.read(
            power_state(true, true),
            start + Duration::from_secs(5),
            PowerSourceTimeRead::Cached,
            || {
                calls += 1;
                (Some(-1), None)
            },
        );

        assert_eq!(first, (Some(85), None));
        assert_eq!(second, (Some(-1), None));
        assert_eq!(calls, 2);
    }

    #[test]
    fn forced_read_refreshes_cache_inside_five_seconds() {
        let start = Instant::now();
        let mut cache = PowerSourceTimeCache::default();
        let mut calls = 0;

        let first = cache.read(
            power_state(true, true),
            start,
            PowerSourceTimeRead::Cached,
            || {
                calls += 1;
                (Some(85), None)
            },
        );
        let forced = cache.read(
            power_state(true, true),
            start + Duration::from_secs(1),
            PowerSourceTimeRead::Fresh,
            || {
                calls += 1;
                (Some(90), None)
            },
        );
        let reused = cache.read(
            power_state(true, true),
            start + Duration::from_secs(2),
            PowerSourceTimeRead::Cached,
            || {
                calls += 1;
                (Some(95), None)
            },
        );

        assert_eq!(first, (Some(85), None));
        assert_eq!(forced, (Some(90), None));
        assert_eq!(reused, forced);
        assert_eq!(calls, 2);
    }

    #[test]
    fn prefers_system_load_over_battery_fallback() {
        let raw = RawBattery {
            is_charging: Some(false),
            external_connected: Some(false),
            system_load_mw: Some(70_411),
            amperage_ma: Some(-800),
            ..raw()
        };
        assert_eq!(power(&raw).unwrap().system_watts, Some(70.411));
    }

    #[test]
    fn ac_attached_discharge_without_system_load_keeps_notebook_watts_unknown() {
        for system_load_mw in [None, Some(0)] {
            let raw = RawBattery {
                is_charging: Some(false),
                external_connected: Some(true),
                fully_charged: Some(false),
                time_to_empty: Some(240),
                voltage_mv: Some(12_000),
                amperage_ma: Some(-800),
                system_load_mw,
                ..raw()
            };

            let power = power(&raw).unwrap();
            assert_eq!(
                power.state,
                BatteryState::Discharging {
                    minutes_to_empty: Some(240),
                }
            );
            assert_eq!(power.system_watts, None);
            assert_eq!(power.battery_watts, Some(-9.6));
        }
    }

    #[test]
    fn normalizes_capacity_units_and_rejects_missing_or_zero_maximum() {
        for (current_capacity, max_capacity, expected_percent) in [
            (80, 100, 80),
            (4_000, 5_000, 80),
            (50, 5_000, 1),
            (2, 3, 67),
            (6, 5, 100),
        ] {
            let raw = RawBattery {
                current_capacity: Some(current_capacity),
                max_capacity: Some(max_capacity),
                ..raw()
            };
            assert_eq!(
                power(&raw).map(|value| value.percent),
                Some(expected_percent)
            );
        }
        for max_capacity in [None, Some(0)] {
            let raw = RawBattery {
                current_capacity: Some(80),
                max_capacity,
                ..raw()
            };
            assert_eq!(power(&raw), None);
        }
    }

    #[test]
    fn rounds_half_capacity_percent_up() {
        let raw = RawBattery {
            current_capacity: Some(2_525),
            max_capacity: Some(5_000),
            ..raw()
        };

        assert_eq!(power(&raw).map(|value| value.percent), Some(51));
    }

    #[test]
    fn installed_flag_hides_absent_battery_but_zero_percent_stays_visible() {
        let absent = RawBattery {
            battery_installed: Some(false),
            current_capacity: Some(0),
            max_capacity: Some(5_000),
            ..raw()
        };
        assert_eq!(power(&absent), None);

        let empty = RawBattery {
            current_capacity: Some(0),
            max_capacity: Some(5_000),
            ..raw()
        };
        assert_eq!(power(&empty).map(|value| value.percent), Some(0));
    }

    #[test]
    fn ac_attached_battery_with_negative_current_is_discharging() {
        let raw = RawBattery {
            is_charging: Some(false),
            external_connected: Some(true),
            fully_charged: Some(false),
            amperage_ma: Some(-800),
            voltage_mv: Some(12_000),
            time_to_empty: Some(240),
            system_load_mw: Some(70_411),
            ..raw()
        };
        assert_eq!(
            power(&raw),
            Some(Power {
                percent: 80,
                state: BatteryState::Discharging {
                    minutes_to_empty: Some(240),
                },
                system_watts: Some(70.411),
                battery_watts: Some(-9.6),
                adapter_watts: Some(90),
            })
        );
    }

    #[test]
    fn ac_disconnected_not_charging_battery_is_discharging_without_current() {
        for amperage_ma in [None, Some(0)] {
            let raw = RawBattery {
                is_charging: Some(false),
                external_connected: Some(false),
                amperage_ma,
                ..raw()
            };

            assert_eq!(
                power(&raw).map(|value| value.state),
                Some(BatteryState::Discharging {
                    minutes_to_empty: Some(240),
                })
            );
        }
    }

    #[test]
    fn ac_connected_not_charging_battery_with_zero_current_is_not_charging() {
        let raw = RawBattery {
            is_charging: Some(false),
            external_connected: Some(true),
            fully_charged: Some(false),
            amperage_ma: Some(0),
            ..raw()
        };

        assert_eq!(
            power(&raw).map(|value| value.state),
            Some(BatteryState::NotCharging)
        );
    }

    #[test]
    fn zero_adapter_watts_are_not_a_valid_reading() {
        let raw = RawBattery {
            adapter_watts: Some(0),
            ..raw()
        };
        assert_eq!(power(&raw).unwrap().adapter_watts, None);
    }

    #[test]
    fn missing_battery_and_required_state_or_charge_return_none() {
        assert_eq!(power(&RawBattery::default()), None);
        assert_eq!(
            power(&RawBattery {
                current_capacity: Some(80),
                max_capacity: Some(100),
                ..RawBattery::default()
            }),
            None
        );
        assert_eq!(
            power(&RawBattery {
                external_connected: Some(true),
                ..RawBattery::default()
            }),
            None
        );
    }
}

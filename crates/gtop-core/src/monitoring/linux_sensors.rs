//! Fans, battery and physical disk traffic from the files of the Linux kernel.
//!
//! Each reader lists its devices once at the start and then reads only small files.

use super::battery::RawBattery;
use super::Fan;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

const HWMON_PATH: &str = "/sys/class/hwmon";
const POWER_SUPPLY_PATH: &str = "/sys/class/power_supply";
const BLOCK_PATH: &str = "/sys/block";

fn read_text(path: &Path) -> Option<String> {
    Some(fs::read_to_string(path).ok()?.trim().to_owned())
}

fn read_value<T: FromStr>(path: &Path) -> Option<T> {
    read_text(path)?.parse().ok()
}

/// The entries of a folder in the order of their names.
fn entries(root: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = fs::read_dir(root)
        .map(|dir| dir.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    paths.sort();
    paths
}

/// The fans of every hardware monitor.
#[derive(Debug)]
pub(super) struct Fans(Vec<(PathBuf, Option<f32>)>);

impl Fans {
    pub(super) fn new() -> Self {
        Self::beneath(Path::new(HWMON_PATH))
    }

    fn beneath(root: &Path) -> Self {
        Self(
            entries(root)
                .iter()
                .flat_map(|monitor| (1..=9).map(move |number| (monitor, number)))
                .filter_map(|(monitor, number)| {
                    let input = monitor.join(format!("fan{number}_input"));
                    input.exists().then(|| {
                        let max = read_value(&monitor.join(format!("fan{number}_max")));
                        (input, max.filter(|&rpm| rpm > 0.))
                    })
                })
                .collect(),
        )
    }

    pub(super) fn read(&self) -> Vec<Fan> {
        (0u8..)
            .zip(&self.0)
            .filter_map(|(index, (input, max_rpm))| {
                Some(Fan {
                    index,
                    rpm: read_value(input)?,
                    max_rpm: *max_rpm,
                })
            })
            .collect()
    }
}

/// The battery of the computer and what feeds it.
#[derive(Debug)]
pub(super) struct PowerSupplies {
    battery: Option<PathBuf>,
    adapters: Vec<PathBuf>,
    /// The power the whole computer draws, in microwatts.
    system_power: Option<PathBuf>,
}

impl PowerSupplies {
    pub(super) fn new() -> Self {
        Self::beneath(Path::new(POWER_SUPPLY_PATH), Path::new(HWMON_PATH))
    }

    fn beneath(supplies: &Path, monitors: &Path) -> Self {
        // A mouse or a headset has a battery too; its scope is "Device".
        let supplies: Vec<_> = entries(supplies)
            .into_iter()
            .filter(|supply| read_text(&supply.join("scope")).as_deref() != Some("Device"))
            .map(|supply| (read_text(&supply.join("type")), supply))
            .collect();
        let of_kind = |kinds: &[&str]| {
            supplies
                .iter()
                .filter(|(kind, _)| kind.as_deref().is_some_and(|kind| kinds.contains(&kind)))
                .map(|(_, supply)| supply.clone())
                .collect::<Vec<_>>()
        };
        Self {
            battery: of_kind(&["Battery"]).into_iter().next(),
            adapters: of_kind(&["Mains", "USB"]),
            system_power: entries(monitors).iter().find_map(|monitor| {
                (1..=9).find_map(|number| {
                    let label = read_text(&monitor.join(format!("power{number}_label")))?;
                    (label == "Total System Power")
                        .then(|| monitor.join(format!("power{number}_input")))
                })
            }),
        }
    }

    pub(super) fn read(&self) -> Option<RawBattery> {
        let battery = self.battery.as_deref()?;
        let number = |name: &str| read_value::<i64>(&battery.join(name));
        let status = read_text(&battery.join("status"));
        let status = status.as_deref();
        let voltage = number("voltage_now").filter(|&microvolts| microvolts > 0);
        // Some drivers give amperes and charge, some watts and energy.
        let current = number("current_now").or_else(|| {
            let watts = i128::from(number("power_now")?);
            i64::try_from(watts * 1_000_000 / i128::from(voltage?)).ok()
        });
        // The sign of the current differs between drivers, the status does not.
        let current = current.map(|current| match status {
            Some("Discharging") => -current.abs(),
            Some("Charging") => current.abs(),
            _ => current,
        });
        let (now, full, rate) = match number("charge_now") {
            Some(charge) => (Some(charge), number("charge_full"), current),
            None => (
                number("energy_now"),
                number("energy_full"),
                number("power_now"),
            ),
        };
        let minutes = |amount: Option<i64>| {
            let rate = rate.map(i64::abs).filter(|&rate| rate > 0)?;
            Some(amount?.checked_mul(60)? / rate)
        };
        let time = |name: &str| {
            number(name)
                .filter(|&seconds| seconds > 0)
                .map(|seconds| seconds / 60)
        };
        let online: Vec<_> = self
            .adapters
            .iter()
            .filter(|adapter| read_value(&adapter.join("online")) == Some(1))
            .collect();
        let external_connected = if self.adapters.is_empty() {
            status
                .filter(|&status| status != "Unknown")
                .map(|status| status != "Discharging")
        } else {
            Some(!online.is_empty())
        };
        let adapter_watts = online
            .iter()
            .filter_map(|adapter| {
                read_value::<i64>(&adapter.join("input_power_limit"))
                    .map(|microwatts| microwatts / 1_000_000)
                    .or_else(|| {
                        let volts = read_value::<i64>(&adapter.join("voltage_now"))? / 1000;
                        let amperes = read_value::<i64>(&adapter.join("current_max"))? / 1000;
                        Some(volts * amperes / 1_000_000)
                    })
            })
            .max();
        Some(RawBattery {
            current_capacity: number("capacity"),
            max_capacity: Some(100),
            battery_installed: number("present").map(|present| present == 1),
            is_charging: status.map(|status| status == "Charging"),
            external_connected,
            fully_charged: status.map(|status| status == "Full"),
            time_to_full: time("time_to_full_now")
                .or_else(|| minutes(Some(full?.saturating_sub(now?)))),
            time_to_empty: time("time_to_empty_now").or_else(|| minutes(now)),
            voltage_mv: voltage.map(|microvolts| microvolts / 1000),
            amperage_ma: current.map(|microamperes| microamperes / 1000),
            adapter_watts,
            system_load_mw: self
                .system_power
                .as_deref()
                .and_then(read_value::<i64>)
                .map(|microwatts| microwatts / 1000),
        })
    }
}

/// The physical disks inside the computer.
#[derive(Debug)]
pub(super) struct BlockDevices(Vec<PathBuf>);

impl BlockDevices {
    pub(super) fn new() -> Self {
        Self::beneath(Path::new(BLOCK_PATH))
    }

    fn beneath(root: &Path) -> Self {
        Self(
            entries(root)
                .iter()
                // An encrypted, compressed or loop disk has no device of its own: its
                // traffic already counts on the disk below it.
                .filter(|disk| {
                    fs::canonicalize(disk.join("device")).is_ok_and(|device| {
                        !device
                            .components()
                            .any(|part| part.as_os_str().to_string_lossy().starts_with("usb"))
                    })
                })
                .map(|disk| disk.join("stat"))
                .collect(),
        )
    }

    /// Bytes read and written since the start of the system.
    pub(super) fn totals(&self) -> Option<(u64, u64)> {
        self.0
            .iter()
            .map(|stat| transferred(&fs::read_to_string(stat).ok()?))
            .try_fold((0, 0), |(read, written), disk| {
                let disk = disk?;
                Some((read + disk.0, written + disk.1))
            })
            .filter(|_| !self.0.is_empty())
    }
}

/// Bytes read and written, from the sector counts of a `stat` file. The kernel
/// counts sectors of 512 bytes for every disk.
fn transferred(stat: &str) -> Option<(u64, u64)> {
    let mut fields = stat
        .split_whitespace()
        .map(|field| field.parse::<u64>().ok());
    let read = fields.nth(2)??;
    let written = fields.nth(3)??;
    Some((read * 512, written * 512))
}

#[cfg(test)]
mod tests {
    use super::super::battery::power;
    use super::super::BatteryState;
    use super::*;

    fn device(root: &Path, name: &str, files: &[(&str, &str)]) {
        fs::create_dir_all(root.join(name)).unwrap();
        for (file, text) in files {
            fs::write(root.join(name).join(file), format!("{text}\n")).unwrap();
        }
    }

    #[test]
    fn fans_have_their_speed_and_top_speed() {
        let root = tempfile::tempdir().unwrap();
        device(root.path(), "hwmon0", &[("temp1_input", "30000")]);
        device(
            root.path(),
            "hwmon1",
            &[
                ("fan1_input", "4055"),
                ("fan1_max", "6898"),
                ("fan2_input", "0"),
            ],
        );
        let fan = |index, rpm, max_rpm| Fan {
            index,
            rpm,
            max_rpm,
        };
        assert_eq!(
            Fans::beneath(root.path()).read(),
            [fan(0, 4055., Some(6898.)), fan(1, 0., None)]
        );
    }

    #[test]
    fn a_battery_with_charge_and_a_full_system_reading() {
        let root = tempfile::tempdir().unwrap();
        let (supplies, monitors) = (root.path().join("s"), root.path().join("m"));
        device(
            &supplies,
            "macsmc-ac",
            &[
                ("type", "Mains"),
                ("online", "1"),
                ("input_power_limit", "61000000"),
            ],
        );
        device(
            &supplies,
            "a-mouse",
            &[("type", "Battery"), ("scope", "Device"), ("capacity", "5")],
        );
        let battery = |status, current| {
            device(
                &supplies,
                "macsmc-battery",
                &[
                    ("type", "Battery"),
                    ("scope", "System"),
                    ("status", status),
                    ("present", "1"),
                    ("capacity", "80"),
                    ("voltage_now", "12000000"),
                    ("current_now", current),
                    ("charge_now", "4000000"),
                    ("charge_full", "5000000"),
                ],
            );
        };
        device(
            &monitors,
            "hwmon3",
            &[
                ("power1_label", "Total System Power"),
                ("power1_input", "14571495"),
            ],
        );
        let read = || power(&PowerSupplies::beneath(&supplies, &monitors).read().unwrap()).unwrap();

        battery("Charging", "2000000");
        let charging = read();
        assert_eq!(charging.percent, 80);
        assert_eq!(
            charging.state,
            BatteryState::Charging {
                minutes_to_full: Some(30)
            }
        );
        assert_eq!(charging.battery_watts, Some(24.));
        assert_eq!(charging.system_watts, Some(14.571));
        assert_eq!(charging.adapter_watts, Some(61));

        battery("Full", "0");
        assert_eq!(read().state, BatteryState::Full);

        // This driver gives a positive current while the battery empties.
        device(&supplies, "macsmc-ac", &[("online", "0")]);
        battery("Discharging", "1000000");
        let discharging = read();
        assert_eq!(
            discharging.state,
            BatteryState::Discharging {
                minutes_to_empty: Some(240)
            }
        );
        assert_eq!(discharging.battery_watts, Some(-12.));
        assert_eq!(discharging.adapter_watts, None);
    }

    #[test]
    fn a_battery_with_energy_only() {
        let root = tempfile::tempdir().unwrap();
        device(
            root.path(),
            "BAT0",
            &[
                ("type", "Battery"),
                ("status", "Discharging"),
                ("capacity", "50"),
                ("voltage_now", "10000000"),
                ("power_now", "20000000"),
                ("energy_now", "30000000"),
                ("energy_full", "60000000"),
            ],
        );
        let raw = PowerSupplies::beneath(root.path(), root.path())
            .read()
            .unwrap();
        let power = power(&raw).unwrap();
        assert_eq!(
            power.state,
            BatteryState::Discharging {
                minutes_to_empty: Some(90)
            }
        );
        assert_eq!(power.battery_watts, Some(-20.));
        assert_eq!(power.system_watts, Some(20.));
    }

    #[test]
    fn a_computer_without_a_battery_has_no_reading() {
        let root = tempfile::tempdir().unwrap();
        device(root.path(), "AC", &[("type", "Mains"), ("online", "1")]);
        assert!(PowerSupplies::beneath(root.path(), root.path())
            .read()
            .is_none());
    }

    #[test]
    fn traffic_counts_once_on_the_disks_inside() {
        let root = tempfile::tempdir().unwrap();
        let (block, hardware) = (root.path().join("block"), root.path().join("devices"));
        let disk = |name: &str, stat: &str, parent: Option<&str>| {
            device(&block, name, &[("stat", stat)]);
            if let Some(parent) = parent {
                fs::create_dir_all(hardware.join(parent)).unwrap();
                std::os::unix::fs::symlink(hardware.join(parent), block.join(name).join("device"))
                    .unwrap();
            }
        };
        disk(
            "nvme0n1",
            "  231547 27864 100 133874 1187083 358509 40 160797 0",
            Some("nvme0"),
        );
        disk("dm-0", "1 1 100 1 1 1 40 1 0", None);
        disk("sda", "1 1 7 1 1 1 7 1 0", Some("usb2/2-1"));
        assert_eq!(
            BlockDevices::beneath(&block).totals(),
            Some((100 * 512, 40 * 512))
        );
        assert_eq!(BlockDevices(Vec::new()).totals(), None);
    }
}

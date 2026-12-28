//! Temperature monitoring
//!
//! Machines expose dozens of sensors with driver-specific labels, such as
//! "PMU tdie3" on Apple silicon or "coretemp Package id 0" on Linux. Each one
//! is sorted into a component group by its label, and the panel shows the
//! hottest sensor of every group.

use super::{Fan, Temperature};
use std::time::{Duration, Instant};
use sysinfo::Components;

/// Reading a sensor takes most of a millisecond on macOS, so sensors are read
/// less often than processes
const REFRESH_INTERVAL: Duration = Duration::from_secs(5);

/// Component groups and the label fragments that identify their sensors,
/// matched case-insensitively
const GROUPS: [(&str, &[&str]); 4] = [
    ("CPU", &["tdie", "package id", "tctl", "cpu"]),
    ("GPU", &["gpu", "amdgpu", "nouveau"]),
    ("SSD", &["nand", "nvme", "ssd"]),
    ("Battery", &["battery"]),
];

/// Monitors the temperature sensors that belong to a known group
#[derive(Debug)]
pub struct TemperatureMonitor {
    components: Components,
    /// Index into `GROUPS` for each sensor in `components`
    groups: Vec<Option<usize>>,
    refreshed_at: Option<Instant>,
    readings: Vec<Temperature>,
    fans: Vec<Fan>,
    #[cfg(target_os = "macos")]
    gpu: Option<super::smc::GpuTemperature>,
    #[cfg(target_os = "linux")]
    fan_files: super::linux_sensors::Fans,
}

impl Default for TemperatureMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl TemperatureMonitor {
    /// Lists the sensors once; they do not change while the application runs. Reads
    /// them too, so the first sample does not wait for them.
    pub fn new() -> Self {
        let components = Components::new_with_refreshed_list();
        let groups = components
            .iter()
            .map(|component| group_of(component.label()))
            .collect();
        let mut monitor = Self {
            components,
            groups,
            refreshed_at: None,
            readings: Vec::new(),
            fans: Vec::new(),
            #[cfg(target_os = "macos")]
            gpu: super::smc::GpuTemperature::new(),
            #[cfg(target_os = "linux")]
            fan_files: super::linux_sensors::Fans::new(),
        };
        monitor.collect();
        monitor
    }

    /// Returns the hottest reading of every group that has a sensor
    pub fn collect(&mut self) -> Vec<Temperature> {
        if self
            .refreshed_at
            .is_some_and(|at| at.elapsed() < REFRESH_INTERVAL)
        {
            return self.readings.clone();
        }

        let mut hottest: [Option<f32>; GROUPS.len()] = [None; GROUPS.len()];
        for (component, group) in self.components.iter_mut().zip(&self.groups) {
            let Some(group) = *group else { continue };
            component.refresh();
            if let Some(celsius) = component.temperature().filter(|c| c.is_finite()) {
                hottest[group] = Some(hottest[group].map_or(celsius, |h| h.max(celsius)));
            }
        }

        #[cfg(target_os = "macos")]
        {
            self.fans = self.gpu.as_ref().map(|smc| smc.fans()).unwrap_or_default();
        }

        #[cfg(target_os = "linux")]
        {
            self.fans = self.fan_files.read();
        }

        #[cfg(target_os = "macos")]
        if let Some(celsius) = self.gpu.as_ref().and_then(|gpu| gpu.hottest()) {
            hottest[1] = Some(hottest[1].map_or(celsius, |h| h.max(celsius)));
        }

        self.readings = GROUPS
            .iter()
            .zip(hottest)
            .filter_map(|((name, _), celsius)| {
                Some(Temperature {
                    name: name.to_string(),
                    celsius: celsius?,
                })
            })
            .collect();
        self.refreshed_at = Some(Instant::now());
        self.readings.clone()
    }

    /// Fan speeds from the last `collect`; empty when the machine reports no fan
    pub fn fans(&self) -> Vec<Fan> {
        self.fans.clone()
    }
}

fn group_of(label: &str) -> Option<usize> {
    if let Some(group) = soc_die_group(label) {
        return GROUPS.iter().position(|(name, _)| *name == group);
    }
    let label = label.to_lowercase();
    GROUPS
        .iter()
        .position(|(_, fragments)| fragments.iter().any(|f| label.contains(f)))
}

/// The group of an Apple silicon sensor on Linux, whose label ends with the name of
/// its SMC key, such as "SoC die Tp0V". The M3 family names the sensors of its fast
/// cores `Tf0` and `Tf4`, and of its GPU `Tf1` and `Tf2`.
fn soc_die_group(label: &str) -> Option<&'static str> {
    let (_, key) = label.split_once("SoC die ")?;
    match key.as_bytes() {
        [b'T', b'e' | b'p', ..] | [b'T', b'f', b'0' | b'4', ..] => Some("CPU"),
        [b'T', b'g' | b'G', ..] | [b'T', b'f', b'1' | b'2', ..] => Some("GPU"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_sensors_into_groups_by_label() {
        let name = |label| group_of(label).map(|i| GROUPS[i].0);
        assert_eq!(name("PMU tdie3"), Some("CPU"));
        assert_eq!(name("coretemp Package id 0"), Some("CPU"));
        assert_eq!(name("amdgpu edge"), Some("GPU"));
        assert_eq!(name("NAND CH0 temp"), Some("SSD"));
        assert_eq!(name("gas gauge battery"), Some("Battery"));
        assert_eq!(name("PMU tdev1"), None);
        assert_eq!(name("macsmc_hwmon SoC die Te05"), Some("CPU"));
        assert_eq!(name("macsmc_hwmon SoC die Tf44"), Some("CPU"));
        assert_eq!(name("macsmc_hwmon SoC die Tf14"), Some("GPU"));
        assert_eq!(name("macsmc_hwmon SoC die Tf34"), None);
        assert_eq!(name("macsmc_hwmon Battery Hotspot"), Some("Battery"));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn fan_speeds_are_plausible() {
        let mut monitor = TemperatureMonitor::new();
        monitor.collect();
        for fan in monitor.fans() {
            assert!((0.0..20_000.0).contains(&fan.rpm), "fan reads {}", fan.rpm);
            if let Some(max) = fan.max_rpm {
                assert!(max > 0., "top speed {max}");
            }
        }
    }

    #[test]
    fn readings_are_plausible() {
        for reading in TemperatureMonitor::new().collect() {
            assert!(
                (-40.0..150.0).contains(&reading.celsius),
                "{} reads {}",
                reading.name,
                reading.celsius
            );
        }
    }
}

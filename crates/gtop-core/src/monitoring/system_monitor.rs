//! System statistics monitoring
//!
//! This module handles collection and monitoring of system-wide statistics
//! including CPU, memory, network, and disk usage.

use super::{GpuMonitor, InterfaceBytes, PowerSourceTimeRead, SystemStats, TemperatureMonitor};
use std::fmt::Debug;
use std::path::Path;
use std::time::{Duration, Instant};
use sysinfo::{Disk, DiskRefreshKind, Disks, System};

#[cfg(target_os = "macos")]
use std::{collections::HashMap, ffi::CString, os::unix::ffi::OsStrExt, path::PathBuf};

/// How long the disk entries are kept. On macOS every sample reads the free space
/// itself, so only the total and the purgeable estimate age, and that estimate is a
/// slow question to a system service. Elsewhere the free space ages with them.
const DISK_REFRESH: Duration =
    Duration::from_secs(if cfg!(target_os = "macos") { 300 } else { 60 });

#[derive(Clone, Copy)]
struct DiskCapacity {
    total_bytes: u64,
    free_bytes: u64,
    purgeable_bytes: u64,
}

#[derive(Default)]
struct DiskStats {
    total_bytes: u64,
    used_bytes: u64,
    free_bytes: u64,
    purgeable_bytes: u64,
}

#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, Default)]
struct DiskSample {
    real_free_bytes: Option<u64>,
    purgeable_bytes: Option<u64>,
}

#[cfg(target_os = "macos")]
impl DiskSample {
    fn paired(important_free_bytes: u64, real_free_bytes: u64) -> Self {
        Self {
            real_free_bytes: Some(real_free_bytes),
            purgeable_bytes: Some(important_free_bytes.saturating_sub(real_free_bytes)),
        }
    }

    fn refresh_pair(&mut self, important_free_bytes: u64, real_free_bytes: Option<u64>) {
        if let Some(real_free_bytes) = real_free_bytes {
            *self = Self::paired(important_free_bytes, real_free_bytes);
        } else {
            self.purgeable_bytes = None;
        }
    }

    fn live_free(&mut self, reading: Option<u64>) -> Option<u64> {
        if let Some(real_free_bytes) = reading {
            self.real_free_bytes = Some(real_free_bytes);
        }
        self.real_free_bytes
    }
}

/// Monitors system-wide statistics
#[derive(Debug)]
pub struct SystemMonitor {
    /// Tracks network usage between updates
    last_network_update: (Instant, u64, u64),
    network_interfaces: std::collections::BTreeSet<String>,
    network_totals: Option<(u64, u64)>,
    /// Reads the GPUs found at start-up
    gpu_monitor: GpuMonitor,
    /// Reads the temperature sensors
    temperature_monitor: TemperatureMonitor,
    disks_refreshed_at: Option<Instant>,
    #[cfg(target_os = "macos")]
    storage_drivers: super::iokit::StorageDrivers,
    #[cfg(target_os = "linux")]
    storage_drivers: super::linux_sensors::BlockDevices,
    #[cfg(target_os = "linux")]
    power_supplies: super::linux_sensors::PowerSupplies,
    #[cfg(target_os = "macos")]
    disk_samples: HashMap<PathBuf, DiskSample>,
}

impl SystemMonitor {
    /// Creates a new system monitor instance
    ///
    /// # Arguments
    ///
    /// * `networks` - The interface counters the first rates are measured from
    pub fn new(networks: &InterfaceBytes) -> Self {
        let (initial_rx, initial_tx) = network_totals(networks.values().copied());
        Self {
            last_network_update: (Instant::now(), initial_rx, initial_tx),
            network_interfaces: networks.keys().cloned().collect(),
            network_totals: None,
            gpu_monitor: GpuMonitor::new(),
            temperature_monitor: TemperatureMonitor::new(),
            disks_refreshed_at: None,
            #[cfg(target_os = "macos")]
            storage_drivers: super::iokit::StorageDrivers::new(),
            #[cfg(target_os = "linux")]
            storage_drivers: super::linux_sensors::BlockDevices::new(),
            #[cfg(target_os = "linux")]
            power_supplies: super::linux_sensors::PowerSupplies::new(),
            #[cfg(target_os = "macos")]
            disk_samples: HashMap::new(),
        }
    }

    /// Collects current system statistics
    ///
    /// # Arguments
    ///
    /// * `sys` - System information provider
    pub fn collect_stats(
        &mut self,
        sys: &System,
        networks: &InterfaceBytes,
        disks: &Disks,
    ) -> SystemStats {
        self.collect_stats_with_power_source_time_read(
            sys,
            networks,
            disks,
            PowerSourceTimeRead::Cached,
        )
    }

    pub(crate) fn collect_stats_with_power_source_time_read(
        &mut self,
        sys: &System,
        networks: &InterfaceBytes,
        disks: &Disks,
        _power_source_time_read: PowerSourceTimeRead,
    ) -> SystemStats {
        let (network_rx, network_tx) = self.network_rates(
            networks.keys().cloned().collect(),
            network_totals(networks.values().copied()),
            Instant::now(),
        );
        let disk_stats = self.calculate_disk_stats_with(disks, real_free_bytes);
        let load_average = System::load_average();
        #[cfg(target_os = "macos")]
        let memory_breakdown = super::memory_macos::sample().map(|(pages, page_size)| {
            super::memory::breakdown(pages, page_size, sys.total_memory())
        });
        #[cfg(not(target_os = "macos"))]
        let memory_breakdown = None;

        SystemStats {
            cpu_usage: sys.cpus().iter().map(|cpu| cpu.cpu_usage()).collect(),
            memory_total: sys.total_memory(),
            memory_used: sys.used_memory(),
            swap_used: sys.used_swap(),
            memory_free: sys.total_memory() - sys.used_memory(),
            memory_cached: 0,
            memory_breakdown,
            uptime: System::uptime(),
            load_avg: [load_average.one, load_average.five, load_average.fifteen],
            network_totals: self.network_totals,
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            disk_io_totals: self.storage_drivers.totals(),
            #[cfg(not(any(target_os = "macos", target_os = "linux")))]
            disk_io_totals: None,
            network_rx_bytes: network_rx,
            network_tx_bytes: network_tx,
            disk_total_bytes: disk_stats.total_bytes,
            disk_used_bytes: disk_stats.used_bytes,
            disk_free_bytes: disk_stats.free_bytes,
            disk_purgeable_bytes: disk_stats.purgeable_bytes,
            gpus: self.gpu_monitor.collect(),
            temperatures: self.temperature_monitor.collect(),
            fans: self.temperature_monitor.fans(),
            #[cfg(target_os = "macos")]
            power: super::iokit::read_battery(_power_source_time_read)
                .as_ref()
                .and_then(super::battery::power),
            #[cfg(target_os = "linux")]
            power: self
                .power_supplies
                .read()
                .as_ref()
                .and_then(super::battery::power),
            #[cfg(not(any(target_os = "macos", target_os = "linux")))]
            power: None,
        }
    }

    /// Rebuilds the disk entries every [`DISK_REFRESH`] to read fresh capacity values.
    pub fn refresh_disks(&mut self, disks: &mut Disks) {
        self.refresh_disks_with(disks, Instant::now, Self::list_disks, real_free_bytes);
    }

    /// Lists the disks with their capacity.
    pub fn list_disks() -> Disks {
        Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing().with_storage())
    }

    /// Starts with disks that were just listed, so the first sample does not list them again.
    pub fn take_disks(&mut self, disks: &mut Disks, listed: Disks) {
        self.refresh_disks_with(disks, Instant::now, || listed, real_free_bytes);
    }

    fn refresh_disks_with(
        &mut self,
        disks: &mut Disks,
        clock: impl Fn() -> Instant,
        refresh: impl FnOnce() -> Disks,
        read_free: impl FnMut(&Path) -> Option<u64>,
    ) {
        let now = clock();
        if self
            .disks_refreshed_at
            .is_some_and(|refreshed_at| now.duration_since(refreshed_at) < DISK_REFRESH)
        {
            return;
        }
        *disks = refresh();
        #[cfg(target_os = "macos")]
        {
            let mut read_free = read_free;
            let mut samples = HashMap::new();
            for disk in disks.iter().filter(|disk| Self::is_shown(disk)) {
                let path = disk.mount_point().to_path_buf();
                let real_free_bytes = read_free(&path);
                let previous = self.disk_samples.get(&path).copied().unwrap_or_default();
                let mut sample = previous;
                sample.refresh_pair(disk.available_space(), real_free_bytes);
                samples.insert(path, sample);
            }
            self.disk_samples = samples;
        }
        #[cfg(not(target_os = "macos"))]
        let _ = read_free;
        // The cooldown starts when the slow refresh finishes, not when it starts.
        self.disks_refreshed_at = Some(clock());
    }

    /// Whether a disk counts toward the storage panel. Windows shows every disk.
    fn is_shown(disk: &Disk) -> bool {
        cfg!(target_os = "windows") || disk.mount_point() == Path::new("/")
    }

    /// Byte rates since the previous reading, or zeros while the interface set changes.
    fn network_rates(
        &mut self,
        interfaces: std::collections::BTreeSet<String>,
        (current_rx, current_tx): (u64, u64),
        now: Instant,
    ) -> (u64, u64) {
        self.network_totals = stable_network_totals(
            &self.network_interfaces,
            &interfaces,
            (current_rx, current_tx),
        );
        self.network_interfaces = interfaces;
        let elapsed = now.duration_since(self.last_network_update.0).as_secs_f64();
        let rx_rate = rate(current_rx, self.last_network_update.1, elapsed);
        let tx_rate = rate(current_tx, self.last_network_update.2, elapsed);

        self.last_network_update = (now, current_rx, current_tx);
        if self.network_totals.is_some() {
            (rx_rate, tx_rate)
        } else {
            (0, 0)
        }
    }

    fn calculate_disk_stats_with(
        &mut self,
        disks: &Disks,
        read_free: impl FnMut(&Path) -> Option<u64>,
    ) -> DiskStats {
        #[cfg(target_os = "macos")]
        let mut read_free = read_free;
        #[cfg(not(target_os = "macos"))]
        let _ = read_free;

        let mut capacities = Vec::new();
        for disk in disks.iter().filter(|disk| Self::is_shown(disk)) {
            #[cfg(target_os = "macos")]
            {
                let sample = self
                    .disk_samples
                    .entry(disk.mount_point().to_path_buf())
                    .or_default();
                if sample.live_free(read_free(disk.mount_point())).is_none() {
                    return DiskStats::default();
                }
                let Some(capacity) = disk_capacity(disk.total_space(), sample) else {
                    return DiskStats::default();
                };
                capacities.push(capacity);
            };
            #[cfg(not(target_os = "macos"))]
            capacities.push(DiskCapacity {
                total_bytes: disk.total_space(),
                free_bytes: disk.available_space(),
                purgeable_bytes: 0,
            });
        }
        aggregate_disk_capacities(capacities)
    }
}

/// Received and transmitted bytes summed over every interface's counters.
fn network_totals(counters: impl Iterator<Item = (u64, u64)>) -> (u64, u64) {
    counters.fold((0, 0), |(rx, tx), (data_rx, data_tx)| {
        (rx + data_rx, tx + data_tx)
    })
}

fn rate(current: u64, previous: u64, elapsed_seconds: f64) -> u64 {
    (current.saturating_sub(previous) as f64 / elapsed_seconds) as u64
}

#[cfg(target_os = "macos")]
fn disk_capacity(total_bytes: u64, sample: &DiskSample) -> Option<DiskCapacity> {
    Some(DiskCapacity {
        total_bytes,
        free_bytes: sample.real_free_bytes?,
        purgeable_bytes: sample.purgeable_bytes.unwrap_or_default(),
    })
}

fn aggregate_disk_capacities(capacities: impl IntoIterator<Item = DiskCapacity>) -> DiskStats {
    capacities
        .into_iter()
        .fold(DiskStats::default(), |mut stats, disk| {
            stats.total_bytes += disk.total_bytes;
            stats.free_bytes += disk.free_bytes;
            stats.used_bytes += disk.total_bytes.saturating_sub(disk.free_bytes);
            stats.purgeable_bytes += disk.purgeable_bytes;
            stats
        })
}

#[cfg(target_os = "macos")]
fn macos_free_bytes(mount_point: &Path) -> Option<u64> {
    let path = CString::new(mount_point.as_os_str().as_bytes()).ok()?;
    let mut stats = std::mem::MaybeUninit::<libc::statfs>::uninit();
    let result = unsafe { libc::statfs(path.as_ptr(), stats.as_mut_ptr()) };
    if result != 0 {
        return None;
    }
    // SAFETY: `statfs` initializes the structure when it returns success.
    let stats = unsafe { stats.assume_init() };
    let available_blocks = stats.f_bavail;
    let block_size = u64::from(stats.f_bsize);
    Some(available_blocks.saturating_mul(block_size))
}

fn real_free_bytes(mount_point: &Path) -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        macos_free_bytes(mount_point)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = mount_point;
        None
    }
}

#[cfg(all(test, target_os = "macos"))]
fn sample_disk_stats(total_bytes: u64, sample: &DiskSample) -> Option<DiskStats> {
    Some(aggregate_disk_capacities([disk_capacity(
        total_bytes,
        sample,
    )?]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    use std::{io::Write, os::unix::fs::MetadataExt};
    use sysinfo::System;

    #[cfg(target_os = "macos")]
    struct ScratchFile(std::path::PathBuf);

    #[cfg(target_os = "macos")]
    impl Drop for ScratchFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// Tests creation of system monitor
    #[test]
    fn test_system_monitor_creation() {
        let networks = InterfaceBytes::new();
        let monitor = SystemMonitor::new(&networks);
        assert_eq!(monitor.last_network_update.1, 0);
        assert_eq!(monitor.last_network_update.2, 0);
    }

    #[test]
    fn storage_refresh_reads_a_fresh_disk_list_once_the_last_one_is_old() {
        let mut monitor = SystemMonitor::new(&InterfaceBytes::new());
        let mut disks = Disks::new();
        let mut reads = 0;
        monitor.refresh_disks_with(
            &mut disks,
            Instant::now,
            || {
                reads += 1;
                Disks::new()
            },
            |_| Some(100),
        );
        assert_eq!(reads, 1);
        let first_refresh = monitor.disks_refreshed_at;
        monitor.refresh_disks_with(
            &mut disks,
            Instant::now,
            || {
                reads += 1;
                Disks::new()
            },
            |_| Some(100),
        );
        assert_eq!(monitor.disks_refreshed_at, first_refresh);
        assert_eq!(reads, 1);

        monitor.disks_refreshed_at = Some(Instant::now() - DISK_REFRESH);
        monitor.refresh_disks_with(
            &mut disks,
            Instant::now,
            || {
                reads += 1;
                Disks::new()
            },
            |_| Some(100),
        );
        assert_eq!(reads, 2);
        assert!(monitor.disks_refreshed_at.is_some());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn storage_tick_uses_the_paired_purgeable_value_and_last_good_live_free() {
        let mut monitor = SystemMonitor::new(&InterfaceBytes::new());
        let mut disks = Disks::new();
        let important_free_bytes = std::cell::Cell::new(0);

        monitor.refresh_disks_with(
            &mut disks,
            Instant::now,
            || {
                let refreshed = Disks::new_with_refreshed_list_specifics(
                    DiskRefreshKind::nothing().with_storage(),
                );
                let important = refreshed
                    .iter()
                    .find(|disk| disk.mount_point() == Path::new("/"))
                    .expect("system volume is present")
                    .available_space();
                important_free_bytes.set(important);
                refreshed
            },
            |_| Some(important_free_bytes.get().saturating_sub(200)),
        );

        let important = important_free_bytes.get();
        assert!(important > 220, "system volume has enough free space");
        let tick_free = important - 220;
        let tick = monitor.calculate_disk_stats_with(&disks, |_| Some(tick_free));
        assert!(tick.total_bytes > 0);
        assert_eq!(tick.free_bytes, tick_free);
        assert_eq!(tick.used_bytes, tick.total_bytes - tick_free);
        assert_eq!(tick.purgeable_bytes, 200);

        let failed_read = monitor.calculate_disk_stats_with(&disks, |_| None);
        assert_eq!(failed_read.free_bytes, tick_free);
        assert_eq!(failed_read.used_bytes, tick.total_bytes - tick_free);
        assert_eq!(failed_read.purgeable_bytes, 200);
    }

    #[test]
    fn disk_stats_separate_space_free_now_from_purgeable_space() {
        let stats = aggregate_disk_capacities([DiskCapacity {
            total_bytes: 1000,
            free_bytes: 120,
            purgeable_bytes: 180,
        }]);

        assert_eq!(stats.total_bytes, 1000);
        assert_eq!(stats.used_bytes, 880);
        assert_eq!(stats.free_bytes, 120);
        assert_eq!(stats.purgeable_bytes, 180);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn paired_purgeable_stays_fixed_between_refreshes() {
        let mut sample = DiskSample::paired(130, 100);
        let first = sample_disk_stats(1000, &sample).unwrap();
        assert_eq!(first.free_bytes, 100);
        assert_eq!(first.purgeable_bytes, 30);

        assert_eq!(sample.live_free(Some(90)), Some(90));
        let after_write = sample_disk_stats(1000, &sample).unwrap();
        assert_eq!(after_write.used_bytes, 910);
        assert_eq!(after_write.free_bytes, 90);
        assert_eq!(after_write.purgeable_bytes, 30);

        sample.refresh_pair(110, Some(90));
        let after_paired_refresh = sample_disk_stats(1000, &sample).unwrap();
        assert_eq!(after_paired_refresh.purgeable_bytes, 20);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn failed_free_read_keeps_last_good_capacity_or_reports_unknown() {
        let mut sample = DiskSample::paired(130, 100);
        assert_eq!(sample.live_free(None), Some(100));
        assert_eq!(sample_disk_stats(1000, &sample).unwrap().free_bytes, 100);

        let mut missing = DiskSample::default();
        assert_eq!(missing.live_free(None), None);
        assert!(sample_disk_stats(1000, &missing).is_none());
        assert_eq!(sample.live_free(None), Some(100));
        sample.refresh_pair(130, None);
        assert_eq!(sample.purgeable_bytes, None);
        let after_failed_pair = sample_disk_stats(1000, &sample).unwrap();
        assert_eq!(after_failed_pair.free_bytes, 100);
        assert_eq!(after_failed_pair.purgeable_bytes, 0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn purgeable_saturates_when_real_free_exceeds_important_free() {
        let sample = DiskSample::paired(100, 120);
        assert_eq!(sample_disk_stats(1000, &sample).unwrap().purgeable_bytes, 0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn system_volume_free_space_matches_df_avail() {
        let df_free_bytes = || {
            let output = std::process::Command::new("df")
                .args(["-k", "/"])
                .output()
                .unwrap();
            assert!(output.status.success());
            String::from_utf8(output.stdout)
                .unwrap()
                .lines()
                .nth(1)
                .unwrap()
                .split_whitespace()
                .nth(3)
                .unwrap()
                .parse::<u64>()
                .unwrap()
                * 1024
        };
        let before = df_free_bytes();
        let free_bytes = real_free_bytes(Path::new("/")).unwrap();
        let after = df_free_bytes();
        // Other writers move free space in both directions between the readings.
        // 64 MiB still catches a unit or field error, which is off by orders of magnitude.
        const SLACK: u64 = 64 << 20;
        let lower = before.min(after).saturating_sub(SLACK);
        let upper = before.max(after).saturating_add(SLACK);

        assert!(
            (lower..=upper).contains(&free_bytes),
            "statfs reported {free_bytes} bytes between df readings {before} and {after}"
        );
    }

    #[cfg(target_os = "macos")]
    #[ignore = "manual 512 MiB system-volume capacity probe"]
    #[test]
    fn storage_refresh_reads_new_system_volume_capacity() {
        let mut disks =
            Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing().with_storage());
        let system_volume_device = std::fs::metadata("/").unwrap().dev();
        let temp_dir = std::env::temp_dir();
        assert_eq!(
            std::fs::metadata(&temp_dir).unwrap().dev(),
            system_volume_device,
            "temporary directory must be on the system volume"
        );
        let path = std::env::temp_dir().join(format!(
            "gtop-capacity-refresh-{}-{}.bin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _scratch_file = ScratchFile(path.clone());
        let mut file = std::fs::File::create(&path).unwrap();
        let block = vec![0x6b; 1024 * 1024];
        for _ in 0..512 {
            file.write_all(&block).unwrap();
        }
        file.sync_all().unwrap();
        drop(file);

        let mut monitor = SystemMonitor::new(&InterfaceBytes::new());
        monitor.disks_refreshed_at = Some(Instant::now() - DISK_REFRESH);
        monitor.refresh_disks(&mut disks);
        let refreshed_available = disks
            .iter()
            .find(|disk| disk.mount_point() == Path::new("/"))
            .unwrap()
            .available_space();
        let fresh_disks =
            Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing().with_storage());
        let fresh_available = fresh_disks
            .iter()
            .find(|disk| disk.mount_point() == Path::new("/"))
            .unwrap()
            .available_space();

        assert!(
            refreshed_available.abs_diff(fresh_available) <= 8 * 1024 * 1024,
            "refreshed capacity {refreshed_available} differs from fresh capacity {fresh_available}"
        );
    }

    /// Tests system statistics collection
    #[test]
    fn test_stats_collection() {
        let networks = InterfaceBytes::new();
        let mut monitor = SystemMonitor::new(&networks);
        let sys = System::new_all();
        let disks = Disks::new_with_refreshed_list();

        let stats = monitor.collect_stats(&sys, &networks, &disks);
        assert!(!stats.cpu_usage.is_empty());
        assert!(stats.memory_total > 0);
        assert_eq!(stats.memory_free + stats.memory_used, stats.memory_total);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn missing_mount_point_has_no_free_space() {
        assert_eq!(
            real_free_bytes(Path::new("/gtop-missing-mount-point")),
            None
        );
    }

    #[test]
    fn storage_refresh_fills_an_empty_disk_list_with_the_system_volume() {
        let mut monitor = SystemMonitor::new(&InterfaceBytes::new());
        let mut disks = Disks::new();
        monitor.refresh_disks(&mut disks);
        assert!(disks
            .iter()
            .any(|disk| disk.mount_point() == Path::new("/")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_slow_storage_question_is_asked_every_five_minutes() {
        assert_eq!(DISK_REFRESH, Duration::from_secs(300));
    }

    #[test]
    fn storage_refresh_is_due_a_full_interval_after_the_last_one_finished() {
        let mut monitor = SystemMonitor::new(&InterfaceBytes::new());
        let mut disks = Disks::new();
        let start = Instant::now();
        let clock = std::cell::Cell::new(start);
        let reads = std::cell::Cell::new(0);
        let slow_refresh = || {
            reads.set(reads.get() + 1);
            clock.set(clock.get() + Duration::from_secs(2));
            Disks::new()
        };
        let finished = start + Duration::from_secs(2);

        monitor.refresh_disks_with(&mut disks, || clock.get(), slow_refresh, |_| Some(100));
        assert_eq!(reads.get(), 1);
        assert_eq!(monitor.disks_refreshed_at, Some(finished));

        for (early_ms, expected_reads) in [(2_000, 1), (1, 1), (0, 2)] {
            clock.set(finished + DISK_REFRESH - Duration::from_millis(early_ms));
            monitor.refresh_disks_with(&mut disks, || clock.get(), slow_refresh, |_| Some(100));
            assert_eq!(
                reads.get(),
                expected_reads,
                "{early_ms} ms before the refresh is due"
            );
        }
        assert_eq!(
            monitor.disks_refreshed_at,
            Some(finished + DISK_REFRESH + Duration::from_secs(2))
        );
    }

    #[test]
    fn network_rates_divide_new_bytes_by_elapsed_time() {
        let mut monitor = SystemMonitor::new(&InterfaceBytes::new());
        let start = Instant::now();
        let interfaces: std::collections::BTreeSet<String> =
            ["en0".to_string()].into_iter().collect();
        monitor.network_interfaces = interfaces.clone();
        monitor.last_network_update = (start, 1000, 2000);
        let now = start + Duration::from_secs(2);
        assert_eq!(
            monitor.network_rates(interfaces.clone(), (3000, 6000), now),
            (1000, 2000)
        );
        assert_eq!(monitor.network_totals, Some((3000, 6000)));
        assert_eq!(monitor.last_network_update, (now, 3000, 6000));

        let changed = ["en1".to_string()].into_iter().collect();
        let later = now + Duration::from_secs(1);
        assert_eq!(monitor.network_rates(changed, (9000, 9000), later), (0, 0));
        assert_eq!(monitor.network_totals, None);
    }

    #[test]
    fn network_totals_sum_every_interface() {
        assert_eq!(network_totals([(1, 2), (3, 4)].into_iter()), (4, 6));
        assert_eq!(network_totals([(7, 0), (0, 0)].into_iter()), (7, 0));
        assert_eq!(network_totals([(0, 0), (0, 0)].into_iter()), (0, 0));
        assert_eq!(network_totals(std::iter::empty()), (0, 0));
    }
}

fn stable_network_totals(
    previous: &std::collections::BTreeSet<String>,
    current: &std::collections::BTreeSet<String>,
    totals: (u64, u64),
) -> Option<(u64, u64)> {
    (!current.is_empty() && previous == current).then_some(totals)
}

#[cfg(test)]
mod network_validity_tests {
    use super::*;
    #[test]
    fn unavailable_and_returning_interfaces_are_unknown() {
        let networks = InterfaceBytes::new();
        let mut monitor = SystemMonitor::new(&networks);
        let stats = monitor.collect_stats(&System::new(), &networks, &Disks::new());
        assert_eq!(stats.network_totals, None);
        let known = ["en0".to_string()].into_iter().collect();
        let empty = Default::default();
        assert_eq!(stable_network_totals(&known, &empty, (0, 0)), None);
        assert_eq!(
            stable_network_totals(&empty, &known, (1_000_000_300, 0)),
            None
        );
        assert_eq!(
            stable_network_totals(&known, &known, (1_000_000_600, 0)),
            Some((1_000_000_600, 0))
        );
    }
}

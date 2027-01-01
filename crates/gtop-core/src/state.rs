//! Application state management
//!
//! This module handles the global application state, including system monitoring
//! and process tracking capabilities.

use crate::monitoring::{
    collect_ports_by_pid, NetworkReader, PowerSourceTimeRead, ProcessMonitor, SystemMonitor,
};
use crate::{perf_enabled, CpuTopology, ProcessData, ProcessRead, Snapshot};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex, MutexGuard, PoisonError,
};
use std::time::Instant;
use sysinfo::{Disks, System};

/// Locks `mutex`, also after a panic under it: every sample reads its counters again, so
/// one that panicked must not stop the ones after it.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The answer of a scoped thread. Its panic goes on in the caller.
fn joined<T>(thread: std::thread::ScopedJoinHandle<'_, T>) -> T {
    thread
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// Global application state
///
/// Maintains thread-safe access to system information and monitoring components
#[derive(Debug)]
pub struct AppState {
    /// System information handler
    sys: Mutex<System>,
    /// Reads the network interface counters
    networks: Mutex<NetworkReader>,
    /// Disk information handler
    disks: Mutex<Disks>,
    /// Process monitoring component
    process_monitor: Mutex<ProcessMonitor>,
    /// System statistics monitoring component
    system_monitor: Mutex<SystemMonitor>,
    /// Apple Silicon fast and slow core banks, read at startup.
    cpu_topology: CpuTopology,
    /// sysinfo's process list, apart from `sys`: a process's CPU share is measured
    /// against the CPU time between two reads of this list, not between two samples.
    #[cfg(not(target_os = "macos"))]
    process_sys: Mutex<System>,
    process_rows: Mutex<(Arc<Vec<crate::ProcessInfo>>, ProcessData, u64)>,
    table_reads: AtomicU64,
}

impl AppState {
    /// Creates a new instance of the application state
    ///
    /// Initializes system monitoring and process tracking components
    ///
    /// # Returns
    ///
    /// A new `AppState` instance with initialized monitors
    pub fn new() -> Self {
        Self::with_process_monitor(ProcessMonitor::new())
    }

    fn with_process_monitor(process_monitor: ProcessMonitor) -> Self {
        let mut sys = System::new();
        sys.refresh_cpu_usage();
        #[cfg(target_os = "macos")]
        let primed = Instant::now();
        sys.refresh_memory();
        // Its CPU time is read at the end of its first pass, and the wait below
        // counts from the latest of the first readings.
        #[cfg(not(target_os = "macos"))]
        let (process_sys, primed) = {
            let mut process_sys = System::new();
            ProcessMonitor::refresh(&mut process_sys, false);
            (process_sys, Instant::now())
        };
        let mut networks = NetworkReader::default();
        let interfaces = networks.read();

        #[cfg(target_os = "macos")]
        let mut process_monitor = process_monitor;
        // The sensors, the disks and the core banks are slow questions to the system
        // that need nothing from each other.
        let (system_monitor, disks, cpu_topology) = std::thread::scope(|scope| {
            let disks = scope.spawn(SystemMonitor::list_disks);
            let cpu_topology = scope.spawn(CpuTopology::detect);
            let system_monitor = scope.spawn(|| SystemMonitor::new(&interfaces));
            #[cfg(target_os = "macos")]
            let _ = process_monitor.collect_native_processes(false, &Default::default());
            let listed = joined(disks);
            let mut system_monitor = joined(system_monitor);
            let mut disks = Disks::new();
            system_monitor.take_disks(&mut disks, listed);
            (system_monitor, disks, joined(cpu_topology))
        });
        // sysinfo keeps the CPU load since the boot until this time has passed: a first
        // sample before it would show and record that load as the current one.
        std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL.saturating_sub(primed.elapsed()));
        Self {
            process_monitor: Mutex::new(process_monitor),
            system_monitor: Mutex::new(system_monitor),
            sys: Mutex::new(sys),
            disks: Mutex::new(disks),
            networks: Mutex::new(networks),
            cpu_topology,
            #[cfg(not(target_os = "macos"))]
            process_sys: Mutex::new(process_sys),
            process_rows: Mutex::new((Arc::new(Vec::new()), ProcessData::Fresh, 0)),
            table_reads: AtomicU64::new(0),
        }
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    /// How many snapshots have read the process table.
    pub fn table_reads(&self) -> u64 {
        self.table_reads.load(Ordering::Relaxed)
    }

    pub fn snapshot(&self, include_environ: bool, include_ports: bool) -> Result<Snapshot, String> {
        self.snapshot_inner(
            include_environ,
            include_ports,
            None,
            PowerSourceTimeRead::Cached,
            ProcessRead::Read,
        )
    }

    pub fn snapshot_with_fresh_power_source_times(
        &self,
        ports: &std::collections::HashMap<u32, Vec<u16>>,
    ) -> Result<Snapshot, String> {
        self.snapshot_inner(
            false,
            false,
            Some(ports),
            PowerSourceTimeRead::Fresh,
            ProcessRead::Read,
        )
    }

    pub fn snapshot_with_cached_ports(
        &self,
        include_environ: bool,
        ports: &std::collections::HashMap<u32, Vec<u16>>,
        processes: ProcessRead,
    ) -> Result<Snapshot, String> {
        self.snapshot_inner(
            include_environ,
            false,
            Some(ports),
            PowerSourceTimeRead::Cached,
            processes,
        )
    }

    fn snapshot_inner(
        &self,
        include_environ: bool,
        include_ports: bool,
        cached_ports: Option<&std::collections::HashMap<u32, Vec<u16>>>,
        power_source_time_read: PowerSourceTimeRead,
        read: ProcessRead,
    ) -> Result<Snapshot, String> {
        let mut sys = locked(&self.sys);
        let mut disks = locked(&self.disks);
        let mut networks = locked(&self.networks);
        let started = Instant::now();
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        let mut system_monitor = locked(&self.system_monitor);
        system_monitor.refresh_disks(&mut disks);
        let networks = networks.read();
        let refreshed = Instant::now();
        let (processes, process_data, process_observed_at) = {
            let mut previous = locked(&self.process_rows);
            if read == ProcessRead::Read {
                self.table_reads.fetch_add(1, Ordering::Relaxed);
                let collected_ports;
                let ports_by_pid = if let Some(ports) = cached_ports {
                    ports
                } else {
                    collected_ports = if include_ports {
                        collect_ports_by_pid()
                    } else {
                        Default::default()
                    };
                    &collected_ports
                };
                let mut process_monitor = locked(&self.process_monitor);
                #[cfg(target_os = "macos")]
                let rows = process_monitor.collect_native_processes(include_environ, ports_by_pid);
                #[cfg(not(target_os = "macos"))]
                let rows = {
                    let mut process_sys = locked(&self.process_sys);
                    ProcessMonitor::refresh(&mut process_sys, include_environ);
                    process_monitor.collect_processes(&process_sys, include_environ, ports_by_pid)
                };
                match rows {
                    Ok(rows) => {
                        let observed_at = ProcessMonitor::get_current_time()?;
                        *previous = (Arc::new(rows), ProcessData::Fresh, observed_at);
                    }
                    Err(reason) => {
                        let since = match &previous.1 {
                            ProcessData::Fresh => Instant::now(),
                            ProcessData::Stale { since, .. } => *since,
                        };
                        previous.1 = ProcessData::Stale { since, reason };
                    }
                }
            }
            previous.clone()
        };
        let stats = system_monitor.collect_stats_with_power_source_time_read(
            &sys,
            &networks,
            &disks,
            power_source_time_read,
        );
        if perf_enabled() {
            eprintln!(
                "perf tick refresh_us={} collect_us={} procs={}",
                (refreshed - started).as_micros(),
                refreshed.elapsed().as_micros(),
                processes.len()
            );
        }
        Ok(Snapshot {
            processes,
            process_data,
            process_observed_at,
            stats,
            cpu_topology: self.cpu_topology,
        })
    }

    pub fn process_environ(&self, pid: u32) -> Result<Vec<String>, String> {
        let mut sys = System::new();
        ProcessMonitor::read_environment(&mut sys, pid)
    }

    pub fn kill_process(&self, pid: u32) -> Result<bool, String> {
        let mut sys = System::new();
        sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::Some(&[sysinfo::Pid::from_u32(pid)]),
            true,
            sysinfo::ProcessRefreshKind::nothing().without_tasks(),
        );
        Ok(ProcessMonitor::kill_process(&sys, pid))
    }

    pub fn process_environ_if_matches(
        &self,
        pid: u32,
        start_time: u64,
    ) -> Result<Vec<String>, String> {
        let mut sys = System::new();
        sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::Some(&[sysinfo::Pid::from_u32(pid)]),
            true,
            sysinfo::ProcessRefreshKind::nothing().without_tasks(),
        );
        let process_monitor = locked(&self.process_monitor);
        if !process_monitor.identity_matches(&sys, pid, start_time) {
            return Err("The process exited or its PID changed".into());
        }
        ProcessMonitor::read_environment(&mut sys, pid)
    }

    pub fn process_stopped(&self, pid: u32, start_time: u64) -> Result<bool, String> {
        let mut sys = System::new();
        let id = sysinfo::Pid::from_u32(pid);
        sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::Some(&[id]),
            true,
            sysinfo::ProcessRefreshKind::nothing().without_tasks(),
        );
        Ok(sys.process(id).is_none_or(|process| {
            process.start_time() != start_time || process.status() == sysinfo::ProcessStatus::Zombie
        }))
    }

    pub fn kill_process_if_matches(&self, pid: u32, start_time: u64) -> Result<bool, String> {
        let mut sys = System::new();
        sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::Some(&[sysinfo::Pid::from_u32(pid)]),
            true,
            sysinfo::ProcessRefreshKind::nothing().without_tasks(),
        );
        let process_monitor = locked(&self.process_monitor);
        if !process_monitor.identity_matches(&sys, pid, start_time) {
            return Ok(false);
        }
        Ok(ProcessMonitor::kill_process(&sys, pid))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sample_without_a_read_shares_the_rows_of_the_last_one() {
        let state = AppState::new();
        let ports = Default::default();
        let sample = |processes| {
            state
                .snapshot_with_cached_ports(false, &ports, processes)
                .unwrap()
        };
        let read = sample(ProcessRead::Read);
        // The time of a read is in whole seconds.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let kept = sample(ProcessRead::Keep);
        assert!(Arc::ptr_eq(&read.processes, &kept.processes));
        assert_eq!(kept.process_observed_at, read.process_observed_at);
        assert_eq!(kept.process_data, ProcessData::Fresh);
        let again = sample(ProcessRead::Read);
        assert!(!Arc::ptr_eq(&read.processes, &again.processes));
        assert!(again.process_observed_at > read.process_observed_at);
    }

    #[test]
    fn a_panic_during_a_snapshot_does_not_stop_the_next_one() {
        let state = AppState::new();
        std::thread::scope(|scope| {
            let sample = scope.spawn(|| {
                let _sys = locked(&state.sys);
                let _disks = locked(&state.disks);
                let _networks = locked(&state.networks);
                let _system = locked(&state.system_monitor);
                let _processes = locked(&state.process_monitor);
                #[cfg(target_os = "macos")]
                let _rows = locked(&state.process_rows);
                panic!("a test panic");
            });
            assert!(sample.join().is_err());
        });
        assert!(!state.snapshot(false, false).unwrap().processes.is_empty());
    }

    #[test]
    fn the_first_snapshot_measures_the_cpu_load_anew() {
        let state = AppState::new();
        let load = || -> Vec<f32> {
            let sys = locked(&state.sys);
            sys.cpus().iter().map(|cpu| cpu.cpu_usage()).collect()
        };
        let since_boot = load();
        state.snapshot(false, false).unwrap();
        assert_ne!(load(), since_boot);
    }

    #[test]
    fn reads_owned_child_environment_after_normal_refresh() {
        let mut child = std::process::Command::new("/usr/bin/python3")
            .args(["-c", "import time; time.sleep(30)", ""])
            .env("GTOP_ENV_MARKER", "fix2-owned-child")
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let state = AppState::new();
        let snapshot = state.snapshot(false, false).unwrap();
        let process = snapshot
            .processes
            .iter()
            .find(|p| p.pid == child.id())
            .unwrap();
        let result = state.process_environ_if_matches(process.pid, process.start_time);
        child.kill().unwrap();
        child.wait().unwrap();
        #[cfg(target_os = "macos")]
        {
            state.snapshot(false, false).unwrap();
            assert!(
                state
                    .sys
                    .lock()
                    .unwrap()
                    .process(sysinfo::Pid::from_u32(child.id()))
                    .is_none(),
                "exited action metadata must not accumulate between native snapshots"
            );
        }
        let values = result.unwrap();
        assert!(
            values
                .iter()
                .any(|value| value == "GTOP_ENV_MARKER=fix2-owned-child"),
            "owned child marker missing"
        );
        assert!(values.iter().any(|value| value.starts_with("PATH=")));
    }

    #[test]
    fn cached_ports_are_attached_before_rows_are_shared() {
        let state = AppState::new();
        let ports = [(std::process::id(), vec![12345])].into_iter().collect();
        let snapshot = state
            .snapshot_with_cached_ports(false, &ports, ProcessRead::Read)
            .unwrap();
        let own = snapshot
            .processes
            .iter()
            .find(|row| row.pid == std::process::id())
            .unwrap();
        assert_eq!(own.ports, vec![12345]);
    }

    #[test]
    fn snapshot_contains_this_process_and_system_stats() {
        let state = AppState::new();
        let snapshot = state.snapshot(false, false).unwrap();
        assert!(snapshot
            .processes
            .iter()
            .any(|p| p.pid == std::process::id()));
        assert!(snapshot
            .processes
            .iter()
            .all(|p| p.environ.is_empty() && p.ports.is_empty()));
        assert!(snapshot.stats.memory_total > 0);
        assert!(!snapshot.stats.cpu_usage.is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_failure_retains_rows_and_retries_native_next_tick() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let state = AppState::new();
        let fresh = state.snapshot(false, false).unwrap();
        state
            .process_monitor
            .lock()
            .unwrap()
            .fail_next_native_collection();

        let fallback = state.snapshot(false, false).unwrap();
        assert!(Arc::ptr_eq(&fresh.processes, &fallback.processes));
        assert_eq!(fresh.process_observed_at, fallback.process_observed_at);
        assert!(fallback.stats.memory_total > 0);
        assert!(matches!(fallback.process_data, ProcessData::Stale { .. }));
        assert_eq!(
            format!("{:?}", fallback.processes),
            format!("{:?}", fresh.processes)
        );
        assert!(fallback
            .processes
            .iter()
            .any(|process| process.pid == child.id()));

        state
            .process_monitor
            .lock()
            .unwrap()
            .fail_next_native_collection();
        let repeated = state.snapshot(false, false).unwrap();
        assert!(Arc::ptr_eq(&fresh.processes, &repeated.processes));
        assert_eq!(repeated.process_data, fallback.process_data);
        assert_eq!(repeated.process_observed_at, fresh.process_observed_at);
        assert_eq!(
            format!("{:?}", repeated.processes),
            format!("{:?}", fresh.processes)
        );
        let retry = state.snapshot(false, false).unwrap();
        assert_eq!(retry.process_data, ProcessData::Fresh);
        assert!(retry
            .processes
            .iter()
            .any(|process| process.pid == child.id()));
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn abandoned_stop_checks_do_not_retain_processes_in_app_state() {
        let state = AppState::new();
        for _ in 0..3 {
            let mut child = std::process::Command::new("sleep")
                .arg("30")
                .spawn()
                .unwrap();
            let snapshot = state.snapshot(false, false).unwrap();
            let process = snapshot
                .processes
                .iter()
                .find(|process| process.pid == child.id())
                .unwrap();
            assert!(!state
                .process_stopped(child.id(), process.start_time)
                .unwrap());
            child.kill().unwrap();
            child.wait().unwrap();
            assert!(state
                .sys
                .lock()
                .unwrap()
                .process(sysinfo::Pid::from_u32(child.id()))
                .is_none());
        }
    }

    #[cfg(unix)]
    #[test]
    fn confirmed_kill_rejects_another_process_identity() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let state = AppState::new();
        let snapshot = state.snapshot(false, false).unwrap();
        let process = snapshot
            .processes
            .iter()
            .find(|p| p.pid == child.id())
            .unwrap();
        assert!(!state
            .process_stopped(child.id(), process.start_time)
            .unwrap());
        assert!(state
            .process_stopped(child.id(), process.start_time + 1)
            .unwrap());
        assert!(!state
            .kill_process_if_matches(child.id(), process.start_time + 1)
            .unwrap());
        assert!(child.try_wait().unwrap().is_none());
        assert!(state
            .kill_process_if_matches(child.id(), process.start_time)
            .unwrap());
        assert!(!child.wait().unwrap().success());
        assert!(state
            .process_stopped(child.id(), process.start_time)
            .unwrap());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn guarded_actions_use_kernel_identity_when_bsd_info_is_denied() {
        let mut child = std::process::Command::new("/usr/bin/python3")
            .args(["-c", "import time; time.sleep(30)", ""])
            .env("GTOP_ENV_MARKER", "kernel-identity-fallback")
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let state = AppState::new();
        let snapshot = state.snapshot(false, false).unwrap();
        let process = snapshot
            .processes
            .iter()
            .find(|process| process.pid == child.id())
            .unwrap();
        assert!(process.start_time > 0);
        state
            .process_monitor
            .lock()
            .unwrap()
            .deny_identity(child.id());

        assert!(!state.kill_process_if_matches(child.id(), 0).unwrap());
        assert!(child.try_wait().unwrap().is_none());
        assert!(!state
            .kill_process_if_matches(child.id(), process.start_time + 1)
            .unwrap());
        assert!(child.try_wait().unwrap().is_none());
        assert!(state
            .process_environ_if_matches(child.id(), process.start_time + 1)
            .is_err());
        assert!(child.try_wait().unwrap().is_none());

        let environment = state
            .process_environ_if_matches(child.id(), process.start_time)
            .unwrap();
        assert!(environment
            .iter()
            .any(|value| value == "GTOP_ENV_MARKER=kernel-identity-fallback"));
        assert!(state
            .kill_process_if_matches(child.id(), process.start_time)
            .unwrap());
        assert!(!child.wait().unwrap().success());
    }

    #[test]
    fn legacy_kill_uses_the_latest_snapshot_process() {
        let state = AppState::new();
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let snapshot = state.snapshot(false, false).unwrap();
        assert!(snapshot.processes.iter().any(|p| p.pid == child.id()));
        let killed = state.kill_process(child.id()).unwrap();
        if !killed {
            let _ = child.kill();
        }
        child.wait().unwrap();
        assert!(killed);
    }

    #[test]
    fn reads_environment_of_an_owned_child_by_pid() {
        let mut child = std::process::Command::new("/usr/bin/python3")
            .args(["-c", "import time; time.sleep(30)"])
            .env("GTOP_ENV_MARKER", "by-pid")
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let result = AppState::new().process_environ(child.id());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(result
            .unwrap()
            .iter()
            .any(|value| value == "GTOP_ENV_MARKER=by-pid"));
    }

    #[test]
    fn legacy_kill_reports_failure_for_a_missing_process() {
        assert!(!AppState::new().kill_process(i32::MAX as u32).unwrap());
    }

    #[test]
    #[ignore]
    fn tick_cost() {
        let state = AppState::new();
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_secs(1));
            state.snapshot(false, false).unwrap();
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
#[path = "state_transition_tests.rs"]
mod transition_tests;

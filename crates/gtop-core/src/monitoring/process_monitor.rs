//! Process monitoring functionality
//!
//! This module handles monitoring and managing system processes, including
//! collecting process information and managing process lifecycle.

use super::{GpuProcessMonitor, ProcessInfo};
use std::collections::HashMap;
use std::ffi::OsString;
use std::time::{SystemTime, UNIX_EPOCH};
use sysinfo::{Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind};

fn os_string_vec_to_string_vec(v: &[OsString]) -> Vec<String> {
    v.iter()
        .map(|c| c.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
}

#[cfg(target_os = "macos")]
pub(super) fn macos_environment(pid: u32) -> Result<Vec<String>, String> {
    unsafe extern "C" {
        fn sysctl(
            name: *mut i32,
            count: u32,
            old: *mut std::ffi::c_void,
            size: *mut usize,
            new: *mut std::ffi::c_void,
            new_size: usize,
        ) -> i32;
    }
    let mut mib = [1, 49, pid as i32];
    let mut size = 0usize;
    let read = |buffer: *mut std::ffi::c_void, size: &mut usize, mib: &mut [i32; 3]| unsafe {
        sysctl(mib.as_mut_ptr(), 3, buffer, size, std::ptr::null_mut(), 0)
    };
    let error = || {
        format!(
            "macOS could not read this process environment: {}",
            std::io::Error::last_os_error()
        )
    };
    if read(std::ptr::null_mut(), &mut size, &mut mib) != 0 {
        return Err(error());
    }
    let mut data = vec![0u8; size];
    if read(data.as_mut_ptr().cast(), &mut size, &mut mib) != 0 {
        return Err(error());
    }
    data.truncate(size);
    parse_macos_environment(&data)
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_environment(data: &[u8]) -> Result<Vec<String>, String> {
    let argc = data
        .get(..4)
        .and_then(|bytes| bytes.try_into().ok())
        .map(i32::from_ne_bytes)
        .filter(|argc| *argc >= 0)
        .ok_or("macOS returned incomplete process arguments")?;
    let mut arguments = &data[4..];
    let executable_end = arguments
        .iter()
        .position(|byte| *byte == 0)
        .ok_or("macOS returned incomplete process arguments")?;
    // XNU pads the executable path to the target pointer size before argv.
    // All supported macOS processes are 64-bit. Empty argv entries follow it.
    let argv_start = (executable_end + 1).div_ceil(8) * 8;
    arguments = arguments
        .get(argv_start..)
        .ok_or("macOS returned incomplete process arguments")?;
    for _ in 0..argc {
        let end = arguments
            .iter()
            .position(|byte| *byte == 0)
            .ok_or("macOS returned incomplete process arguments")?;
        arguments = &arguments[end + 1..];
    }
    if arguments.last().is_some_and(|byte| *byte != 0) {
        return Err("macOS returned incomplete process environment".into());
    }
    let fields = arguments
        .split(|byte| *byte == 0)
        .skip_while(|field| field.is_empty());
    Ok(fields
        .take_while(|field| field.contains(&b'='))
        .map(|field| String::from_utf8_lossy(field).into_owned())
        .collect())
}

/// Monitors and manages system processes
#[derive(Debug)]
pub struct ProcessMonitor {
    /// Tracks per-process GPU engine usage between refreshes
    gpu_process_monitor: GpuProcessMonitor,
    users: sysinfo::Users,
    last_sample: Option<std::time::Instant>,
    /// The CPU milliseconds of every process at the last read by sysinfo.
    seen: HashMap<(u32, u64), u64>,
    #[cfg(target_os = "macos")]
    native: super::native_processes::Collector,
    #[cfg(all(test, target_os = "macos"))]
    fail_next_native_collection: bool,
}

impl Default for ProcessMonitor {
    fn default() -> Self {
        Self::new()
    }
}

/// A signal goes to one process only. `kill(2)` reads 0 as this process group,
/// a negative value as a group, and -1 as every process the user owns. sysinfo
/// casts the PID to `i32`, so a PID above `i32::MAX` becomes negative. PID 1 is
/// launchd. gtop never signals itself.
fn signal_target_is_safe(pid: u32, own_pid: u32) -> bool {
    pid > 1 && pid <= i32::MAX as u32 && pid != own_pid
}

impl ProcessMonitor {
    /// Creates a new process monitor instance
    pub fn new() -> Self {
        Self {
            gpu_process_monitor: GpuProcessMonitor::new(),
            users: sysinfo::Users::new_with_refreshed_list(),
            last_sample: None,
            seen: HashMap::new(),
            #[cfg(target_os = "macos")]
            native: super::native_processes::Collector::default(),
            #[cfg(all(test, target_os = "macos"))]
            fail_next_native_collection: false,
        }
    }

    /// Refreshes the process list. Static fields (user, command, root) are read
    /// once per process; environment variables only when the caller shows them.
    pub fn refresh(sys: &mut System, include_environ: bool) {
        // On Linux sysinfo lists every thread as a process unless told not to.
        let mut kind = ProcessRefreshKind::nothing()
            .without_tasks()
            .with_cpu()
            .with_memory()
            .with_disk_usage()
            .with_user(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::OnlyIfNotSet)
            .with_exe(UpdateKind::OnlyIfNotSet);
        if include_environ {
            kind = kind.with_environ(UpdateKind::OnlyIfNotSet);
        }
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    }

    /// Collects information about all running processes
    ///
    /// # Arguments
    ///
    /// * `sys` - System information provider
    /// * `include_environ` - Whether to include environment variables
    /// * `ports_by_pid` - Local bound ports keyed by PID (empty to skip)
    ///
    /// # Returns
    ///
    /// A vector of process information, or an error string if collection failed
    pub fn collect_processes(
        &mut self,
        sys: &System,
        include_environ: bool,
        ports_by_pid: &HashMap<u32, Vec<u16>>,
    ) -> Result<Vec<ProcessInfo>, String> {
        let current_time = Self::get_current_time()?;
        let sampled = std::time::Instant::now();
        let cpu_sample_seconds = self
            .last_sample
            .replace(sampled)
            .map(|at| sampled.duration_since(at).as_secs_f64());
        // Both ends of an age are times since boot: a step of the wall clock and
        // the whole seconds of `start_time` do not change it.
        let uptime = std::fs::read_to_string("/proc/uptime").unwrap_or_default();
        let most = 100. * sys.cpus().len().max(1) as f32;
        let mut seen = HashMap::new();
        let mut rows: Vec<ProcessInfo> = sys
            .processes()
            .iter()
            .map(|(pid, process)| {
                let mut row = process_row(
                    pid.as_u32(),
                    process,
                    &self.users,
                    include_environ,
                    ports_by_pid,
                    None,
                    current_time,
                );
                row.cpu_sample_seconds = cpu_sample_seconds;
                let key = (row.pid, row.start_time);
                let used = process.accumulated_cpu_time();
                seen.insert(key, used);
                if let Some(since) = cpu_sample_seconds {
                    let age = || {
                        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"));
                        age_since_boot(&stat.ok()?, &uptime)
                    };
                    let before = self.seen.get(&key).copied();
                    fill_cpu(&mut row, before, used, age, since, most);
                }
                row
            })
            .collect();
        self.seen = seen;
        self.fill_gpu(&mut rows);
        Ok(rows)
    }

    /// Gives every row its GPU share since the last read.
    fn fill_gpu(&mut self, rows: &mut [ProcessInfo]) {
        // A client without an earlier sample did not exist at the last read, or
        // its process did not: all its time falls in the span of the row.
        let gpu = self.gpu_process_monitor.collect(|pid| row_span(rows, pid));
        // Processes that hold no GPU client are idle rather than unknown, so
        // they report zero wherever the platform supports the accounting
        let supported = self.gpu_process_monitor.is_supported();
        for row in rows {
            let (measured, first) = gpu.get(&row.pid).copied().unwrap_or_default();
            row.gpu_usage = supported.then_some(measured);
            row.first_gpu_usage = first;
        }
    }

    #[cfg(target_os = "macos")]
    pub fn collect_native_processes(
        &mut self,
        include_environ: bool,
        ports: &HashMap<u32, Vec<u16>>,
    ) -> Result<Vec<ProcessInfo>, String> {
        #[cfg(test)]
        if std::mem::take(&mut self.fail_next_native_collection) {
            return Err("forced native collection failure".into());
        }
        let mut rows = self.native.collect(&self.users, include_environ, ports)?;
        self.fill_gpu(&mut rows);
        Ok(rows)
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn fail_next_native_collection(&mut self) {
        self.fail_next_native_collection = true;
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn fail_next_counter_reads(&mut self, pid: u32) {
        self.native.fail_next_counter_reads(pid);
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn deny_identity(&mut self, pid: u32) {
        self.native.deny_identity(pid);
    }

    pub(crate) fn identity_matches(&self, sys: &System, pid: u32, start_time: u64) -> bool {
        if start_time == 0 {
            return false;
        }
        #[cfg(target_os = "macos")]
        {
            let _ = sys;
            self.native.identity_matches(pid, start_time)
        }
        #[cfg(not(target_os = "macos"))]
        {
            sysinfo_identity_matches(sys, pid, start_time)
        }
    }

    /// Reads the environment variables of one process
    pub fn process_environ(sys: &mut System, pid: u32) -> Vec<String> {
        let pid = Pid::from_u32(pid);
        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            false,
            ProcessRefreshKind::nothing()
                .without_tasks()
                .with_environ(UpdateKind::Always),
        );
        sys.process(pid)
            .map(|process| os_string_vec_to_string_vec(process.environ()))
            .unwrap_or_default()
    }

    pub fn read_environment(sys: &mut System, pid: u32) -> Result<Vec<String>, String> {
        #[cfg(target_os = "macos")]
        {
            let _ = sys;
            macos_environment(pid)
        }
        #[cfg(not(target_os = "macos"))]
        {
            Ok(Self::process_environ(sys, pid))
        }
    }

    /// Attempts to kill a process
    ///
    /// # Arguments
    ///
    /// * `sys` - System information provider
    /// * `pid` - Process ID to kill
    ///
    /// # Returns
    ///
    /// Boolean indicating whether the process was successfully killed
    pub fn kill_process(sys: &System, pid: u32) -> bool {
        if !signal_target_is_safe(pid, std::process::id()) {
            return false;
        }
        sys.process(Pid::from(pid as usize))
            .map(|process| process.kill())
            .unwrap_or(false)
    }

    /// Gets the current system time in seconds since UNIX epoch
    pub(crate) fn get_current_time() -> Result<u64, String> {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .map_err(|e| format!("Failed to get system time: {}", e))
    }

    /// Formats process status into a human-readable string
    pub fn format_status(status: ProcessStatus) -> String {
        match status {
            ProcessStatus::Run => "Running",
            ProcessStatus::Sleep => "Sleeping",
            ProcessStatus::Idle => "Idle",
            ProcessStatus::Zombie => "Zombie",
            _ => "Unknown",
        }
        .to_string()
    }
}

#[cfg(any(not(target_os = "macos"), test))]
fn sysinfo_identity_matches(sys: &System, pid: u32, start_time: u64) -> bool {
    sysinfo_identity_matches_with(pid, start_time, |pid| {
        sys.process(Pid::from_u32(pid))
            .map(|process| process.start_time())
    })
}

#[cfg(any(not(target_os = "macos"), test))]
fn sysinfo_identity_matches_with(
    pid: u32,
    start_time: u64,
    lookup: impl FnOnce(u32) -> Option<u64>,
) -> bool {
    lookup(pid).is_some_and(|actual| actual == start_time)
}

/// Seconds since `start_time`, or 0 when the start time is unknown.
pub(super) fn run_time(start_time: u64, now: u64) -> u64 {
    if start_time > 0 {
        now.saturating_sub(start_time)
    } else {
        0
    }
}

/// The span of the row of `pid`, when it has a measured one.
fn row_span(rows: &[ProcessInfo], pid: u32) -> Option<f64> {
    rows.iter().find(|row| row.pid == pid)?.cpu_sample_seconds
}

/// Gives a row of a read by sysinfo, `since` seconds after the last one, the CPU
/// share sysinfo does not have. `used` is the CPU milliseconds of the process and
/// `before` those at the last read, None when it was not in that one.
fn fill_cpu(
    row: &mut ProcessInfo,
    before: Option<u64>,
    used: u64,
    age: impl FnOnce() -> Option<f64>,
    since: f64,
    most: f32,
) {
    let share = |seconds: f64| ((used as f64 / 1000. / seconds * 100.) as f32).min(most);
    match before {
        // A process born since the last read is charged with all it did so far. A
        // second more: one born while that read ran is new too.
        None => {
            if let Some(age) = age().filter(|age| *age < since + 1.) {
                row.first_cpu_usage = share(age);
                row.cpu_usage = 0.;
                row.cpu_sample_seconds = Some(age);
            }
        }
        // sysinfo gives no share while the last count is 0, less than one tick.
        Some(0) => row.cpu_usage = share(since),
        Some(_) => {}
    }
}

/// The kernel gives ticks to programs at 100 a second.
const USER_HZ: f64 = 100.;

/// Seconds since a process started, from its `stat` and `uptime` files in /proc.
fn age_since_boot(stat: &str, uptime: &str) -> Option<f64> {
    // The name, field 2, may hold spaces and parentheses; field 22 is the start.
    let after_name = &stat[stat.rfind(')')? + 1..];
    let started: f64 = after_name.split_ascii_whitespace().nth(19)?.parse().ok()?;
    let uptime: f64 = uptime.split_ascii_whitespace().next()?.parse().ok()?;
    Some((uptime - started / USER_HZ).max(0.001))
}

pub(super) fn process_row(
    pid: u32,
    process: &sysinfo::Process,
    users: &sysinfo::Users,
    include_environ: bool,
    ports_by_pid: &HashMap<u32, Vec<u16>>,
    gpu_usage: Option<f32>,
    current_time: u64,
) -> ProcessInfo {
    let start_time = process.start_time();
    let disk_usage = process.disk_usage();
    ProcessInfo {
        pid,
        ppid: process.parent().map(|p| p.as_u32()).unwrap_or(0),
        name: process.name().to_string_lossy().into_owned(),
        cpu_usage: process.cpu_usage(),
        cpu_sample_seconds: None,
        first_cpu_usage: 0.,
        first_gpu_usage: 0.,
        gpu_usage,
        memory_usage: process.memory(),
        memory_footprint: None,
        status: ProcessMonitor::format_status(process.status()),
        user: process
            .user_id()
            .map(|uid| {
                users
                    .get_user_by_id(uid)
                    .map(|user| user.name().to_string())
                    .unwrap_or_else(|| uid.to_string())
            })
            .unwrap_or_else(|| "-".to_string()),
        command: os_string_vec_to_string_vec(process.cmd()).join(" "),
        executable: process
            .exe()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default(),
        argv: os_string_vec_to_string_vec(process.cmd()),
        threads: None,
        environ: if include_environ {
            os_string_vec_to_string_vec(process.environ())
        } else {
            Vec::new()
        },
        start_time,
        run_time: run_time(start_time, current_time),
        disk_usage: (disk_usage.read_bytes, disk_usage.written_bytes),
        disk_sample_seconds: None,
        ports: ports_by_pid.get(&pid).cloned().unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signals_never_reach_a_group_launchd_or_gtop() {
        let own = 5000;
        for pid in [0, 1, own, i32::MAX as u32 + 1, u32::MAX] {
            assert!(!signal_target_is_safe(pid, own), "{pid}");
        }
        for pid in [2, own - 1, own + 1, i32::MAX as u32] {
            assert!(signal_target_is_safe(pid, own), "{pid}");
        }
        // The System knows this test process, so without the guard the call
        // would SIGKILL the test binary and the test would fail.
        let own_pid = std::process::id();
        let mut sys = System::new();
        sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::Some(&[Pid::from_u32(own_pid)]),
            true,
            sysinfo::ProcessRefreshKind::nothing(),
        );
        assert!(sys.process(Pid::from_u32(own_pid)).is_some());
        assert!(!ProcessMonitor::kill_process(&sys, own_pid));
    }

    #[test]
    fn environment_parser_keeps_empty_first_argument_and_rejects_truncation() {
        let mut data = 2i32.to_ne_bytes().to_vec();
        data.extend_from_slice(b"/bin/foo\0");
        data.resize(4 + 16, 0);
        data.extend_from_slice(b"\0tail\0MARKER=value\0OTHER=two\0");
        assert_eq!(
            parse_macos_environment(&data).unwrap(),
            ["MARKER=value", "OTHER=two"]
        );
        data.pop();
        assert!(parse_macos_environment(&data).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn owned_child_with_empty_argv0_keeps_first_environment_field() {
        use std::os::unix::process::CommandExt;
        let mut child = std::process::Command::new("/bin/sleep")
            .arg0("")
            .arg("30")
            .env_clear()
            .env("GTOP_FIRST_MARKER", "retained")
            .spawn()
            .unwrap();
        let result = macos_environment(child.id());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(result
            .unwrap()
            .iter()
            .any(|value| value == "GTOP_FIRST_MARKER=retained"));
    }

    #[test]
    fn environment_parser_counts_empty_arguments() {
        let mut data = 3i32.to_ne_bytes().to_vec();
        data.extend_from_slice(b"/bin/proc\0");
        data.resize(4 + 16, 0);
        data.extend_from_slice(b"/bin/proc\0\0tail\0PATH=/bin\0GTOP_ENV_MARKER=unit\0\0");
        assert_eq!(
            parse_macos_environment(&data).unwrap(),
            vec!["PATH=/bin", "GTOP_ENV_MARKER=unit"]
        );
        assert!(parse_macos_environment(&[]).is_err());
    }

    #[test]
    fn collects_static_fields_but_environ_only_on_request() {
        let mut sys = System::new();
        ProcessMonitor::refresh(&mut sys, false);
        let own_pid = std::process::id();

        let processes = ProcessMonitor::new()
            .collect_processes(&sys, false, &HashMap::new())
            .unwrap();
        let own = processes.iter().find(|p| p.pid == own_pid).unwrap();
        assert!(!own.command.is_empty(), "command is read on first refresh");
        assert!(own.environ.is_empty(), "environ is skipped by default");
        assert!(
            !own.executable.is_empty(),
            "executable is read on first refresh"
        );
        assert_eq!(own.argv.join(" "), own.command);

        assert!(
            ProcessMonitor::process_environ(&mut sys, own_pid)
                .iter()
                .any(|value| value.starts_with("PATH=")),
            "environ is read on demand"
        );
    }

    #[test]
    fn sysinfo_identity_needs_the_same_pid_and_start_time() {
        let pid = 42;
        let start_time = 1_700_000_000;
        let processes = HashMap::from([(pid, start_time)]);
        let lookup = |pid| processes.get(&pid).copied();
        assert!(sysinfo_identity_matches_with(pid, start_time, lookup));
        assert!(!sysinfo_identity_matches_with(pid, start_time + 1, lookup));
        assert!(!sysinfo_identity_matches_with(pid + 1, start_time, lookup));
        assert!(!sysinfo_identity_matches(&System::new(), pid, start_time));
    }

    #[test]
    fn sysinfo_identity_accepts_a_populated_system() {
        let own_pid = std::process::id();
        let pid = Pid::from_u32(own_pid);
        let mut sys = System::new();
        // sysinfo 0.39.6 apple/system.rs enumerates all PIDs even for Some.
        // get_proc_list returns None if process churn fills its PID buffer.
        for _ in 0..20 {
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[pid]),
                true,
                ProcessRefreshKind::nothing(),
            );
            if sys.process(pid).is_some() {
                break;
            }
            std::thread::yield_now();
        }
        let start_time = sys
            .process(pid)
            .expect("own PID missing after 20 refreshes; sysinfo get_proc_list can return None when enumeration fails or process churn fills its buffer")
            .start_time();
        assert!(sysinfo_identity_matches(&sys, own_pid, start_time));
        assert!(!sysinfo_identity_matches(&sys, own_pid, start_time + 1));
    }

    #[test]
    fn run_time_counts_from_a_known_start() {
        assert_eq!(run_time(40, 100), 60);
        assert_eq!(run_time(0, 100), 0);
        assert_eq!(run_time(200, 100), 0);
    }

    #[test]
    fn current_time_is_unix_seconds() {
        // 2023-11-14, before this code existed.
        assert!(ProcessMonitor::get_current_time().unwrap() > 1_700_000_000);
    }

    #[test]
    fn formats_each_process_status() {
        for (status, label) in [
            (ProcessStatus::Run, "Running"),
            (ProcessStatus::Sleep, "Sleeping"),
            (ProcessStatus::Idle, "Idle"),
            (ProcessStatus::Zombie, "Zombie"),
            (ProcessStatus::Stop, "Unknown"),
        ] {
            assert_eq!(ProcessMonitor::format_status(status), label);
        }
    }

    #[test]
    fn a_linux_age_is_the_time_since_boot_less_the_start_of_the_process() {
        let stat = "42 (a) b) S 1 42 42 0 -1 0 0 0 0 0 7 3 0 0 20 0 1 0 123450 1000 10";
        assert_eq!(age_since_boot(stat, "1240.00 9000.00\n"), Some(5.5));
        // A tick later than the uptime read before it: no future start.
        assert_eq!(age_since_boot(stat, "1234.00 9000.00"), Some(0.001));
        assert_eq!(age_since_boot("42 (cut", "1.0 1.0"), None);
    }

    #[test]
    fn the_gpu_span_of_a_new_client_is_that_of_its_row_however_old() {
        let row = |pid, cpu_sample_seconds| ProcessInfo {
            pid,
            start_time: 1,
            cpu_sample_seconds,
            ..Default::default()
        };
        let rows = [row(7, Some(15.)), row(8, None)];
        assert_eq!(row_span(&rows, 7), Some(15.));
        assert_eq!(row_span(&rows, 8), None);
        assert_eq!(row_span(&rows, 9), None);
    }

    #[test]
    fn a_read_by_sysinfo_charges_what_sysinfo_has_no_share_for() {
        // The last read was 15 s ago; the process used 3 s of CPU.
        let fill = |before, age| {
            let mut row = ProcessInfo {
                cpu_sample_seconds: Some(15.),
                ..Default::default()
            };
            fill_cpu(&mut row, before, 3000, || Some(age), 15., 400.);
            (row.cpu_usage, row.first_cpu_usage, row.cpu_sample_seconds)
        };
        assert_eq!(fill(None, 6.), (0., 50., Some(6.)));
        // Born while the last read ran: it was not in it.
        assert_eq!(fill(None, 15.5).2, Some(15.5));
        // Older and only new here: no base.
        assert_eq!(fill(None, 17.), (0., 0., Some(15.)));
        // Less than a tick at the last read: all of it is since then.
        assert_eq!(fill(Some(0), 60.), (20., 0., Some(15.)));
        assert_eq!(fill(Some(10), 60.), (0., 0., Some(15.)));
    }
}

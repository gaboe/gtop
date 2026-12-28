//! The CPU use of gtop and of the system, as Linux reports them.

pub(super) fn process_cpu_seconds() -> Option<f64> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
        return None;
    }
    let usage = unsafe { usage.assume_init() };
    let seconds = |time: libc::timeval| time.tv_sec as f64 + time.tv_usec as f64 / 1_000_000.;
    Some(seconds(usage.ru_utime) + seconds(usage.ru_stime))
}

pub(super) fn system_cpu_ticks() -> Option<[u32; 4]> {
    proc_stat_ticks(&std::fs::read_to_string("/proc/stat").ok()?)
}

/// The ticks of all CPUs in the order of macOS: user, system, idle, nice.
/// Waiting for a disk is idle time; interrupts count as system time.
fn proc_stat_ticks(stat: &str) -> Option<[u32; 4]> {
    let fields = stat.lines().next()?.strip_prefix("cpu ")?;
    let fields: Vec<u64> = fields
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    let [user, nice, system, idle, wait, irq, soft_irq, ..] = fields[..] else {
        return None;
    };
    // The macOS counters wrap at 32 bits too.
    Some([user, system + irq + soft_irq, idle + wait, nice].map(|ticks| ticks as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cpu_line_of_proc_stat_reads_in_the_order_of_macos() {
        let stat = "cpu  100 5 30 900 40 2 3 0 0 0\ncpu0 1 1 1 1 1 1 1 0 0 0\n";
        assert_eq!(proc_stat_ticks(stat), Some([100, 35, 940, 5]));
        assert_eq!(proc_stat_ticks("intr 5\n"), None);
    }
}

use crate::command_display::CommandDisplay;
use crate::palette::MemoryMetric;
use gtop_core::ProcessInfo;
use regex::{Regex, RegexBuilder};
use std::{
    cmp::Ordering,
    sync::{Arc, OnceLock},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProcessKey {
    pub pid: u32,
    pub start_time: u64,
}

static AVAILABLE_LOGICAL_CPUS: OnceLock<usize> = OnceLock::new();

pub fn logical_cpu_count(snapshot: Option<&gtop_core::Snapshot>) -> usize {
    snapshot
        .map(|snapshot| snapshot.stats.cpu_usage.len())
        .unwrap_or_else(|| {
            *AVAILABLE_LOGICAL_CPUS.get_or_init(|| {
                std::thread::available_parallelism()
                    .map(|count| count.get())
                    .unwrap_or(1)
            })
        })
}

pub fn format_cpu_share(
    per_core: f64,
    logical_cpus: usize,
    scale: crate::palette::CpuScale,
) -> String {
    let value = match scale {
        crate::palette::CpuScale::Mac => per_core / logical_cpus.max(1) as f64,
        crate::palette::CpuScale::Core => per_core,
    };
    let rounded = (value * 100.).round() / 100.;
    if rounded < 10. {
        format!("{rounded:.2}")
    } else {
        format!("{value:.1}")
    }
}

pub fn running_history_process<'a>(
    name: &str,
    processes: &'a [ProcessInfo],
) -> Option<&'a ProcessInfo> {
    processes
        .iter()
        .filter(|process| process.name == name)
        .max_by(|a, b| {
            a.cpu_usage
                .total_cmp(&b.cpu_usage)
                .then_with(|| b.pid.cmp(&a.pid))
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryRowAction {
    SelectOnly,
    OpenDetail(ProcessKey),
}

pub fn history_row_action(name: &str, processes: &[ProcessInfo]) -> HistoryRowAction {
    running_history_process(name, processes)
        .map(ProcessKey::from)
        .map(HistoryRowAction::OpenDetail)
        .unwrap_or(HistoryRowAction::SelectOnly)
}

impl From<&ProcessInfo> for ProcessKey {
    fn from(process: &ProcessInfo) -> Self {
        Self {
            pid: process.pid,
            start_time: process.start_time,
        }
    }
}

#[derive(Clone, Copy)]
pub enum ProcessAction {
    Detail,
    Kill,
}

pub fn action_target(
    action: ProcessAction,
    details: Option<ProcessKey>,
    selected: Option<ProcessKey>,
    first: Option<ProcessKey>,
) -> Option<ProcessKey> {
    match action {
        ProcessAction::Detail => selected.or(first),
        ProcessAction::Kill => details.or(selected).or(first),
    }
}

pub enum SearchTerm {
    Port(u16),
    Text {
        text: String,
        pattern: Option<Regex>,
    },
}

#[derive(Default)]
pub struct Search {
    terms: Vec<SearchTerm>,
}

pub fn parse_port(term: &str) -> Option<u16> {
    let term = term.trim();
    let digits = term.strip_prefix(':').or_else(|| {
        term.get(..5)
            .filter(|prefix| prefix.eq_ignore_ascii_case("port:"))
            .and_then(|_| term.get(5..))
    })?;
    if digits.is_empty() || digits.len() > 5 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u16>().ok().filter(|port| *port != 0)
}

impl Search {
    pub fn new(query: &str) -> Self {
        if query.is_empty() {
            return Self::default();
        }
        Self {
            terms: query
                .split(',')
                .map(str::trim)
                .map(|term| {
                    parse_port(term)
                        .map(SearchTerm::Port)
                        .unwrap_or_else(|| SearchTerm::Text {
                            text: term.to_lowercase(),
                            pattern: RegexBuilder::new(term).case_insensitive(true).build().ok(),
                        })
                })
                .collect(),
        }
    }

    pub fn needs_ports(&self) -> bool {
        self.terms
            .iter()
            .any(|term| matches!(term, SearchTerm::Port(_)))
    }

    pub fn matches(&self, process: &ProcessInfo) -> bool {
        self.terms.is_empty()
            || self.terms.iter().any(|term| match term {
                SearchTerm::Port(port) => process.ports.contains(port),
                SearchTerm::Text { text, pattern } => {
                    process.name.to_lowercase().contains(text)
                        || process.command.to_lowercase().contains(text)
                        || process.pid.to_string().contains(text)
                        || process
                            .ports
                            .iter()
                            .any(|port| port.to_string().contains(text))
                        || pattern
                            .as_ref()
                            .is_some_and(|pattern| pattern.is_match(&process.name))
                }
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessColumn {
    Lamp,
    Name,
    Pid,
    User,
    Cpu,
    Memory,
    Age,
    Gpu,
    Ports,
    Command,
}
impl ProcessColumn {
    pub const ALL: [Self; 10] = [
        Self::Lamp,
        Self::Name,
        Self::Pid,
        Self::User,
        Self::Cpu,
        Self::Memory,
        Self::Age,
        Self::Gpu,
        Self::Ports,
        Self::Command,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Lamp => "",
            Self::Name => "Process",
            Self::Pid => "PID",
            Self::User => "User",
            Self::Cpu => "CPU %",
            Self::Memory => "Memory",
            Self::Age => "Age",
            Self::Gpu => "GPU %",
            Self::Ports => "Ports",
            Self::Command => "Command",
        }
    }
    pub fn compare(self, a: &ProcessInfo, b: &ProcessInfo, memory: MemoryMetric) -> Ordering {
        match self {
            Self::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            Self::Pid => a.pid.cmp(&b.pid),
            Self::User => a.user.cmp(&b.user),
            Self::Cpu | Self::Lamp => a.cpu_usage.total_cmp(&b.cpu_usage),
            Self::Memory => memory.shown(a).cmp(&memory.shown(b)),
            Self::Age => b.start_time.cmp(&a.start_time),
            Self::Gpu => match (a.gpu_usage, b.gpu_usage) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Less,
                (Some(_), None) => Ordering::Greater,
                (Some(a), Some(b)) if a.is_nan() && !b.is_nan() => Ordering::Less,
                (Some(a), Some(b)) if !a.is_nan() && b.is_nan() => Ordering::Greater,
                (Some(a), Some(b)) => a.total_cmp(&b),
            },
            Self::Ports => a.ports.cmp(&b.ports),
            // Ordered by the cell displays: see [`process_order_by`].
            Self::Command => Ordering::Equal,
        }
    }
    pub fn text(
        self,
        p: &ProcessInfo,
        logical_cpus: usize,
        scale: crate::palette::CpuScale,
        memory: MemoryMetric,
    ) -> String {
        match self {
            Self::Lamp => String::new(),
            Self::Name => p.name.clone(),
            Self::Pid => p.pid.to_string(),
            Self::User => p.user.clone(),
            Self::Cpu => format_cpu_share(p.cpu_usage as f64, logical_cpus, scale),
            Self::Memory => bytes(memory.shown(p)),
            Self::Age => {
                if p.start_time == 0 {
                    "·".into()
                } else {
                    compact_duration(p.run_time)
                }
            }
            Self::Gpu => p
                .gpu_usage
                .filter(|v| *v >= 0.05)
                .map(|v| format!("{v:.1}"))
                .unwrap_or_else(|| "·".into()),
            Self::Ports => p
                .ports
                .iter()
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join(" "),
            Self::Command => p.command.clone(),
        }
    }
}

/// [`process_order_by`] with cell displays made on the spot, from the process's
/// own fields and `$HOME`.
pub fn process_order(
    processes: &[ProcessInfo],
    search: &Search,
    column: ProcessColumn,
    descending: bool,
    memory: MemoryMetric,
) -> Vec<usize> {
    let home = std::env::var("HOME").unwrap_or_default();
    process_order_by(processes, search, column, descending, memory, &mut |p| {
        Arc::new(CommandDisplay::new(&p.argv, &p.command, &p.name, &home))
    })
}

/// The rows of `processes` that match `search`, in the order of `column`. The
/// COMMAND column orders by each process's cell display, which `display` gives
/// (once for each matching process, and only for that column).
pub fn process_order_by(
    processes: &[ProcessInfo],
    search: &Search,
    column: ProcessColumn,
    descending: bool,
    memory: MemoryMetric,
    display: &mut dyn FnMut(&ProcessInfo) -> Arc<CommandDisplay>,
) -> Vec<usize> {
    let mut order: Vec<_> = processes
        .iter()
        .enumerate()
        .filter_map(|(index, process)| search.matches(process).then_some(index))
        .collect();
    if column == ProcessColumn::Command {
        let displays: Vec<_> = order
            .iter()
            .map(|&index| display(&processes[index]))
            .collect();
        // The keys side by side, so a comparison reads no process and no display.
        let mut keys: Vec<_> = order
            .iter()
            .zip(&displays)
            .map(|(&index, display)| {
                let key = display.sort_key.as_str();
                (first_bytes(key), key, processes[index].pid, index as u32)
            })
            .collect();
        keys.sort_unstable_by(|a, b| {
            let comparison = (a.0, a.1).cmp(&(b.0, b.1));
            let comparison = if descending {
                comparison.reverse()
            } else {
                comparison
            };
            comparison.then_with(|| a.2.cmp(&b.2))
        });
        return keys.into_iter().map(|(.., index)| index as usize).collect();
    }
    order.sort_unstable_by(|a, b| {
        let a = &processes[*a];
        let b = &processes[*b];
        let comparison = match (column, a.start_time == 0, b.start_time == 0) {
            (ProcessColumn::Age, true, false) => Ordering::Greater,
            (ProcessColumn::Age, false, true) => Ordering::Less,
            _ => {
                let comparison = column.compare(a, b, memory);
                if descending {
                    comparison.reverse()
                } else {
                    comparison
                }
            }
        };
        comparison.then_with(|| a.pid.cmp(&b.pid))
    });
    order
}

/// The first eight bytes of `text` as a number that orders as they do: most pairs of
/// keys differ there, and then no comparison reads the strings.
fn first_bytes(text: &str) -> u64 {
    let mut first = [0_u8; 8];
    let length = text.len().min(8);
    first[..length].copy_from_slice(&text.as_bytes()[..length]);
    u64::from_be_bytes(first)
}

pub fn bytes(value: u64) -> String {
    let mut amount = value as f64;
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut unit = 0;
    while amount >= 1000. && unit < units.len() - 1 {
        amount /= 1000.;
        unit += 1;
    }
    format!("{amount:.1} {}", units[unit])
}

#[cfg(test)]
mod history_process_tests {
    use super::*;

    #[test]
    fn history_process_match_prefers_the_highest_cpu_instance_and_marks_missing_names() {
        let processes = crate::test_data::snapshot().processes;
        let name = processes[0].name.clone();
        let best = processes
            .iter()
            .filter(|p| p.name == name)
            .max_by(|a, b| a.cpu_usage.total_cmp(&b.cpu_usage))
            .unwrap();
        assert_eq!(
            running_history_process(&name, &processes).map(ProcessKey::from),
            Some(ProcessKey::from(best))
        );
        assert!(running_history_process("process-that-exited", &processes).is_none());
    }

    #[test]
    fn history_row_action_opens_running_processes_and_only_selects_exited_processes() {
        let processes = crate::test_data::snapshot().processes;
        let running_name = processes[0].name.clone();
        let running_key = running_history_process(&running_name, &processes)
            .map(ProcessKey::from)
            .unwrap();
        assert_eq!(
            history_row_action(&running_name, &processes),
            HistoryRowAction::OpenDetail(running_key)
        );
        assert_eq!(
            history_row_action("process-that-exited", &processes),
            HistoryRowAction::SelectOnly
        );
    }
}

pub fn duration(seconds: u64) -> String {
    if seconds >= 86400 {
        format!(
            "{}d {}h {}m",
            seconds / 86400,
            seconds / 3600 % 24,
            seconds / 60 % 60
        )
    } else {
        format!(
            "{}h {}m {}s",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    }
}

fn compact_duration(seconds: u64) -> String {
    if seconds >= 86400 {
        format!("{}d {:02}h", seconds / 86400, seconds / 3600 % 24)
    } else if seconds >= 3600 {
        format!("{}h {:02}m", seconds / 3600, seconds / 60 % 60)
    } else if seconds >= 60 {
        format!("{}m", seconds / 60)
    } else {
        format!("{seconds}s")
    }
}

#[cfg(test)]
mod tests;

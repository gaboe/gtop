//! The COMMAND cell's text, made once per process.

use std::{collections::HashMap, sync::Arc};

use gtop_core::ProcessInfo;
use gtop_model::{command_display::CommandDisplay, model::ProcessKey};

/// One process's display, with the input it was made from: the display is made
/// again only when that input changes (the sampler fills argv in after it first
/// lists a process).
struct Entry {
    argv: Vec<String>,
    command: String,
    name: String,
    display: Arc<CommandDisplay>,
}

/// The displays of the COMMAND column, by process. A row asks every sample; a
/// process whose argv, command and name did not change gets the display it had.
pub struct CommandCache {
    home: String,
    entries: HashMap<ProcessKey, Entry>,
}

impl CommandCache {
    pub fn new(home: String) -> Self {
        Self {
            home,
            entries: HashMap::new(),
        }
    }

    /// The display of `process`: the stored one while its input is the same.
    pub fn display(&mut self, process: &ProcessInfo) -> Arc<CommandDisplay> {
        let key = ProcessKey::from(process);
        if let Some(entry) = self.entries.get(&key)
            && entry.argv == process.argv
            && entry.command == process.command
            && entry.name == process.name
        {
            return entry.display.clone();
        }
        let display = Arc::new(CommandDisplay::new(
            &process.argv,
            &process.command,
            &process.name,
            &self.home,
        ));
        self.entries.insert(
            key,
            Entry {
                argv: process.argv.clone(),
                command: process.command.clone(),
                name: process.name.clone(),
                display: display.clone(),
            },
        );
        display
    }

    /// Drops the displays of processes that left `processes`.
    pub fn retain(&mut self, processes: &[ProcessInfo]) {
        // The cache holds the rows in view, a few dozen: a scan beats a set.
        self.entries.retain(|key, _| {
            processes
                .iter()
                .any(|process| process.pid == key.pid && process.start_time == key.start_time)
        });
    }

    /// How many displays are stored.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtop_model::test_data::process;

    fn daemon(argument: &str) -> ProcessInfo {
        let mut daemon = process(9, "ba-daemon", 1.);
        daemon.argv = vec!["/usr/libexec/ba-daemon".into(), argument.into()];
        daemon.command = daemon.argv.join(" ");
        daemon
    }

    #[test]
    fn the_same_command_gets_the_same_display_on_the_next_tick() {
        let mut cache = CommandCache::new("/Users/u".into());
        let first = cache.display(&daemon("--serve"));
        let second = cache.display(&daemon("--serve"));
        assert!(Arc::ptr_eq(&first, &second), "the second tick rebuilt it");
    }

    #[test]
    fn a_changed_argv_builds_the_display_again() {
        let mut cache = CommandCache::new("/Users/u".into());
        let first = cache.display(&daemon("--serve"));
        let second = cache.display(&daemon("--quiet"));
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(second.args, "--quiet");
    }

    #[test]
    fn a_process_that_left_the_list_is_dropped() {
        let mut cache = CommandCache::new(String::new());
        let kept = daemon("--serve");
        cache.display(&kept);
        cache.display(&process(10, "gone", 1.));
        assert_eq!(cache.len(), 2);
        cache.retain(std::slice::from_ref(&kept));
        assert_eq!(cache.len(), 1);
    }
}

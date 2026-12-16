//! The COMMAND cell's text, made once per process.

use std::{
    collections::HashMap,
    hash::{BuildHasherDefault, Hash, Hasher},
    sync::Arc,
};

use gtop_core::ProcessInfo;
use gtop_model::{command_display::CommandDisplay, model::ProcessKey};

/// One process's display, with the hash of the input it was made from: the
/// display is made again only when that hash changes (the sampler fills argv in
/// after it first lists a process).
struct Entry {
    input: u64,
    display: Arc<CommandDisplay>,
}

/// The displays of the COMMAND column, by process. A row or the sort asks every
/// sample; a process whose argv, command and name did not change gets the
/// display it had. The sampler drops the entry of a process with its trace
/// ([`CommandCache::forget`]), in the pass over the traces it makes anyway.
pub struct CommandCache {
    home: String,
    entries: HashMap<ProcessKey, Entry, BuildHasherDefault<KeyHasher>>,
}

/// A fast hasher for what the cache hashes: a [`ProcessKey`] (two integers) and a
/// command line, none of it from an attacker, so no cryptographic mixing. The
/// table is asked once for every process of a sample when the rows are sorted
/// by COMMAND, and each row in view asks for its input hash.
#[derive(Default)]
struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        for word in words {
            self.write_u64(u64::from_le_bytes(*word));
        }
        let mut last = [0_u8; 8];
        last[..rest.len()].copy_from_slice(rest);
        self.write_u64(u64::from_le_bytes(last) ^ ((rest.len() as u64) << 56));
    }

    fn write_u32(&mut self, value: u32) {
        self.write_u64(u64::from(value));
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl CommandCache {
    pub fn new(home: String) -> Self {
        Self {
            home,
            entries: HashMap::default(),
        }
    }

    /// The display of `process`: the stored one while its input is the same.
    pub fn display(&mut self, process: &ProcessInfo) -> Arc<CommandDisplay> {
        let input = input_hash(process);
        let key = ProcessKey::from(process);
        if let Some(entry) = self.entries.get(&key)
            && entry.input == input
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
                input,
                display: display.clone(),
            },
        );
        display
    }

    /// Drops the display of the process `key`, which left the list.
    pub fn forget(&mut self, key: &ProcessKey) {
        self.entries.remove(key);
    }

    /// Drops every display and gives their memory back: the rows in view make the
    /// ones they need again.
    pub fn clear(&mut self) {
        self.entries = HashMap::default();
    }

    /// How many displays are stored.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// What the display is made from, as one number: the command line and the sizes of
/// argv and the name. The sampler makes `command` from argv, so a change of argv
/// shows in it; the strings of argv and the name stay unread, which keeps a tick
/// from touching more memory than the row's own text does.
fn input_hash(process: &ProcessInfo) -> u64 {
    let mut hasher = KeyHasher::default();
    process.argv.len().hash(&mut hasher);
    process.name.len().hash(&mut hasher);
    process.command.hash(&mut hasher);
    hasher.finish()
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
    fn clearing_drops_the_displays_and_their_capacity() {
        let mut cache = CommandCache::new(String::new());
        for pid in 1..=50 {
            cache.display(&process(pid, "tool", 1.));
        }
        assert_eq!(cache.len(), 50);
        cache.clear();
        assert!(cache.is_empty());
        assert_eq!(cache.entries.capacity(), 0);
    }

    #[test]
    fn a_process_that_left_the_list_is_dropped() {
        let mut cache = CommandCache::new(String::new());
        let kept = daemon("--serve");
        cache.display(&kept);
        cache.display(&process(10, "gone", 1.));
        assert_eq!(cache.len(), 2);
        cache.forget(&ProcessKey::from(&process(10, "gone", 1.)));
        assert_eq!(cache.len(), 1);
        cache.forget(&ProcessKey::from(&kept));
        assert!(cache.is_empty());
    }
}

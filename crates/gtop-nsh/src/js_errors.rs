//! The app's log: its warnings and errors go to stderr. Only the app installs this logger
//! (`main.rs`); the tests and the examples do not.

use log::{Level, LevelFilter, Log, Metadata, Record};

static STDERR: Stderr = Stderr;

struct Stderr;

impl Log for Stderr {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= Level::Warn
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            eprintln!("{} {}: {}", record.level(), record.target(), record.args());
        }
    }

    fn flush(&self) {}
}

/// Installs the logger. Records of level Warn and Error go to stderr.
pub fn install() {
    if log::set_logger(&STDERR).is_ok() {
        log::set_max_level(LevelFilter::Warn);
    }
}

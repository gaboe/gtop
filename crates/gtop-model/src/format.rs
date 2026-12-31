//! Time and label helpers that the models and both apps share.

/// Formats a Unix time in the local time zone, or "Unavailable" when it is out of range.
pub fn timestamp(seconds: u64, format: &str) -> String {
    chrono::DateTime::from_timestamp(seconds as i64, 0)
        .map(|t| t.with_timezone(&chrono::Local).format(format).to_string())
        .unwrap_or_else(|| "Unavailable".into())
}

/// The current Unix time in seconds.
pub fn now() -> f64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    #[cfg(any(test, feature = "test-data"))]
    let now = match FROZEN.load(std::sync::atomic::Ordering::SeqCst) {
        0 => now,
        frozen => frozen as f64,
    } + SKIPPED.load(std::sync::atomic::Ordering::SeqCst) as f64;
    now
}

/// The time the clock of [`now`] stands at, or zero while it runs.
#[cfg(any(test, feature = "test-data"))]
static FROZEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Stops the clock of [`now`] at `at`: only a skip moves it from then on, so a test
/// writes the same times in every run and no time passes between two samples.
#[cfg(any(test, feature = "test-data"))]
pub fn stop_clock(at: u64) {
    FROZEN.store(at, std::sync::atomic::Ordering::SeqCst);
}

/// The seconds tests moved the clock of [`now`] on.
#[cfg(any(test, feature = "test-data"))]
static SKIPPED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Moves the clock of [`now`] to the first second of its next minute, so that a test
/// does not wait for it.
#[cfg(any(test, feature = "test-data"))]
pub fn skip_to_next_minute() {
    let left = 60 - now() as u64 % 60;
    SKIPPED.fetch_add(left, std::sync::atomic::Ordering::SeqCst);
}

/// Puts a hair space between the characters of a label.
pub fn tracked(text: impl AsRef<str>) -> String {
    text.as_ref()
        .chars()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join("\u{200a}")
}

//! Time and label helpers that the models and both apps share.

/// Formats a Unix time in the local time zone, or "Unavailable" when it is out of range.
pub fn timestamp(seconds: u64, format: &str) -> String {
    chrono::DateTime::from_timestamp(seconds as i64, 0)
        .map(|t| t.with_timezone(&chrono::Local).format(format).to_string())
        .unwrap_or_else(|| "Unavailable".into())
}

/// The current Unix time in seconds.
pub fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

/// Puts a hair space between the characters of a label.
pub fn tracked(text: impl AsRef<str>) -> String {
    text.as_ref()
        .chars()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join("\u{200a}")
}

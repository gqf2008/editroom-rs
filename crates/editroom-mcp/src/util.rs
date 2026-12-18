//! Small helpers shared by the HTTP, stdio and tool layers.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// Locks a mutex, recovering the guard when another thread panicked while
/// holding it (a poisoned lock must not take the whole server down).
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Times in the protocol are shown to three decimals, like the original.
pub(crate) fn round3(value: f64) -> f64 {
    if !value.is_finite() {
        return value;
    }
    (value * 1000.0).round() / 1000.0
}

/// A UUID as the original writes it: uppercase, hyphenated.
pub(crate) fn uuid_string(id: uuid::Uuid) -> String {
    id.to_string().to_uppercase()
}

/// Expands a leading `~/` (or a bare `~`) against `$HOME`; anything else is
/// returned unchanged. Like the original's `expandingTildeInPath`.
pub(crate) fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~"
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home);
    }
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(trimmed)
}

/// Absolute path for a user-supplied path, keeping the error message readable.
pub(crate) fn absolute(path: &Path) -> Result<PathBuf, String> {
    std::path::absolute(path).map_err(|error| format!("{}: {error}", path.display()))
}

//! The error type: what can go wrong around the settings file and how it
//! is said. Nothing here panics: a read that runs into a problem falls back
//! to the defaults and reports it through [`SettingsError`].

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::value::Kind;

/// Everything that can go wrong around the settings file.
///
/// A *read* never returns it: the defaults (or the last values read) stay in
/// effect and the problem is kept in [`crate::Settings::last_error`]. A
/// *write* returns it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SettingsError {
    /// The file exists but cannot be used as settings: invalid JSON, a top
    /// level that is not an object, or a file larger than
    /// [`crate::MAX_FILE_BYTES`]. The defaults are in effect and the file is
    /// left exactly as it is until it is fixed.
    Corrupt { path: PathBuf, reason: String },
    /// The file could not be looked at, read or written.
    Io {
        path: PathBuf,
        /// What was being done: `examine`, `read` or `write`.
        operation: &'static str,
        kind: io::ErrorKind,
        message: String,
    },
    /// The key is not declared in [`crate::keys`]: every key lives there.
    UnknownKey { key: String },
    /// The key is declared with another type than the value given.
    TypeMismatch {
        key: String,
        expected: Kind,
        found: Kind,
    },
    /// The value cannot be written: a [`crate::Value::Null`], or a number
    /// JSON cannot carry.
    InvalidValue { key: String, reason: String },
}

impl SettingsError {
    pub(crate) fn corrupt(path: &Path, reason: impl Into<String>) -> Self {
        SettingsError::Corrupt {
            path: path.to_path_buf(),
            reason: reason.into(),
        }
    }

    pub(crate) fn io(path: &Path, operation: &'static str, error: &io::Error) -> Self {
        SettingsError::Io {
            path: path.to_path_buf(),
            operation,
            kind: error.kind(),
            message: error.to_string(),
        }
    }
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SettingsError::Corrupt { path, reason } => write!(
                f,
                "{} is not a settings file ({}); the default settings are in use and the file was not changed",
                path.display(),
                reason
            ),
            SettingsError::Io {
                path,
                operation,
                message,
                ..
            } => write!(f, "cannot {} {}: {}", operation, path.display(), message),
            SettingsError::UnknownKey { key } => {
                write!(
                    f,
                    "\"{key}\" is not a settings key (editroom_settings::keys lists them all)"
                )
            }
            SettingsError::TypeMismatch {
                key,
                expected,
                found,
            } => write!(
                f,
                "settings key \"{key}\" holds a {expected}, not a {found}"
            ),
            SettingsError::InvalidValue { key, reason } => {
                write!(f, "settings key \"{key}\" cannot hold {reason}")
            }
        }
    }
}

impl std::error::Error for SettingsError {}

/// The result of a write.
pub type Result<T> = std::result::Result<T, SettingsError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_problem_names_what_and_where() {
        let path = Path::new("/tmp/x/settings.json");
        let corrupt = SettingsError::corrupt(path, "invalid JSON: expected value");
        assert_eq!(
            corrupt.to_string(),
            "/tmp/x/settings.json is not a settings file (invalid JSON: expected value); the default settings are in use and the file was not changed"
        );
        let io = SettingsError::io(
            path,
            "read",
            &io::Error::new(io::ErrorKind::PermissionDenied, "denied"),
        );
        assert_eq!(io.to_string(), "cannot read /tmp/x/settings.json: denied");
        assert!(matches!(
            io,
            SettingsError::Io {
                kind: io::ErrorKind::PermissionDenied,
                ..
            }
        ));
        let unknown = SettingsError::UnknownKey {
            key: "a.b".to_string(),
        };
        assert!(
            unknown
                .to_string()
                .contains("\"a.b\" is not a settings key")
        );
        let mismatch = SettingsError::TypeMismatch {
            key: "a.b".to_string(),
            expected: Kind::String,
            found: Kind::Bool,
        };
        assert_eq!(
            mismatch.to_string(),
            "settings key \"a.b\" holds a string, not a bool"
        );
        let invalid = SettingsError::InvalidValue {
            key: "a.b".to_string(),
            reason: "a missing value".to_string(),
        };
        assert_eq!(
            invalid.to_string(),
            "settings key \"a.b\" cannot hold a missing value"
        );
    }
}

//! Error type shared by the analysis crate.

use std::fmt;

/// Everything the analysis crate can fail with.
///
/// `Unavailable` is the graceful-degradation signal: no whisper binary, no
/// model, no tagger or no local endpoint. Callers annotate the UI with it and
/// fall back to what does not need a model; it is never a panic.
#[derive(Debug, Clone, PartialEq)]
pub enum AnalysisError {
    /// A provider cannot run on this machine (missing program, model or endpoint).
    Unavailable(String),
    /// A request or configuration value is not usable.
    InvalidInput(String),
    /// A provider ran but failed (non-zero exit, malformed output, ...).
    Provider { provider: String, message: String },
    /// A provider (or its audio extraction) did not finish in time and was
    /// stopped.
    Timeout { provider: String, after_secs: f64 },
    /// The caller cancelled the call through a [`crate::CancelToken`]; a
    /// running child (its whole process group / tree) was stopped at once.
    Cancelled,
    /// File system or process-spawn error.
    Io(String),
    /// Decoding a media file (or an image) failed.
    Media(String),
}

impl fmt::Display for AnalysisError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AnalysisError::Unavailable(reason) => write!(f, "unavailable: {reason}"),
            AnalysisError::InvalidInput(why) => write!(f, "invalid input: {why}"),
            AnalysisError::Provider { provider, message } => {
                write!(f, "provider {provider} failed: {message}")
            }
            AnalysisError::Timeout {
                provider,
                after_secs,
            } => {
                // Sub-second limits (e.g. a misconfigured 0.01 s) printed as
                // "0.0 s" before; two decimals keep them readable.
                let secs = if *after_secs < 10.0 {
                    format!("{after_secs:.2}")
                } else {
                    format!("{after_secs:.1}")
                };
                write!(
                    f,
                    "provider {provider} timed out after {secs} s and was stopped"
                )
            }
            AnalysisError::Cancelled => write!(f, "cancelled"),
            AnalysisError::Io(message) => write!(f, "io error: {message}"),
            AnalysisError::Media(message) => write!(f, "media error: {message}"),
        }
    }
}

impl std::error::Error for AnalysisError {}

impl From<std::io::Error> for AnalysisError {
    fn from(error: std::io::Error) -> Self {
        AnalysisError::Io(error.to_string())
    }
}

impl From<editroom_media::Error> for AnalysisError {
    fn from(error: editroom_media::Error) -> Self {
        AnalysisError::Media(error.to_string())
    }
}

/// Result alias for the analysis crate.
pub type Result<T> = std::result::Result<T, AnalysisError>;

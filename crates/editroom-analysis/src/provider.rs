//! The provider contract shared by transcript providers and content taggers,
//! and the status/outcome shapes a UI can annotate directly.
//!
//! Everything here degrades instead of failing: a provider whose binary or
//! model is missing reports `available == false` with a `reason`, and the
//! service calls return `Outcome::Unavailable { provider, reason }` — no
//! panic, and a caller that wants to show "transcription needs whisper.cpp"
//! has the text to show.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::transcript::Transcript;

/// Availability of one provider, for UI status lines and search degradation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderStatus {
    /// Provider name, e.g. `"whisper-cli"` or `"external-cmd-tagger"`.
    pub provider: String,
    /// Whether it can run right now (program found and model/endpoint usable).
    pub available: bool,
    /// Why it cannot run, when `available` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Version identity used in cache keys, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

impl ProviderStatus {
    /// An available provider.
    pub fn available(provider: impl Into<String>, version: impl Into<String>) -> Self {
        ProviderStatus {
            provider: provider.into(),
            available: true,
            reason: None,
            version: Some(version.into()),
        }
    }

    /// An unavailable provider with a human-readable reason.
    pub fn unavailable(provider: impl Into<String>, reason: impl Into<String>) -> Self {
        ProviderStatus {
            provider: provider.into(),
            available: false,
            reason: Some(reason.into()),
            version: None,
        }
    }
}

/// One transcription request: which file, optionally in which language, with
/// or without word-level timestamps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptRequest {
    pub asset_path: PathBuf,
    /// A language code (e.g. `"en"`); `None` lets the provider auto-detect.
    pub language: Option<String>,
    /// Ask for word timestamps when the provider supports them.
    pub word_timestamps: bool,
}

impl TranscriptRequest {
    /// A request for `asset_path` with word timestamps on and auto language.
    pub fn new(asset_path: impl Into<PathBuf>) -> Self {
        TranscriptRequest {
            asset_path: asset_path.into(),
            language: None,
            word_timestamps: true,
        }
    }

    /// Sets the language code.
    pub fn language(mut self, language: impl Into<String>) -> Self {
        self.language = Some(language.into());
        self
    }

    /// Turns word timestamps on or off.
    pub fn word_timestamps(mut self, on: bool) -> Self {
        self.word_timestamps = on;
        self
    }
}

/// A transcript provider (e.g. a whisper-compatible CLI).
pub trait Provider {
    /// Stable provider name used in cache keys and status lines.
    fn name(&self) -> &str;
    /// Version identity folded into cache keys; changes invalidate the cache.
    fn version(&self) -> &str;
    /// Whether the provider can run right now, and why not.
    fn status(&self) -> ProviderStatus;
    /// Convenience for [`Provider::status`]'s `available` flag.
    fn available(&self) -> bool {
        self.status().available
    }
    /// Transcribes one file; returns the words and segments with times.
    fn transcribe(&self, request: &TranscriptRequest) -> Result<Transcript>;
    /// [`Provider::transcribe`] with an external cancel token: a running
    /// provider child is killed (its whole process group / tree) and the
    /// call returns [`crate::AnalysisError::Cancelled`] as soon as `cancel`
    /// fires. The default keeps the provider's own `transcribe` (no
    /// interruptible child).
    fn transcribe_with_cancel(
        &self,
        request: &TranscriptRequest,
        cancel: &crate::CancelToken,
    ) -> Result<Transcript> {
        if cancel.is_cancelled() {
            return Err(crate::AnalysisError::Cancelled);
        }
        self.transcribe(request)
    }
}

/// What a cached service call produced. `Unavailable` is the graceful
/// degradation result; `Failed` keeps a provider error as text so a UI can
/// show it without losing the rest of the session.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome<T> {
    /// The provider produced the value (from cache or fresh).
    Ready(T),
    /// The provider cannot run on this machine; `reason` says why.
    Unavailable { provider: String, reason: String },
    /// The provider ran but failed.
    Failed { provider: String, error: String },
}

/// Result of asking for a transcript.
pub type TranscribeResult = Outcome<Transcript>;
/// Result of asking for content tags.
pub type TagResult = Outcome<crate::tags::AssetTags>;

impl<T> Outcome<T> {
    /// The value when ready.
    pub fn value(&self) -> Option<&T> {
        match self {
            Outcome::Ready(value) => Some(value),
            _ => None,
        }
    }

    /// Whether the provider was unavailable.
    pub fn is_unavailable(&self) -> bool {
        matches!(self, Outcome::Unavailable { .. })
    }

    /// Whether the provider ran and failed.
    pub fn is_failed(&self) -> bool {
        matches!(self, Outcome::Failed { .. })
    }

    /// The reason an outcome was not ready (unavailable or failure text).
    pub fn reason(&self) -> Option<&str> {
        match self {
            Outcome::Ready(_) => None,
            Outcome::Unavailable { reason, .. } => Some(reason),
            Outcome::Failed { error, .. } => Some(error),
        }
    }

    /// Turns `Unavailable` and `Failed` into an error, keeping the value on
    /// the happy path.
    pub fn into_result(self) -> Result<T> {
        match self {
            Outcome::Ready(value) => Ok(value),
            Outcome::Unavailable { reason, .. } => {
                Err(crate::error::AnalysisError::Unavailable(reason))
            }
            Outcome::Failed { provider, error } => Err(crate::error::AnalysisError::Provider {
                provider,
                message: error,
            }),
        }
    }
}

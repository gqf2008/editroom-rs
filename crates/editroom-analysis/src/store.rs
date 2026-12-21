//! Cached services over providers: cache lookup, provider availability and
//! the graceful `Outcome` shape, without making callers handle cache files.
//!
//! A cache key is the asset fingerprint (path, size, mtime) plus the
//! provider's version and the request options, so a changed file, an upgraded
//! provider or a different language is a cache miss rather than stale data.

use std::path::PathBuf;

use crate::cache::{AssetFingerprint, JsonCache, default_cache_dir};
use crate::cancel::CancelToken;
use crate::error::AnalysisError;
use crate::provider::{Outcome, Provider, TagResult, TranscribeResult, TranscriptRequest};
use crate::tags::{AssetTags, TagRequest, Tagger};
use crate::transcript::Transcript;

const TRANSCRIPTS: &str = "transcripts";
const TAGS: &str = "tags";

/// Cached transcription: checks the cache, runs the provider when needed and
/// writes the result back.
#[derive(Debug, Clone)]
pub struct TranscriptStore {
    cache: JsonCache,
}

impl TranscriptStore {
    /// A store rooted at `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        TranscriptStore {
            cache: JsonCache::new(dir),
        }
    }

    /// A store in [`default_cache_dir`].
    pub fn with_default_dir() -> Self {
        TranscriptStore::new(default_cache_dir())
    }

    /// The underlying JSON cache.
    pub fn cache(&self) -> &JsonCache {
        &self.cache
    }

    /// The cache key for this provider and request, or `None` when the asset
    /// cannot be stat'ed.
    pub fn key(&self, provider: &dyn Provider, request: &TranscriptRequest) -> Option<String> {
        let fingerprint =
            AssetFingerprint::new(&request.asset_path, provider.name(), provider.version()).ok()?;
        Some(fingerprint.key(&request_extra(request)))
    }

    /// Returns a previously cached transcript without running the provider.
    pub fn cached(
        &self,
        provider: &dyn Provider,
        request: &TranscriptRequest,
    ) -> Option<Transcript> {
        let key = self.key(provider, request)?;
        self.cache.read(TRANSCRIPTS, &key)
    }

    /// Transcribes `request`, using the cache when valid. Never panics:
    /// an unavailable provider comes back as `Outcome::Unavailable` with the
    /// reason, and a provider failure as `Outcome::Failed`.
    pub fn transcribe(
        &self,
        provider: &dyn Provider,
        request: &TranscriptRequest,
    ) -> TranscribeResult {
        self.transcribe_with_cancel(provider, request, &CancelToken::new())
    }

    /// [`TranscriptStore::transcribe`] with an external cancel token: a
    /// provider that observes the token (the built-in ones all do) kills its
    /// running child and returns `Cancelled`, surfaced here as `Failed` with
    /// the cancellation text. A call that returns that cancellation error
    /// writes nothing to the cache. A provider that does not observe the
    /// token (the default trait method only checks it before running) can
    /// still finish and cache its result after `cancel` fired.
    pub fn transcribe_with_cancel(
        &self,
        provider: &dyn Provider,
        request: &TranscriptRequest,
        cancel: &CancelToken,
    ) -> TranscribeResult {
        if cancel.is_cancelled() {
            return Outcome::Failed {
                provider: provider.name().to_owned(),
                error: AnalysisError::Cancelled.to_string(),
            };
        }
        let status = provider.status();
        if !status.available {
            return Outcome::Unavailable {
                provider: status.provider,
                reason: status
                    .reason
                    .unwrap_or_else(|| "provider unavailable".to_owned()),
            };
        }
        let key =
            match AssetFingerprint::new(&request.asset_path, provider.name(), provider.version()) {
                Ok(fingerprint) => fingerprint.key(&request_extra(request)),
                Err(error) => {
                    return Outcome::Failed {
                        provider: provider.name().to_owned(),
                        error: error.to_string(),
                    };
                }
            };
        if let Some(hit) = self.cache.read::<Transcript>(TRANSCRIPTS, &key) {
            return Outcome::Ready(hit);
        }
        match provider.transcribe_with_cancel(request, cancel) {
            Ok(transcript) => {
                if let Err(error) = self.cache.write(TRANSCRIPTS, &key, &transcript) {
                    eprintln!("editroom-analysis: could not cache transcript: {error}");
                }
                Outcome::Ready(transcript)
            }
            Err(error) => Outcome::Failed {
                provider: provider.name().to_owned(),
                error: error.to_string(),
            },
        }
    }
}

fn request_extra(request: &TranscriptRequest) -> String {
    format!(
        "lang={}|words={}",
        request.language.as_deref().unwrap_or("auto"),
        request.word_timestamps
    )
}

/// Cached content tagging: checks the cache, runs the tagger when needed and
/// writes the result back.
#[derive(Debug, Clone)]
pub struct TagStore {
    cache: JsonCache,
}

impl TagStore {
    /// A store rooted at `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        TagStore {
            cache: JsonCache::new(dir),
        }
    }

    /// A store in [`default_cache_dir`].
    pub fn with_default_dir() -> Self {
        TagStore::new(default_cache_dir())
    }

    /// The underlying JSON cache.
    pub fn cache(&self) -> &JsonCache {
        &self.cache
    }

    /// The cache key for this tagger and request, or `None` when the asset
    /// cannot be stat'ed.
    pub fn key(&self, tagger: &dyn Tagger, request: &TagRequest) -> Option<String> {
        let fingerprint =
            AssetFingerprint::new(&request.asset_path, tagger.name(), tagger.version()).ok()?;
        Some(fingerprint.key(&tag_request_extra(request)))
    }

    /// Returns cached tags without running the tagger.
    pub fn cached(&self, tagger: &dyn Tagger, request: &TagRequest) -> Option<AssetTags> {
        let key = self.key(tagger, request)?;
        self.cache.read(TAGS, &key)
    }

    /// Tags `request`, using the cache when valid. Unavailable taggers come
    /// back as `Outcome::Unavailable` with the reason, so callers can switch
    /// to the degraded search path.
    pub fn tag(&self, tagger: &dyn Tagger, request: &TagRequest) -> TagResult {
        self.tag_with_cancel(tagger, request, &CancelToken::new())
    }

    /// [`TagStore::tag`] with an external cancel token: a tagger that
    /// observes the token (the built-in command / HTTP backends do) stops and
    /// returns `Cancelled`, surfaced here as `Failed` with the cancellation
    /// text. A call that returns that cancellation error writes nothing to
    /// the cache. A tagger that does not observe the token (the default trait
    /// method only checks it before running) can still finish and cache its
    /// result after `cancel` fired.
    pub fn tag_with_cancel(
        &self,
        tagger: &dyn Tagger,
        request: &TagRequest,
        cancel: &CancelToken,
    ) -> TagResult {
        if cancel.is_cancelled() {
            return Outcome::Failed {
                provider: tagger.name().to_owned(),
                error: AnalysisError::Cancelled.to_string(),
            };
        }
        let status = tagger.status();
        if !status.available {
            return Outcome::Unavailable {
                provider: status.provider,
                reason: status
                    .reason
                    .unwrap_or_else(|| "tagger unavailable".to_owned()),
            };
        }
        let key = match AssetFingerprint::new(&request.asset_path, tagger.name(), tagger.version())
        {
            Ok(fingerprint) => fingerprint.key(&tag_request_extra(request)),
            Err(error) => {
                return Outcome::Failed {
                    provider: tagger.name().to_owned(),
                    error: error.to_string(),
                };
            }
        };
        if let Some(hit) = self.cache.read::<AssetTags>(TAGS, &key) {
            return Outcome::Ready(hit);
        }
        match tagger.tag_with_cancel(request, cancel) {
            Ok(tags) => {
                if let Err(error) = self.cache.write(TAGS, &key, &tags) {
                    eprintln!("editroom-analysis: could not cache tags: {error}");
                }
                Outcome::Ready(tags)
            }
            Err(error) => Outcome::Failed {
                provider: tagger.name().to_owned(),
                error: error.to_string(),
            },
        }
    }
}

fn tag_request_extra(request: &TagRequest) -> String {
    let times: Vec<String> = request
        .times
        .iter()
        .map(|time| format!("{time:.3}"))
        .collect();
    format!(
        "duration={}|frames={}|times={}",
        request
            .duration
            .map(|value| format!("{value:.3}"))
            .unwrap_or_else(|| "-".to_owned()),
        request.frames,
        times.join(",")
    )
}

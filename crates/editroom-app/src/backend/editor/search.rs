//! Content search over the library: the app's Search panel wired to the real
//! `editroom-analysis` providers.
//!
//! The original searches Vision scene tags (`Engine/SceneTags.swift`) and
//! Apple Speech transcripts (`Engine/Transcripts.swift`). This port searches
//! what `editroom-analysis` provides from the settings file
//! (`AnalysisConfig::load`, hot reloaded):
//!
//! - transcripts from a whisper-compatible CLI (`analysis.whisperBin` /
//!   `whisperModel` / `whisperFlavor` / `whisperLanguage` / ...), cached by
//!   file + provider identity in `TranscriptStore`;
//! - content tags from a local tagger command or loopback HTTP endpoint
//!   (`analysis.taggerCmd` / `taggerArgs` / `taggerUrl`), cached in
//!   `TagStore`.
//!
//! Cost and threading: building the providers may run `<program> --help`
//! (seconds) and tagging or transcribing an asset spawns a local model
//! process. None of that runs on the UI thread — [`refresh_search`] starts
//! one worker thread whenever the library signature or the settings-file
//! stamp changes (so a settings edit rebuilds the index and its caches), and
//! folds its results in on the next refreshes: first the entries from the
//! disk caches, then one update per asset whose transcript/tags were just
//! produced. A provider that is unavailable (or fails on an asset) degrades
//! the search to what is left and says why in the panel
//! (`SearchView::tagger_status` / `transcript_status` / `notes`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use editroom_analysis::provider::ProviderStatus;
use editroom_analysis::{
    AnalysisConfig, AssetTags, CancelToken, MatchSource, Outcome, SearchEntry, SearchIndex,
    SearchOptions, TagRequest, TagStore, Transcript, TranscriptRequest, TranscriptStore,
};
use editroom_project::{ClipId as ProjectClipId, MediaKind};

use super::EditorBackend;
use crate::i18n::{self, Key};
use crate::view_model::{SearchHitView, SearchView};

/// One library asset the index covers, taken on the UI thread when a build
/// starts.
#[derive(Clone, Debug)]
struct SearchAsset {
    asset_id: String,
    name: String,
    path: PathBuf,
    kind: MediaKind,
    duration: f64,
    /// Whether the asset has an audio stream to transcribe (silent videos
    /// and images are not sent to the transcript provider).
    has_audio: bool,
}

/// What the analysis worker sends to the UI thread.
enum SearchMsg {
    /// Provider statuses plus the entries holding whatever was cached on disk
    /// (sent once at the start, before any model runs). `pending` is how many
    /// assets still need a fresh transcript or tags.
    Index {
        entries: Vec<SearchEntry>,
        tagger: ProviderStatus,
        /// The whisper provider's structured availability; the panel's
        /// status line is composed and localized on the UI side
        /// (`query_index`), so a language switch re-renders it.
        transcript: ProviderStatus,
        pending: usize,
    },
    /// One fresh analysis result for one asset.
    Update {
        asset_id: String,
        transcript: Option<Transcript>,
        tags: Option<AssetTags>,
        notes: Vec<String>,
    },
    /// Every asset was attempted (the per-asset failures already arrived with
    /// their `Update`s).
    Finished,
}

/// The background index build in flight. Dropping it (project reset, new
/// build, shutdown) asks the worker to stop: the token is checked between
/// assets and inside the blocking provider call, so a whisper/tagger child
/// that is already running is killed within milliseconds (issue 15).
pub(super) struct SearchJob {
    rx: Receiver<SearchMsg>,
    cancel: CancelToken,
}

impl Drop for SearchJob {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// Rebuilds the search view for `backend.search_query`: starts a background
/// index build when the library signature or the settings-file stamp changed
/// (providers and their configuration are re-read then), folds in whatever
/// the worker has sent, and re-runs the query when the query or the index
/// moved.
pub(super) fn refresh_search(
    backend: &mut EditorBackend,
    items: &[(ProjectClipId, String, String, MediaKind, f64, bool)],
    _revision: u64,
) {
    let query = backend.search_query.clone();
    let key: Vec<(ProjectClipId, String, String, String, u64, bool)> = items
        .iter()
        .map(|(id, name, url, kind, duration, has_audio)| {
            (
                *id,
                name.clone(),
                url.clone(),
                format!("{kind:?}"),
                duration.to_bits(),
                *has_audio,
            )
        })
        .collect();
    // Only the analysis-relevant configuration (the `analysis.*` values and
    // their env fallbacks `AnalysisConfig::load()` resolves) rebuilds the
    // index; unrelated settings (`app.*`, `mcp.*`, `magic.*`) do not restart
    // a transcription/tagging run.
    let config = AnalysisConfig::load();
    let digest = config_digest(&config);
    let rebuild = backend.search_library_key != key || backend.search_config_digest != Some(digest);
    if rebuild {
        start_build(backend, items, key, digest, config);
    }
    poll_job(backend);
    // Nothing moved and the query is already answered: keep the last result.
    // (`search_stale` is only the index rebuild inside `poll_job`; `search_dirty`
    // is the published view being out of date with the index/status/query.)
    let lang = crate::i18n::current();
    if !backend.search_dirty && backend.search.query == query && backend.search_lang == Some(lang) {
        return;
    }
    backend.search_lang = Some(lang);
    query_index(backend, &query);
    backend.search_dirty = false;
}

/// Starts a fresh build: cancels the previous worker, snapshots the library
/// and spawns the analysis worker (empty libraries need no worker).
pub(super) fn config_digest(config: &AnalysisConfig) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    config.whisper_enabled.hash(&mut hasher);
    config.whisper_bin.hash(&mut hasher);
    config.whisper_model.hash(&mut hasher);
    config
        .whisper_flavor
        .map(|flavor| flavor.as_str())
        .hash(&mut hasher);
    config.whisper_args.hash(&mut hasher);
    config.whisper_language.hash(&mut hasher);
    config.whisper_timeout.hash(&mut hasher);
    config.tagger_enabled.hash(&mut hasher);
    config.tagger_cmd.hash(&mut hasher);
    config.tagger_args.hash(&mut hasher);
    config.tagger_url.hash(&mut hasher);
    config.cache_dir.hash(&mut hasher);
    hasher.finish()
}

fn start_build(
    backend: &mut EditorBackend,
    items: &[(ProjectClipId, String, String, MediaKind, f64, bool)],
    key: Vec<(ProjectClipId, String, String, String, u64, bool)>,
    digest: u64,
    config: AnalysisConfig,
) {
    backend.search_job = None; // Drop cancels the old worker.
    let assets: Vec<SearchAsset> = items
        .iter()
        .map(|(id, name, url, kind, duration, has_audio)| SearchAsset {
            asset_id: id.to_string(),
            name: name.clone(),
            path: PathBuf::from(url),
            kind: *kind,
            duration: *duration,
            has_audio: *has_audio,
        })
        .collect();
    backend.search_meta = items
        .iter()
        .map(|(id, name, _url, _kind, _duration, _audio)| {
            let view_id = backend.ids.asset_view_id(*id);
            (id.to_string(), view_id, name.clone())
        })
        .collect();
    backend.search_library_key = key;
    backend.search_config_digest = Some(digest);
    backend.search_entries.clear();
    backend.search_notes.clear();
    backend.search_tagger = None;
    backend.search_transcript = None;
    // Until the worker's `Index` message arrives nothing is known: report 0
    // of N rather than a fake "N of N done".
    backend.search_pending = assets.len();
    backend.search_total = assets.len();
    backend.search_complete = assets.is_empty();
    // An empty index until the worker answers, so the query path stays valid.
    backend.search_index = Some(SearchIndex::new(
        Vec::new(),
        ProviderStatus::unavailable("local-tagger", "analysing the library…"),
    ));
    backend.search_stale = true;
    backend.search_dirty = true;
    if assets.is_empty() {
        return;
    }
    let (tx, rx) = mpsc::channel();
    let cancel = CancelToken::new();
    let worker_cancel = cancel.clone();
    let spawned = std::thread::Builder::new()
        .name("editroom-search".into())
        .spawn(move || run_worker(config, assets, tx, worker_cancel));
    match spawned {
        Ok(_handle) => backend.search_job = Some(SearchJob { rx, cancel }),
        Err(error) => {
            let message = format!("cannot start the analysis worker: {error}");
            eprintln!("editroom-app: search: {message}");
            backend.search_notes.push(message);
            backend.search_complete = true;
            backend.search_pending = 0;
        }
    }
}

/// Runs a fresh transcription for one asset under a process-wide per-asset
/// lock, so the Search worker and the caption worker never spawn two
/// whisper CLIs for the same file at the same time. The lock is keyed by the
/// transcription cache directory and the asset path (the store's cache
/// identity); after waiting, the on-disk cache is checked again so a
/// transcript the other worker just wrote is reused instead of transcribing
/// twice. Limitation: only this process is coordinated; a separate
/// editroom-app / MCP process can still transcribe the same asset at once
/// (the disk cache stays the shared arbiter).
pub(super) fn transcribe_serialised(
    store: &TranscriptStore,
    provider: &dyn editroom_analysis::Provider,
    request: &TranscriptRequest,
    cancel: &CancelToken,
) -> Outcome<Transcript> {
    type Locks = HashMap<(PathBuf, PathBuf), std::sync::Weak<Mutex<()>>>;
    static LOCKS: OnceLock<Mutex<Locks>> = OnceLock::new();
    let key = (
        store.cache().dir().to_path_buf(),
        request.asset_path.clone(),
    );
    let lock = {
        let mut map = LOCKS
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Drop entries whose holders are gone so the map stays bounded by
        // the assets being transcribed right now.
        map.retain(|_, weak| weak.strong_count() > 0);
        match map.get(&key).and_then(std::sync::Weak::upgrade) {
            Some(lock) => lock,
            None => {
                let lock = Arc::new(Mutex::new(()));
                map.insert(key, Arc::downgrade(&lock));
                lock
            }
        }
    };
    // Wait for the per-asset lock in small steps so a cancelled worker does
    // not sit behind the other worker's transcription.
    let _guard = loop {
        match lock.try_lock() {
            Ok(guard) => break guard,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => break poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                if cancel.is_cancelled() {
                    return cancelled_outcome(provider.name());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    };
    if cancel.is_cancelled() {
        return cancelled_outcome(provider.name());
    }
    if let Some(hit) = store.cached(provider, request) {
        return Outcome::Ready(hit);
    }
    store.transcribe_with_cancel(provider, request, cancel)
}

/// The outcome of a call stopped by its [`CancelToken`] (the workers check
/// the token again before logging or publishing it).
fn cancelled_outcome(provider: &str) -> Outcome<Transcript> {
    Outcome::Failed {
        provider: provider.to_owned(),
        error: editroom_analysis::AnalysisError::Cancelled.to_string(),
    }
}

/// The worker: build the providers (may run `<program> --help`), index the
/// disk caches, then run the tagger and whisper on the assets that have none.
fn run_worker(
    config: AnalysisConfig,
    assets: Vec<SearchAsset>,
    tx: mpsc::Sender<SearchMsg>,
    cancel: CancelToken,
) {
    // A worker cancelled before it started (job dropped right after spawn)
    // must not run the provider `<program> --help` probes.
    if cancel.is_cancelled() {
        return;
    }
    let whisper = config.whisper_cli();
    let whisper_status = editroom_analysis::Provider::status(&whisper);
    let tagger = config.tagger();
    let tagger_status = editroom_analysis::Tagger::status(&tagger);
    let cache_dir = config
        .cache_dir
        .clone()
        .unwrap_or_else(editroom_analysis::default_cache_dir);
    let transcripts = TranscriptStore::new(&cache_dir);
    let tags_store = TagStore::new(&cache_dir);

    // Phase 1: what the caches already hold; list the assets that need a run.
    let mut entries: Vec<SearchEntry> = Vec::with_capacity(assets.len());
    let mut needs_transcript: Vec<String> = Vec::new();
    let mut needs_tags: Vec<String> = Vec::new();
    let mut pending = 0usize;
    for asset in &assets {
        let wants_transcript = whisper_status.available && asset.has_audio;
        let wants_tags = tagger_status.available && asset.kind != MediaKind::Audio;
        let transcript = wants_transcript
            .then(|| transcripts.cached(&whisper, &TranscriptRequest::new(&asset.path)))
            .flatten();
        let tags = wants_tags
            .then(|| {
                tags_store.cached(
                    &tagger,
                    &TagRequest::new(&asset.path).duration(asset.duration),
                )
            })
            .flatten();
        let mut fresh = false;
        if wants_transcript && transcript.is_none() {
            needs_transcript.push(asset.asset_id.clone());
            fresh = true;
        }
        if wants_tags && tags.is_none() {
            needs_tags.push(asset.asset_id.clone());
            fresh = true;
        }
        if fresh {
            pending += 1;
        }
        entries.push(SearchEntry {
            asset_id: asset.asset_id.clone(),
            path: asset.path.clone(),
            name: asset.name.clone(),
            duration: asset.duration,
            tags,
            transcript,
            metadata_keywords: vec![format!("{:?}", asset.kind).to_lowercase()],
        });
    }
    if tx
        .send(SearchMsg::Index {
            entries,
            tagger: tagger_status.clone(),
            transcript: whisper_status.clone(),
            pending,
        })
        .is_err()
    {
        return;
    }

    // Phase 2: fresh analysis, one asset at a time, cancellable between
    // steps and inside a running child (issue 15).
    for asset in &assets {
        if cancel.is_cancelled() {
            return;
        }
        let do_transcript = needs_transcript.contains(&asset.asset_id);
        let do_tags = needs_tags.contains(&asset.asset_id);
        if !do_transcript && !do_tags {
            continue;
        }
        let mut transcript = None;
        let mut tags = None;
        let mut notes = Vec::new();
        if do_transcript {
            let request = TranscriptRequest::new(&asset.path);
            match transcribe_serialised(&transcripts, &whisper, &request, &cancel) {
                Outcome::Ready(value) => transcript = Some(value),
                other => {
                    if cancel.is_cancelled() {
                        return;
                    }
                    let line = format!(
                        "{}: transcription: {}",
                        asset.name,
                        other.reason().unwrap_or("unavailable")
                    );
                    eprintln!("editroom-app: search: {line}");
                    notes.push(line);
                }
            }
        }
        if cancel.is_cancelled() {
            return;
        }
        if do_tags {
            let request = TagRequest::new(&asset.path).duration(asset.duration);
            match tags_store.tag_with_cancel(&tagger, &request, &cancel) {
                Outcome::Ready(value) => tags = Some(value),
                other => {
                    if cancel.is_cancelled() {
                        return;
                    }
                    let line = format!(
                        "{}: tagging: {}",
                        asset.name,
                        other.reason().unwrap_or("unavailable")
                    );
                    eprintln!("editroom-app: search: {line}");
                    notes.push(line);
                }
            }
        }
        if tx
            .send(SearchMsg::Update {
                asset_id: asset.asset_id.clone(),
                transcript,
                tags,
                notes,
            })
            .is_err()
        {
            return;
        }
    }
    let _ = tx.send(SearchMsg::Finished);
}

/// Folds the worker's messages into the index state (non-blocking).
fn poll_job(backend: &mut EditorBackend) {
    let Some(job) = backend.search_job.as_ref() else {
        return;
    };
    let mut messages = Vec::new();
    let mut disconnected = false;
    loop {
        match job.rx.try_recv() {
            Ok(message) => messages.push(message),
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                disconnected = true;
                break;
            }
        }
    }
    let mut finished = false;
    if !messages.is_empty() {
        backend.search_dirty = true;
    }
    for message in messages {
        match message {
            SearchMsg::Index {
                entries,
                tagger,
                transcript,
                pending,
            } => {
                backend.search_entries = entries;
                backend.search_tagger = Some(tagger);
                backend.search_transcript = Some(transcript);
                backend.search_pending = pending;
                backend.search_total = backend.search_entries.len();
                backend.search_stale = true;
            }
            SearchMsg::Update {
                asset_id,
                transcript,
                tags,
                notes,
            } => {
                if let Some(entry) = backend
                    .search_entries
                    .iter_mut()
                    .find(|entry| entry.asset_id == asset_id)
                {
                    if transcript.is_some() {
                        entry.transcript = transcript;
                    }
                    if tags.is_some() {
                        entry.tags = tags;
                    }
                }
                backend.search_notes.extend(notes);
                backend.search_pending = backend.search_pending.saturating_sub(1);
                backend.search_stale = true;
            }
            SearchMsg::Finished => {
                backend.search_complete = true;
                backend.search_pending = 0;
                backend.search_stale = true;
                finished = true;
            }
        }
    }
    if disconnected {
        if !backend.search_complete {
            let message = "the analysis worker stopped before finishing".to_string();
            eprintln!("editroom-app: search: {message}");
            backend.search_notes.push(message);
            backend.search_complete = true;
            backend.search_pending = 0;
            backend.search_stale = true;
        }
        backend.search_job = None;
        backend.search_dirty = true;
    } else if finished {
        backend.search_job = None;
        backend.search_dirty = true;
    }
    if backend.search_stale {
        let tagger = backend.search_tagger.clone().unwrap_or_else(|| {
            ProviderStatus::unavailable("local-tagger", "finding a local tagger…")
        });
        backend.search_index = Some(SearchIndex::new(backend.search_entries.clone(), tagger));
        backend.search_stale = false;
    }
}

/// Runs the query against the current index and publishes the [`SearchView`]:
/// hits, the degradation reason, both provider status lines, progress and the
/// per-asset notes.
fn query_index(backend: &mut EditorBackend, query: &str) {
    let response = match &backend.search_index {
        Some(index) => index.query(
            query,
            &SearchOptions {
                typing: true,
                range: None,
                limit: Some(50),
            },
        ),
        None => editroom_analysis::SearchResponse {
            query: query.to_string(),
            results: Vec::new(),
            degraded: true,
            reason: Some("no search index".to_string()),
            searched_tags: false,
            searched_transcript: false,
            searched_metadata: false,
        },
    };
    let meta: std::collections::HashMap<&str, &(String, u64, String)> = backend
        .search_meta
        .iter()
        .map(|entry| (entry.0.as_str(), entry))
        .collect();
    let hits: Vec<SearchHitView> = response
        .results
        .into_iter()
        .map(|hit| {
            let snippet = hit
                .transcript_hits
                .first()
                .map(|h| h.context.clone())
                .or_else(|| hit.tag_matches.first().map(|t| t.name.clone()));
            let sources = hit
                .sources
                .into_iter()
                .map(|source| match source {
                    MatchSource::Tags => "tags",
                    MatchSource::Transcript => "transcript",
                    MatchSource::Filename => "filename",
                    MatchSource::Metadata => "metadata",
                })
                .collect();
            let (asset_view_id, display_name) = meta
                .get(hit.asset_id.as_str())
                .map(|(_, view_id, name)| (Some(*view_id), name.clone()))
                .unwrap_or_else(|| {
                    (
                        None,
                        hit.path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                    )
                });
            SearchHitView {
                asset_id: asset_view_id,
                name: display_name,
                score: hit.score,
                sources,
                snippet,
            }
        })
        .collect();
    // The provider status lines are composed here in the active language
    // from the structured `ProviderStatus` (provider name + available flag);
    // a backend `reason` string is free text and stays as returned.
    let transcript_status = match &backend.search_transcript {
        Some(status) if status.available => crate::tf!(
            i18n::t(Key::SearchTranscriptAvailable),
            status.provider.as_str()
        ),
        Some(status) => status
            .reason
            .clone()
            .unwrap_or_else(|| i18n::t(Key::SearchTranscriptUnavailable).to_string()),
        None => i18n::t(Key::SearchTranscriptUnknown).to_string(),
    };
    let transcript_available = backend
        .search_transcript
        .as_ref()
        .is_some_and(|status| status.available);
    let tagger_status = match &backend.search_tagger {
        Some(status) if status.available => crate::tf!(
            i18n::t(Key::SearchTaggerAvailable),
            status.provider.as_str()
        ),
        Some(status) => status.reason.clone().unwrap_or_else(|| {
            crate::tf!(
                i18n::t(Key::SearchTaggerUnavailable),
                status.provider.as_str()
            )
        }),
        None => i18n::t(Key::SearchTaggerNotConfigured).to_string(),
    };
    let tagger_available = backend.search_tagger.as_ref().is_some_and(|t| t.available);
    backend.search = SearchView {
        query: query.to_string(),
        hits,
        degraded: response.degraded,
        reason: response.reason,
        searched_tags: response.searched_tags,
        searched_transcript: response.searched_transcript,
        transcript_status,
        transcript_available,
        tagger_status,
        tagger_available,
        analyzing: backend.search_job.is_some(),
        analyzed: backend.search_total.saturating_sub(backend.search_pending),
        total: backend.search_total,
        notes: backend.search_notes.clone(),
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::backend::editor::cancel_test_support::{
        assert_pids_gone, blocking_cli, wait_for_pids,
    };
    use editroom_analysis::{AssetTags, Tag, Word};
    use editroom_editor::Editor;

    fn scratch_dir(name: &str) -> PathBuf {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().expect("cwd").join("target"));
        let dir = base.join("editroom-app-tests").join("search").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn asset(id: &str, name: &str, kind: MediaKind, has_audio: bool) -> SearchAsset {
        SearchAsset {
            asset_id: id.to_string(),
            name: name.to_string(),
            path: PathBuf::from(format!("/media/{name}")),
            kind,
            duration: 4.0,
            has_audio,
        }
    }

    #[test]
    fn search_provider_status_values_are_localized_from_the_structured_status() {
        let mut backend = EditorBackend::new(Editor::empty());
        backend.search_complete = true;
        backend.search_tagger = Some(ProviderStatus::available("test-tagger", "v1"));
        backend.search_transcript = Some(ProviderStatus::available("whisper-cli", "v1"));
        query_index(&mut backend, "");
        assert_eq!(
            backend.search.transcript_status,
            "whisper-cli available; transcripts from the cache and fresh transcriptions are searched"
        );
        assert_eq!(
            backend.search.tagger_status,
            "test-tagger available; content tags from the cache and fresh tagging are searched"
        );
        // Structured unavailable statuses without a reason use the
        // localized fallbacks (provider name kept).
        backend.search_tagger = Some(ProviderStatus {
            provider: "local-tagger".into(),
            available: false,
            reason: None,
            version: None,
        });
        backend.search_transcript = Some(ProviderStatus {
            provider: "whisper-cli".into(),
            available: false,
            reason: None,
            version: None,
        });
        query_index(&mut backend, "");
        assert_eq!(backend.search.tagger_status, "local-tagger unavailable");
        assert_eq!(backend.search.transcript_status, "whisper CLI unavailable");
        assert!(!backend.search.tagger_available);
        assert!(!backend.search.transcript_available);
        // Backend free-text reasons pass through as returned.
        backend.search_tagger = Some(ProviderStatus::unavailable(
            "local-tagger",
            "no local tagger backend is configured",
        ));
        query_index(&mut backend, "");
        assert_eq!(
            backend.search.tagger_status,
            "no local tagger backend is configured"
        );
        // Nothing known yet: the app-layer placeholder strings are localized.
        backend.search_tagger = None;
        backend.search_transcript = None;
        query_index(&mut backend, "");
        assert_eq!(
            backend.search.transcript_status,
            "whisper CLI status unknown"
        );
        assert_eq!(
            backend.search.tagger_status,
            "no local tagger configured yet"
        );
        backend.shutdown();
    }

    #[test]
    fn a_worker_without_providers_degrades_and_says_why() {
        // Explicit non-existent binaries/models: the result does not depend
        // on what is installed on PATH or in the user's settings file.
        let config = AnalysisConfig {
            whisper_bin: Some(PathBuf::from("/nonexistent/whisper-cli")),
            whisper_model: None,
            tagger_cmd: Some(PathBuf::from("/nonexistent/editroom-tagger")),
            cache_dir: Some(scratch_dir("degraded-cache")),
            ..AnalysisConfig::default()
        };
        let assets = vec![
            asset("a1", "coast.jpg", MediaKind::Image, false),
            asset("a2", "speech_en.wav", MediaKind::Audio, true),
            asset("a3", "silent.mp4", MediaKind::Video, false),
        ];
        let (tx, rx) = mpsc::channel();
        run_worker(config, assets, tx, CancelToken::new());
        let mut messages = rx.try_iter().collect::<Vec<_>>();
        let index = match messages.remove(0) {
            SearchMsg::Index {
                entries,
                tagger,
                transcript,
                pending,
            } => {
                assert_eq!(entries.len(), 3);
                assert_eq!(pending, 0, "nothing to run when no provider is available");
                assert!(!tagger.available);
                assert!(tagger.reason.is_some(), "the tagger says why it is off");
                assert!(!transcript.available);
                let transcript_status = transcript.reason.clone().unwrap_or_default();
                assert!(
                    transcript_status.contains("/nonexistent/whisper-cli")
                        || transcript_status.contains("whisper"),
                    "{transcript_status}"
                );
                // No cached transcript/tags exist in a fresh cache dir.
                assert!(
                    entries
                        .iter()
                        .all(|e| e.tags.is_none() && e.transcript.is_none())
                );
                entries
            }
            _ => panic!("the worker must send the index first"),
        };
        assert!(
            matches!(messages.pop(), Some(SearchMsg::Finished)),
            "the worker finishes after the index"
        );
        // The degraded index still finds assets by file name and flags why.
        let status = ProviderStatus::unavailable("local-tagger", "no tagger");
        let index = SearchIndex::new(index, status);
        let response = index.query(
            "speech",
            &SearchOptions {
                typing: true,
                range: None,
                limit: Some(10),
            },
        );
        assert!(response.degraded);
        assert_eq!(response.results.len(), 1);
        assert_eq!(
            response.results[0].path,
            PathBuf::from("/media/speech_en.wav")
        );
        assert!(response.results[0].sources.contains(&MatchSource::Filename));
    }

    #[test]
    fn worker_messages_patch_the_index_and_rebuild_it_for_tags_and_transcripts() {
        let mut backend = EditorBackend::new(Editor::empty());
        backend.search_meta = vec![
            ("a1".to_string(), 11, "coast.jpg".to_string()),
            ("a2".to_string(), 12, "speech_en.wav".to_string()),
        ];
        backend.search_total = 2;
        let (tx, rx) = mpsc::channel();
        backend.search_job = Some(SearchJob {
            rx,
            cancel: CancelToken::new(),
        });
        // Cached state first: tags for the image, transcript for the audio.
        tx.send(SearchMsg::Index {
            entries: vec![
                SearchEntry {
                    asset_id: "a1".into(),
                    path: PathBuf::from("/media/coast.jpg"),
                    name: "coast.jpg".into(),
                    duration: 0.0,
                    tags: Some(AssetTags::new(
                        vec![Tag {
                            name: "ocean".into(),
                            confidence: 0.8,
                            times: vec![0.0],
                            kind: Default::default(),
                            source: "test".into(),
                        }],
                        "test-tagger",
                        "v1",
                    )),
                    transcript: None,
                    metadata_keywords: vec!["image".into()],
                },
                SearchEntry {
                    asset_id: "a2".into(),
                    path: PathBuf::from("/media/speech_en.wav"),
                    name: "speech_en.wav".into(),
                    duration: 4.0,
                    tags: None,
                    transcript: Some(Transcript {
                        language: "en".into(),
                        provider: "whisper-cli".into(),
                        provider_version: "v1".into(),
                        words: vec![
                            Word {
                                start: 0.0,
                                end: 0.4,
                                text: "quick".into(),
                                confidence: None,
                            },
                            Word {
                                start: 0.4,
                                end: 0.8,
                                text: "brown".into(),
                                confidence: None,
                            },
                        ],
                        segments: vec![editroom_analysis::Segment {
                            start: 0.0,
                            end: 0.8,
                            text: "quick brown".into(),
                        }],
                    }),
                    metadata_keywords: vec!["audio".into()],
                },
            ],
            tagger: ProviderStatus::available("test-tagger", "v1"),
            transcript: ProviderStatus::available("whisper-cli", "v1"),
            pending: 0,
        })
        .unwrap();
        tx.send(SearchMsg::Update {
            asset_id: "a1".into(),
            transcript: None,
            tags: None,
            notes: vec!["coast.jpg: tagging: model crashed".into()],
        })
        .unwrap();
        tx.send(SearchMsg::Finished).unwrap();
        poll_job(&mut backend);
        assert!(backend.search_job.is_none());
        assert!(backend.search_complete);
        assert_eq!(backend.search_pending, 0);
        // The index was rebuilt from the entries: tags and transcripts hit.
        let tag_response = backend.search_index.as_ref().unwrap().query(
            "ocean",
            &SearchOptions {
                typing: true,
                range: None,
                limit: Some(10),
            },
        );
        assert!(!tag_response.degraded);
        assert_eq!(tag_response.results.len(), 1);
        assert!(tag_response.results[0].sources.contains(&MatchSource::Tags));
        query_index(&mut backend, "ocean");
        assert_eq!(backend.search.hits.len(), 1);
        assert_eq!(backend.search.hits[0].name, "coast.jpg");
        assert_eq!(backend.search.hits[0].sources, vec!["tags"]);
        assert_eq!(backend.search.hits[0].snippet.as_deref(), Some("ocean"));
        assert!(!backend.search.degraded);
        assert!(backend.search.tagger_available);
        assert!(backend.search.transcript_available);
        assert_eq!(backend.search.analyzed, 2);
        assert_eq!(backend.search.total, 2);
        assert!(!backend.search.analyzing);
        // The failure note is kept for the panel, never swallowed (once).
        assert_eq!(backend.search.notes.len(), 1);
        assert!(backend.search.notes[0].contains("model crashed"));
        // A transcript phrase hits the other asset with its context.
        query_index(&mut backend, "quick brown");
        assert_eq!(backend.search.hits.len(), 1);
        assert_eq!(backend.search.hits[0].name, "speech_en.wav");
        assert_eq!(backend.search.hits[0].sources, vec!["transcript"]);
        assert!(
            backend.search.hits[0]
                .snippet
                .as_deref()
                .is_some_and(|s| s.contains("quick")),
            "{:?}",
            backend.search.hits[0].snippet
        );
        backend.shutdown();
    }

    #[test]
    fn the_config_digest_tracks_only_the_analysis_settings() {
        let base = AnalysisConfig::default();
        let digest = config_digest(&base);
        assert_eq!(digest, config_digest(&base.clone()));
        let mut other = base.clone();
        other.tagger_cmd = Some(PathBuf::from("/opt/tagger"));
        assert_ne!(
            digest,
            config_digest(&other),
            "a tagger path change rebuilds"
        );
        let mut lang = base.clone();
        lang.whisper_language = Some("zh".into());
        assert_ne!(digest, config_digest(&lang), "a language change rebuilds");
        let mut off = base.clone();
        off.tagger_enabled = false;
        assert_ne!(digest, config_digest(&off), "a provider switch rebuilds");
        // Any analysis value the config carries changes the digest (so does
        // the timeout); the digest is computed from `AnalysisConfig` alone,
        // which is why app.*/mcp.*/magic.* changes never rebuild the index.
        let mut timeout = base.clone();
        timeout.whisper_timeout = std::time::Duration::from_secs(10);
        assert_ne!(digest, config_digest(&timeout));
        let mut cache = base.clone();
        cache.cache_dir = Some(PathBuf::from("/tmp/other-cache"));
        assert_ne!(digest, config_digest(&cache));
    }

    #[test]
    fn progress_starts_at_zero_until_the_worker_reports_the_index() {
        let mut backend = EditorBackend::new(Editor::empty());
        let (tx, rx) = mpsc::channel();
        backend.search_job = Some(SearchJob {
            rx,
            cancel: CancelToken::new(),
        });
        backend.search_total = 3;
        backend.search_pending = 3; // what start_build sets before `Index`
        let entry = |id: &str| SearchEntry {
            asset_id: id.into(),
            path: PathBuf::from(format!("/media/{id}")),
            name: id.into(),
            duration: 0.0,
            tags: None,
            transcript: None,
            metadata_keywords: Vec::new(),
        };
        tx.send(SearchMsg::Index {
            entries: vec![entry("a"), entry("b"), entry("c")],
            tagger: ProviderStatus::unavailable("local-tagger", "no tagger"),
            transcript: ProviderStatus::unavailable("whisper-cli", "no whisper"),
            pending: 1,
        })
        .unwrap();
        poll_job(&mut backend);
        query_index(&mut backend, "x");
        // Two assets needed no fresh run (cached/not applicable): after the
        // Index message they already count as analysed, the pending one not.
        assert_eq!((backend.search.analyzed, backend.search.total), (2, 3));
        assert!(backend.search.analyzing);
        tx.send(SearchMsg::Update {
            asset_id: "a".into(),
            transcript: None,
            tags: None,
            notes: Vec::new(),
        })
        .unwrap();
        tx.send(SearchMsg::Finished).unwrap();
        poll_job(&mut backend);
        query_index(&mut backend, "x");
        assert_eq!((backend.search.analyzed, backend.search.total), (3, 3));
        assert!(!backend.search.analyzing);
        // Before any Index message the published view says 0 of N (checked
        // through the same computation query_index uses).
        let mut fresh = EditorBackend::new(Editor::empty());
        fresh.search_total = 3;
        fresh.search_pending = 3;
        fresh.search_index = Some(SearchIndex::new(
            Vec::new(),
            ProviderStatus::unavailable("local-tagger", "finding a local tagger…"),
        ));
        query_index(&mut fresh, "x");
        assert_eq!((fresh.search.analyzed, fresh.search.total), (0, 3));
        assert!(!fresh.search.analyzing, "no job is running in this check");
        backend.shutdown();
        fresh.shutdown();
    }

    #[test]
    fn a_worker_that_dies_before_finishing_is_reported_not_silent() {
        let mut backend = EditorBackend::new(Editor::empty());
        backend.search_total = 1;
        backend.search_complete = false;
        let (tx, rx) = mpsc::channel::<SearchMsg>();
        backend.search_job = Some(SearchJob {
            rx,
            cancel: CancelToken::new(),
        });
        drop(tx);
        poll_job(&mut backend);
        assert!(backend.search_job.is_none());
        assert!(backend.search_complete);
        assert!(
            backend
                .search_notes
                .iter()
                .any(|note| note.contains("stopped before finishing")),
            "{:?}",
            backend.search_notes
        );
    }
    #[test]
    fn transcribe_serialised_runs_one_provider_call_for_concurrent_workers() {
        use editroom_analysis::{Provider, TranscriptRequest, TranscriptStore, Word};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Barrier, Mutex, mpsc};

        struct SlowProvider {
            calls: AtomicUsize,
            entered: Mutex<mpsc::Sender<()>>,
            release: Mutex<mpsc::Receiver<()>>,
            version: String,
        }
        impl Provider for SlowProvider {
            fn name(&self) -> &str {
                "slow-whisper"
            }
            fn version(&self) -> &str {
                &self.version
            }
            fn status(&self) -> ProviderStatus {
                ProviderStatus::available(self.name(), self.version.clone())
            }
            fn transcribe(
                &self,
                _request: &TranscriptRequest,
            ) -> editroom_analysis::Result<Transcript> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                let _ = self.entered.lock().unwrap().send(());
                let _ = self.release.lock().unwrap().recv();
                Ok(Transcript {
                    language: "en".into(),
                    provider: self.name().into(),
                    provider_version: self.version.clone(),
                    words: vec![Word {
                        start: 0.0,
                        end: 0.4,
                        text: "hi".into(),
                        confidence: None,
                    }],
                    segments: Vec::new(),
                })
            }
        }

        let dir = scratch_dir("single-flight");
        let media = dir.join("voice.wav");
        std::fs::write(&media, b"x").expect("media");
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let provider = Arc::new(SlowProvider {
            calls: AtomicUsize::new(0),
            entered: Mutex::new(entered_tx),
            release: Mutex::new(release_rx),
            version: "v1".into(),
        });
        let store = TranscriptStore::new(dir.join("cache"));
        let request = TranscriptRequest::new(&media);
        let barrier = Arc::new(Barrier::new(2));
        let mut handles = Vec::new();
        for _ in 0..2 {
            let provider = Arc::clone(&provider);
            let store = store.clone();
            let request = request.clone();
            let barrier = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                transcribe_serialised(&store, provider.as_ref(), &request, &CancelToken::new())
            }));
        }
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the first worker entered the provider");
        release_tx.send(()).expect("release the provider");
        let outcomes: Vec<Outcome<Transcript>> = handles
            .into_iter()
            .map(|handle| handle.join().expect("worker thread"))
            .collect();
        assert_eq!(
            provider.calls.load(Ordering::SeqCst),
            1,
            "the second worker waits and reads the transcript the first cached"
        );
        for outcome in outcomes {
            match outcome {
                Outcome::Ready(transcript) => assert_eq!(transcript.words.len(), 1),
                other => panic!("expected a ready transcript, got {other:?}"),
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn cancelling_a_running_search_kills_the_whisper_child_and_ends_the_worker() {
        use editroom_analysis::CliFlavor;
        use std::time::{Duration, Instant};
        let dir = scratch_dir("cancel-whisper");
        let media = dir.join("voice.wav");
        std::fs::write(&media, b"fake wav").expect("media");
        let model = dir.join("model.bin");
        std::fs::write(&model, b"model").expect("model");
        let pid_file = dir.join("pids");
        let script = blocking_cli(&dir, "slow-whisper", &pid_file);
        let config = AnalysisConfig {
            whisper_bin: Some(script.clone()),
            whisper_model: Some(model),
            whisper_flavor: Some(CliFlavor::WhisperCpp),
            whisper_language: Some("en".into()),
            whisper_timeout: std::time::Duration::from_secs(300),
            cache_dir: Some(dir.join("cache")),
            tagger_enabled: false,
            ..AnalysisConfig::default()
        };
        let assets = vec![SearchAsset {
            asset_id: "a1".into(),
            name: "voice.wav".into(),
            path: media.clone(),
            kind: MediaKind::Audio,
            duration: 2.0,
            has_audio: true,
        }];
        let (tx, rx) = mpsc::channel();
        let cancel = CancelToken::new();
        let worker_cancel = cancel.clone();
        let (done_tx, done_rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run_worker(config, assets, tx, worker_cancel);
            let _ = done_tx.send(());
        });
        // The cached-state Index message arrives before the provider runs.
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(SearchMsg::Index { pending, .. }) => assert_eq!(pending, 1),
            _ => panic!("the worker sends its Index message first"),
        }
        // Wait for the fake CLI to write its own and its grandchild's PID.
        let pids = wait_for_pids(&pid_file);
        let cancelled_at = Instant::now();
        cancel.cancel();
        done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the worker returns within seconds of the cancel (not at the 300 s timeout)");
        assert!(
            cancelled_at.elapsed() < Duration::from_secs(5),
            "the cancelled search returned in {:?}",
            cancelled_at.elapsed()
        );
        worker.join().expect("worker thread");
        // Both the script and its `sleep` grandchild are gone (no zombie:
        // the killed child is reaped by the wait loop).
        assert_pids_gone(&pids);
        // A cancelled asset publishes no failure note.
        let mut notes_seen = 0usize;
        while let Ok(message) = rx.try_recv() {
            if let SearchMsg::Update { notes, .. } = message {
                notes_seen += notes.len();
            }
        }
        assert_eq!(
            notes_seen, 0,
            "the cancelled asset must not be reported as a failure"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn dropping_the_search_job_cancels_its_token() {
        let (_tx, rx) = mpsc::channel::<SearchMsg>();
        let cancel = CancelToken::new();
        let job = SearchJob {
            rx,
            cancel: cancel.clone(),
        };
        assert!(!cancel.is_cancelled());
        drop(job);
        assert!(cancel.is_cancelled(), "dropping the job fires the token");
    }

    #[cfg(unix)]
    #[test]
    fn backend_shutdown_cancels_a_running_search_worker_and_kills_its_child() {
        use editroom_analysis::CliFlavor;
        use std::time::{Duration, Instant};
        let dir = scratch_dir("cancel-search-shutdown");
        let media = dir.join("voice.wav");
        std::fs::write(&media, b"fake wav").expect("media");
        let model = dir.join("model.bin");
        std::fs::write(&model, b"model").expect("model");
        let pid_file = dir.join("pids");
        let script = blocking_cli(&dir, "slow-whisper", &pid_file);
        let config = AnalysisConfig {
            whisper_bin: Some(script),
            whisper_model: Some(model),
            whisper_flavor: Some(CliFlavor::WhisperCpp),
            whisper_language: Some("en".into()),
            whisper_timeout: std::time::Duration::from_secs(300),
            cache_dir: Some(dir.join("cache")),
            tagger_enabled: false,
            ..AnalysisConfig::default()
        };
        let assets = vec![SearchAsset {
            asset_id: "a1".into(),
            name: "voice.wav".into(),
            path: media.clone(),
            kind: MediaKind::Audio,
            duration: 2.0,
            has_audio: true,
        }];
        let (tx, rx) = mpsc::channel();
        let cancel = CancelToken::new();
        let worker_cancel = cancel.clone();
        let (done_tx, done_rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run_worker(config, assets, tx, worker_cancel);
            let _ = done_tx.send(());
        });
        let mut backend = EditorBackend::new(Editor::empty());
        backend.search_job = Some(SearchJob { rx, cancel });
        assert!(backend.search_job.is_some(), "the search worker is running");
        let pids = wait_for_pids(&pid_file);
        let started = Instant::now();
        backend.shutdown();
        assert!(backend.search_job.is_none());
        done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("shutdown stops the search worker within seconds (not at the 300 s timeout)");
        assert!(started.elapsed() < Duration::from_secs(5));
        worker.join().expect("worker thread");
        assert_pids_gone(&pids);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_search_worker_cancelled_before_it_starts_sends_nothing() {
        let config = AnalysisConfig::default();
        let (tx, rx) = mpsc::channel();
        let cancel = CancelToken::new();
        cancel.cancel();
        run_worker(
            config,
            vec![asset("a1", "voice.wav", MediaKind::Audio, true)],
            tx,
            cancel,
        );
        assert!(
            rx.try_iter().next().is_none(),
            "a worker cancelled before it starts returns before probing the provider \
             and sends no Index message"
        );
    }
}

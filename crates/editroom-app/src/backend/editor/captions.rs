//! Captions in the editor backend: the transcript words for the captioned
//! clips, the laid-out caption blocks, and the structured status the
//! timeline/inspector show.
//!
//! The project crate owns the model (`CaptionTrack`, `CaptionStyle`,
//! `CaptionBlock`, `CaptionLayout::blocks`); this module supplies what the
//! layout needs — each captioned asset's transcript words — and keeps the
//! preview/export overlays in step with it.
//!
//! Reuse: transcripts come from the same `editroom-analysis` pieces the
//! Search panel uses (`AnalysisConfig::load` for the hot-reloaded
//! `analysis.*` settings, `WhisperCli` for the whisper-compatible CLI and
//! `TranscriptStore` for the on-disk cache keyed by the asset fingerprint +
//! provider version). A cached transcript is read straight from disk and a
//! fresh transcription only runs (on a worker thread, one asset at a time,
//! cancellable between assets) when the provider is available and the cache
//! misses. With no provider the status says why (`Unavailable`) and the
//! blocks stay empty; offline assets are skipped; a provider failure is
//! recorded in `notes` and shown as `Error` when no captions could be laid
//! out.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use editroom_analysis::provider::ProviderStatus;
use editroom_analysis::{AnalysisConfig, CancelToken, Outcome, TranscriptRequest, TranscriptStore};
use editroom_project::captions::{CaptionLayout, TranscriptWord};
use editroom_project::{AssetId, CaptionBlock, Project};
use editroom_render::CaptionOverlay;

use super::EditorBackend;
use crate::view_model::{CaptionBlockView, CaptionStatusView, CaptionWordView, CaptionsView};

/// Cheap project captioned-asset signature: each captioned asset's id, url
/// and has_audio flag (no file stat).
type RawAssetList = Vec<(AssetId, String, bool)>;

/// One captioned clip's asset with an existing file on disk.
#[derive(Clone, Debug)]
struct CaptionAsset {
    asset_id: AssetId,
    name: String,
    path: PathBuf,
}

/// What the worker's key is built from: the captioned assets (id + path) and
/// the analysis configuration digest. Unrelated project edits (style,
/// trimming, moving clips) keep the key, so they never restart the
/// transcription; adding/removing captions or changing the whisper settings
/// does.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CaptionKey {
    assets: Vec<(AssetId, String)>,
    config_digest: u64,
}

/// What the background caption worker sends to the UI thread.
enum CaptionMsg {
    /// Provider status plus every transcript the cache already held (sent
    /// once before any whisper run); `pending` is how many assets still need
    /// a fresh transcription.
    Index {
        words: Vec<(AssetId, Vec<TranscriptWord>)>,
        status: ProviderStatus,
        pending: usize,
    },
    /// One fresh transcription result (`words`) or failure (`failure`).
    Update {
        asset_id: AssetId,
        words: Option<Vec<TranscriptWord>>,
        failure: Option<String>,
    },
    /// Every asset was attempted.
    Finished,
}

/// The background caption worker in flight. Dropping it asks the worker to
/// stop: the token is checked between assets and inside the blocking
/// whisper call, so a running whisper child is killed within milliseconds
/// (issue 15).
pub(super) struct CaptionJob {
    rx: Receiver<CaptionMsg>,
    cancel: CancelToken,
}

impl Drop for CaptionJob {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// All caption state the backend keeps between refreshes.
#[derive(Default)]
pub(super) struct CaptionState {
    key: Option<CaptionKey>,
    job: Option<CaptionJob>,
    /// The whisper provider's structured status (from the worker's `Index`).
    provider: Option<ProviderStatus>,
    /// Each asset's transcript words (cache hits and fresh transcriptions).
    transcripts: HashMap<AssetId, Vec<TranscriptWord>>,
    /// Assets of the current build still waiting for a fresh transcript.
    pending: usize,
    /// Captioned assets of the current build.
    total: usize,
    /// Fresh-transcription failures (one line per asset).
    failures: Vec<String>,
    /// Offline/no-audio asset notes from the last asset scan (replaced on
    /// each scan).
    asset_notes: Vec<String>,
    /// Asset-scan notes plus worker failures, shown to the UI as notes.
    notes: Vec<String>,
    /// Whether an asset was skipped because its file is missing: while true
    /// every refresh re-runs the asset scan so a file that appears (mounted
    /// volume, restored media) is picked up without a project edit.
    offline_watch: bool,
    /// The laid-out blocks copied from `blocks_key`.
    blocks: Vec<CaptionBlock>,
    /// `(project revision, transcripts generation)` the blocks were laid
    /// out for.
    blocks_key: Option<(u64, u64)>,
    /// Bumped whenever `transcripts` changes (cache index or one update).
    transcripts_generation: u64,
    /// The published structured status.
    status: CaptionStatusView,
    /// Cheap signature of the project's captioned assets (id, url,
    /// has_audio) and the analysis config digest: when unchanged (and no
    /// offline asset is being watched) the asset file-stat scan is skipped.
    raw_key: Option<(RawAssetList, u64)>,
    /// The current caption overlay and its fingerprint (the preview worker's
    /// cache key), rebuilt only when the revision or transcripts move.
    overlay: Option<CaptionOverlay>,
    overlay_key: u64,
    overlay_marker: Option<(u64, u64)>,
}

/// The captioned clips' assets that exist on disk, each asset once in
/// captioned-clip order, plus notes for the assets skipped as offline.
fn caption_assets(project: &Project) -> (Vec<CaptionAsset>, Vec<String>, bool) {
    let mut seen: HashSet<AssetId> = HashSet::new();
    let mut assets = Vec::new();
    let mut notes = Vec::new();
    let mut offline_watch = false;
    for clip in project.captioned_clips() {
        let Some(asset_id) = clip.asset_id else {
            continue;
        };
        if !seen.insert(asset_id) {
            continue;
        }
        let Some(asset) = project.asset(asset_id) else {
            continue;
        };
        if !asset.has_audio {
            notes.push(format!(
                "{}: has no audio to transcribe; captions skipped",
                asset.name
            ));
            continue;
        }
        let path = PathBuf::from(asset.url());
        if !path.is_file() {
            offline_watch = true;
            notes.push(format!(
                "{}: media file is offline; its captions are skipped",
                asset.name
            ));
            continue;
        }
        assets.push(CaptionAsset {
            asset_id,
            name: asset.name.clone(),
            path,
        });
    }
    (assets, notes, offline_watch)
}

/// The captioned clips' assets as a cheap `(id, url)` signature (no file
/// stat): when this and the config digest are unchanged the on-disk asset
/// scan/filter can be skipped.
fn raw_caption_assets(project: &Project) -> RawAssetList {
    let mut seen: HashSet<AssetId> = HashSet::new();
    let mut out = Vec::new();
    for clip in project.captioned_clips() {
        let Some(asset_id) = clip.asset_id else {
            continue;
        };
        if !seen.insert(asset_id) {
            continue;
        }
        let Some(asset) = project.asset(asset_id) else {
            continue;
        };
        out.push((asset_id, asset.url().to_owned(), asset.has_audio));
    }
    out
}

fn caption_key(assets: &[CaptionAsset], config: &AnalysisConfig) -> CaptionKey {
    CaptionKey {
        assets: assets
            .iter()
            .map(|asset| (asset.asset_id, asset.path.to_string_lossy().into_owned()))
            .collect(),
        config_digest: super::search::config_digest(config),
    }
}

fn words_of(transcript: &editroom_analysis::Transcript) -> Vec<TranscriptWord> {
    transcript
        .words
        .iter()
        .map(|word| TranscriptWord {
            start: word.start,
            end: word.end,
            text: word.text.clone(),
        })
        .collect()
}

/// The worker: probes the whisper provider (may run `<program> --help`),
/// reads cached transcripts, then transcribes only the cache misses, one
/// asset at a time, cancellable between assets.
fn run_worker(
    config: AnalysisConfig,
    assets: Vec<CaptionAsset>,
    tx: mpsc::Sender<CaptionMsg>,
    cancel: CancelToken,
) {
    // A worker cancelled before it started (job dropped right after spawn)
    // must not run the provider `<program> --help` probes.
    if cancel.is_cancelled() {
        return;
    }
    let provider = config.whisper_cli();
    let status = editroom_analysis::Provider::status(&provider);
    let cache_dir = config
        .cache_dir
        .clone()
        .unwrap_or_else(editroom_analysis::default_cache_dir);
    let store = TranscriptStore::new(&cache_dir);

    let mut words: Vec<(AssetId, Vec<TranscriptWord>)> = Vec::new();
    let mut pending: Vec<CaptionAsset> = Vec::new();
    if status.available {
        for asset in &assets {
            let request = TranscriptRequest::new(&asset.path);
            match store.cached(&provider, &request) {
                Some(transcript) => words.push((asset.asset_id, words_of(&transcript))),
                None => pending.push(asset.clone()),
            }
        }
    }
    let pending_count = pending.len();
    if tx
        .send(CaptionMsg::Index {
            words,
            status: status.clone(),
            pending: pending_count,
        })
        .is_err()
    {
        return;
    }
    if !status.available {
        let _ = tx.send(CaptionMsg::Finished);
        return;
    }

    for asset in pending {
        if cancel.is_cancelled() {
            return;
        }
        let request = TranscriptRequest::new(&asset.path);
        match super::search::transcribe_serialised(&store, &provider, &request, &cancel) {
            Outcome::Ready(transcript) => {
                if tx
                    .send(CaptionMsg::Update {
                        asset_id: asset.asset_id,
                        words: Some(words_of(&transcript)),
                        failure: None,
                    })
                    .is_err()
                {
                    return;
                }
            }
            other => {
                if cancel.is_cancelled() {
                    return;
                }
                let reason = other.reason().unwrap_or("unavailable").to_owned();
                let line = format!("{}: transcription: {reason}", asset.name);
                eprintln!("editroom-app: captions: {line}");
                if tx
                    .send(CaptionMsg::Update {
                        asset_id: asset.asset_id,
                        words: None,
                        failure: Some(line),
                    })
                    .is_err()
                {
                    return;
                }
            }
        }
    }
    let _ = tx.send(CaptionMsg::Finished);
}

/// Refreshes the caption state for the current project revision: restarts
/// the worker when the captioned assets or analysis settings changed, polls
/// the worker's messages, re-lays the caption blocks when the document or
/// transcripts moved, and publishes the structured status. Never blocks the
/// UI thread.
pub(super) fn refresh_captions(backend: &mut EditorBackend, revision: u64) {
    let has_captions = backend
        .editor
        .as_ref()
        .is_some_and(|editor| editor.project().captions.is_some());
    if !has_captions {
        if backend.captions.key.is_some() || backend.captions.job.is_some() {
            // Dropping the job cancels its worker between assets.
            backend.captions = CaptionState::default();
        }
        return;
    }
    let config = AnalysisConfig::load();
    refresh_captions_with_config(backend, revision, config);
}

/// [`refresh_captions`] with an explicit configuration (tests).
pub(super) fn refresh_captions_with_config(
    backend: &mut EditorBackend,
    revision: u64,
    config: AnalysisConfig,
) {
    let raw_list = match backend.editor.as_ref() {
        Some(editor) if editor.project().captions.is_some() => raw_caption_assets(editor.project()),
        _ => {
            // Dropping the job cancels any running worker between assets.
            if backend.captions.key.is_some() || backend.captions.job.is_some() {
                backend.captions = CaptionState::default();
            }
            return;
        }
    };
    let digest = super::search::config_digest(&config);
    let raw_key = (raw_list, digest);
    // Re-scan when the cheap signature moved, and while an offline asset is
    // being watched so a file that appears (mounted volume, restored media)
    // is picked up without a project edit.
    if backend.captions.raw_key.as_ref() != Some(&raw_key) || backend.captions.offline_watch {
        let (assets, filtered_notes, offline_watch) = match backend.editor.as_ref() {
            Some(editor) => caption_assets(editor.project()),
            None => (Vec::new(), Vec::new(), false),
        };
        let key = caption_key(&assets, &config);
        if backend.captions.key.as_ref() != Some(&key) {
            let generation = backend.captions.transcripts_generation.wrapping_add(1);
            let mut state = CaptionState {
                key: Some(key),
                raw_key: Some(raw_key),
                total: assets.len(),
                pending: assets.len(),
                transcripts_generation: generation,
                offline_watch,
                asset_notes: filtered_notes.clone(),
                notes: filtered_notes,
                ..CaptionState::default()
            };
            if !assets.is_empty() {
                let (tx, rx) = mpsc::channel();
                let cancel = CancelToken::new();
                let worker_cancel = cancel.clone();
                let spawned = std::thread::Builder::new()
                    .name("editroom-captions".into())
                    .spawn(move || run_worker(config, assets, tx, worker_cancel));
                match spawned {
                    Ok(_handle) => state.job = Some(CaptionJob { rx, cancel }),
                    Err(error) => {
                        let message = format!("cannot start the caption worker: {error}");
                        eprintln!("editroom-app: captions: {message}");
                        state.notes.push(message);
                        state.pending = 0;
                    }
                }
            }
            backend.captions = state;
        } else {
            // The filtered asset set (and so the job) is unchanged: only the
            // notes/signature moved (an offline asset is still missing, or a
            // no-audio note changed). Replace the asset notes, keeping the
            // worker's own error notes.
            backend.captions.raw_key = Some(raw_key);
            backend.captions.offline_watch = offline_watch;
            replace_asset_notes(&mut backend.captions, filtered_notes);
        }
    }
    poll_job(backend);
    recompute_blocks(backend, revision);
    refresh_overlay(backend, revision);
    backend.captions.status = compute_status(&backend.captions);
}

/// Replaces the asset-scan notes (offline / no-audio) while keeping the
/// worker's own error notes.
fn replace_asset_notes(state: &mut CaptionState, new_notes: Vec<String>) {
    let worker_notes: Vec<String> = state
        .notes
        .iter()
        .filter(|note| !state.asset_notes.contains(note))
        .cloned()
        .collect();
    state.asset_notes = new_notes;
    state.notes = state.asset_notes.clone();
    for note in worker_notes {
        if !state.notes.contains(&note) {
            state.notes.push(note);
        }
    }
}

/// Folds the worker's messages into the caption state (non-blocking).
fn poll_job(backend: &mut EditorBackend) {
    let mut messages = Vec::new();
    let mut disconnected = false;
    if let Some(job) = backend.captions.job.as_ref() {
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
    }
    let state = &mut backend.captions;
    let mut finished = false;
    for message in messages {
        match message {
            CaptionMsg::Index {
                words,
                status,
                pending,
            } => {
                state.provider = Some(status);
                if !words.is_empty() {
                    for (asset_id, list) in words {
                        state.transcripts.insert(asset_id, list);
                    }
                    state.transcripts_generation = state.transcripts_generation.wrapping_add(1);
                }
                state.pending = pending;
            }
            CaptionMsg::Update {
                asset_id,
                words,
                failure,
            } => {
                match words {
                    Some(list) => {
                        state.transcripts.insert(asset_id, list);
                        state.transcripts_generation = state.transcripts_generation.wrapping_add(1);
                    }
                    None => {
                        if let Some(failure) = failure {
                            if !state.notes.contains(&failure) {
                                state.notes.push(failure.clone());
                            }
                            state.failures.push(failure);
                        }
                    }
                }
                state.pending = state.pending.saturating_sub(1);
            }
            CaptionMsg::Finished => {
                finished = true;
                state.pending = 0;
            }
        }
    }
    if disconnected || finished {
        if disconnected && !finished && state.pending > 0 {
            let message = "the caption worker stopped before finishing".to_string();
            eprintln!("editroom-app: captions: {message}");
            state.notes.push(message);
            state.pending = 0;
        }
        state.job = None;
    }
}

/// Re-lays out the caption blocks when the document revision or the loaded
/// transcripts moved since the last layout.
fn recompute_blocks(backend: &mut EditorBackend, revision: u64) {
    let key_now = (revision, backend.captions.transcripts_generation);
    if backend.captions.blocks_key == Some(key_now) {
        return;
    }
    let blocks = match backend.editor.as_ref() {
        Some(editor) => {
            let transcripts = &backend.captions.transcripts;
            CaptionLayout::blocks(editor.project(), &|id| transcripts.get(&id).cloned())
        }
        None => Vec::new(),
    };
    backend.captions.blocks = blocks;
    backend.captions.blocks_key = Some(key_now);
}

/// Rebuilds the cached overlay and its fingerprint when the document
/// revision or the transcripts changed (the preview worker's cache key and
/// requests reuse them instead of cloning/hashing every frame).
fn refresh_overlay(backend: &mut EditorBackend, revision: u64) {
    let marker = (revision, backend.captions.transcripts_generation);
    if backend.captions.overlay_marker == Some(marker) {
        return;
    }
    let overlay = match backend.editor.as_ref() {
        Some(editor) => {
            editroom_render::caption_overlay(editor.project(), backend.captions.blocks.clone())
        }
        None => None,
    };
    backend.captions.overlay_key = overlay_fingerprint(&overlay);
    backend.captions.overlay = overlay;
    backend.captions.overlay_marker = Some(marker);
}

/// The structured status from the state and its laid-out blocks.
fn compute_status(state: &CaptionState) -> CaptionStatusView {
    if state.total == 0 {
        return CaptionStatusView::NoSpeech;
    }
    match &state.provider {
        None => {
            if state.job.is_some() {
                CaptionStatusView::Listening {
                    done: 0,
                    total: state.total,
                }
            } else if let Some(note) = state.notes.last() {
                CaptionStatusView::Error {
                    reason: note.clone(),
                }
            } else {
                CaptionStatusView::Listening {
                    done: 0,
                    total: state.total,
                }
            }
        }
        Some(status) if !status.available => CaptionStatusView::Unavailable {
            reason: status
                .reason
                .clone()
                .unwrap_or_else(|| "provider unavailable".to_owned()),
        },
        Some(_) => {
            if state.pending > 0 {
                CaptionStatusView::Listening {
                    done: state.total.saturating_sub(state.pending),
                    total: state.total,
                }
            } else if !state.blocks.is_empty() {
                CaptionStatusView::Ready
            } else if let Some(failure) = state.failures.first() {
                CaptionStatusView::Error {
                    reason: failure.clone(),
                }
            } else {
                CaptionStatusView::NoSpeech
            }
        }
    }
}

/// The caption track as the views draw it.
pub(super) fn captions_view(backend: &EditorBackend) -> CaptionsView {
    let Some(editor) = backend.editor.as_ref() else {
        return CaptionsView::default();
    };
    let project = editor.project();
    let Some(track) = &project.captions else {
        return CaptionsView::default();
    };
    let state = &backend.captions;
    let blocks = state
        .blocks
        .iter()
        .map(|block| CaptionBlockView {
            id: block.id(),
            clip_id: backend.ids.view_by_clip.get(&block.clip_id).copied(),
            start: block.start,
            end: block.end,
            text: block.text(),
            words: block
                .words
                .iter()
                .map(|word| CaptionWordView {
                    start: word.start,
                    end: word.end,
                    text: word.text.clone(),
                })
                .collect(),
        })
        .collect();
    CaptionsView {
        present: true,
        hidden: track.hidden,
        style: track.style.clone(),
        blocks,
        status: state.status.clone(),
        notes: state.notes.clone(),
    }
}

/// Whether a caption transcription worker is still running for the current
/// build (the E2E script waits for it to finish).
pub(super) fn job_running(backend: &EditorBackend) -> bool {
    backend.captions.job.is_some()
}

/// The cached caption overlay for the preview: the project's style and the
/// laid-out blocks, `None` when there is no track, it is hidden, or there
/// are no blocks. Cloned on demand (a new preview request).
pub(super) fn overlay(backend: &EditorBackend) -> Option<CaptionOverlay> {
    backend.captions.overlay.clone()
}

/// The cached fingerprint of the overlay (cheap: rebuilt only when the
/// revision or transcripts change).
pub(super) fn overlay_key(backend: &EditorBackend) -> u64 {
    backend.captions.overlay_key
}

/// A fingerprint of the overlay (style + visibility as captured by its
/// presence + every block's times and words): the preview worker's cache
/// key includes it, so a block appearing from an async transcription (which
/// does not move the project revision) rebuilds the cached render.
fn overlay_fingerprint(overlay: &Option<CaptionOverlay>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    match overlay {
        None => 0u8.hash(&mut hasher),
        Some(overlay) => {
            1u8.hash(&mut hasher);
            let style = &overlay.style;
            style.size.to_bits().hash(&mut hasher);
            style.y.to_bits().hash(&mut hasher);
            style.highlight.hash(&mut hasher);
            for color in [style.text_color, style.highlight_color, style.outline_color] {
                for channel in [color.r, color.g, color.b, color.a] {
                    channel.to_bits().hash(&mut hasher);
                }
            }
            style.outline.hash(&mut hasher);
            style.font_name.hash(&mut hasher);
            style.is_bold().hash(&mut hasher);
            style.tracking.map(f64::to_bits).hash(&mut hasher);
            style
                .shadow
                .as_ref()
                .map(|shadow| {
                    (
                        shadow.on,
                        shadow.opacity.to_bits(),
                        shadow.blur.to_bits(),
                        shadow.distance.to_bits(),
                        shadow.angle.map(f64::to_bits),
                        shadow.color.r.to_bits(),
                        shadow.color.g.to_bits(),
                        shadow.color.b.to_bits(),
                        shadow.color.a.to_bits(),
                    )
                })
                .hash(&mut hasher);
            let align = match style.alignment() {
                editroom_project::captions::CaptionAlign::Left => 0u8,
                editroom_project::captions::CaptionAlign::Center => 1,
                editroom_project::captions::CaptionAlign::Right => 2,
            };
            align.hash(&mut hasher);
            style.x.map(f64::to_bits).hash(&mut hasher);
            style.reveals().hash(&mut hasher);
            overlay.blocks.len().hash(&mut hasher);
            for block in &overlay.blocks {
                block.start.to_bits().hash(&mut hasher);
                block.end.to_bits().hash(&mut hasher);
                block.words.len().hash(&mut hasher);
                for word in &block.words {
                    word.start.to_bits().hash(&mut hasher);
                    word.end.to_bits().hash(&mut hasher);
                    word.text.hash(&mut hasher);
                }
            }
        }
    }
    hasher.finish()
}

/// The blocks for export, re-laid out for the document's current revision
/// first (an edit made since the last refresh — e.g. a caption text change
/// right before Export — must reach the export). Hidden tracks still have
/// blocks for the timeline; `caption_overlay` applies the hidden flag.
pub(super) fn blocks_for_export(backend: &mut EditorBackend) -> Vec<CaptionBlock> {
    if let Some(revision) = backend.editor.as_ref().map(|editor| editor.revision()) {
        recompute_blocks(backend, revision);
    }
    backend.captions.blocks.clone()
}

/// The laid-out block with `block_id` for the open project (recomputing the
/// layout when the document moved since the last refresh).
pub(super) fn block_by_id(backend: &mut EditorBackend, block_id: &str) -> Option<CaptionBlock> {
    let revision = backend.editor.as_ref()?.revision();
    recompute_blocks(backend, revision);
    backend
        .captions
        .blocks
        .iter()
        .find(|block| block.id() == block_id)
        .cloned()
}

/// One caption block view by id, from the published view.
pub(super) fn caption_block_view(
    backend: &EditorBackend,
    block_id: &str,
) -> Option<CaptionBlockView> {
    captions_view(backend)
        .blocks
        .into_iter()
        .find(|block| block.id == block_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::backend::editor::cancel_test_support::{
        assert_pids_gone, blocking_cli, wait_for_pids,
    };
    use editroom_analysis::Provider as _;
    use editroom_project::captions::{CaptionStyle, CaptionTrack};
    use editroom_project::{Clip, ClipKind, MediaAsset, MediaKind};

    fn project_with_captioned_audio(path: &std::path::Path) -> Project {
        let mut project = Project::new(1920, 1080, 30.0);
        let asset_id = editroom_project::Marker::new(0.0, "").id;
        project.assets.push(MediaAsset {
            id: asset_id,
            path: path.display().to_string(),
            relative_path: None,
            playable_path: None,
            name: "voice.wav".into(),
            kind: MediaKind::Audio,
            duration: 4.0,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        });
        let track = project.audio_tracks[0].id;
        project.clips.push(Clip {
            id: editroom_project::Marker::new(0.0, "").id,
            track_id: track,
            kind: ClipKind::Audio,
            asset_id: Some(asset_id),
            start: 0.0,
            duration: 4.0,
            captioned: Some(true),
            ..Clip::default()
        });
        project.captions = Some(CaptionTrack::default());
        project
    }

    fn asset(id: &str, path: PathBuf) -> CaptionAsset {
        CaptionAsset {
            asset_id: editroom_project::Marker::new(0.0, "").id,
            name: id.to_string(),
            path,
        }
    }

    #[test]
    fn caption_assets_skip_offline_files_and_keep_one_entry_per_asset() {
        let project = project_with_captioned_audio(std::path::Path::new("/nonexistent/a.wav"));
        let (assets, notes, offline_watch) = caption_assets(&project);
        assert!(assets.is_empty());
        assert!(offline_watch, "a missing file is watched for recovery");
        assert_eq!(notes.len(), 1);
        assert!(notes[0].contains("offline"), "{:?}", notes);

        // An existing file is used; two clips of the same asset yield one asset.
        let dir =
            std::env::temp_dir().join(format!("editroom-caption-assets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let file = dir.join("a.wav");
        std::fs::write(&file, b"x").expect("file");
        let mut project = project_with_captioned_audio(&file);
        let asset_id = project.clips[0].asset_id.expect("asset");
        let track = project.audio_tracks[0].id;
        let second = Clip {
            id: editroom_project::Marker::new(0.0, "").id,
            track_id: track,
            kind: ClipKind::Audio,
            asset_id: Some(asset_id),
            start: 4.0,
            duration: 1.0,
            captioned: Some(true),
            ..Clip::default()
        };
        project.clips.push(second);
        let (assets, notes, offline_watch) = caption_assets(&project);
        assert!(!offline_watch);
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].asset_id, asset_id);
        assert!(notes.is_empty());
        // A captioned asset without an audio track is skipped with a note.
        project.assets[0].has_audio = false;
        let (assets, notes, offline_watch) = caption_assets(&project);
        assert!(assets.is_empty());
        assert!(!offline_watch, "a no-audio asset is not an offline file");
        assert!(
            notes.iter().any(|note| note.contains("no audio")),
            "{notes:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn layout_blocks_follow_transcripts_and_fixes() {
        let dir =
            std::env::temp_dir().join(format!("editroom-caption-layout-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let file = dir.join("voice.wav");
        std::fs::write(&file, b"x").expect("file");
        let mut project = project_with_captioned_audio(&file);
        let asset_id = project.clips[0].asset_id.expect("asset");
        let mut transcripts: HashMap<AssetId, Vec<TranscriptWord>> = HashMap::new();
        transcripts.insert(
            asset_id,
            vec![
                TranscriptWord {
                    start: 0.0,
                    end: 0.4,
                    text: "hello".into(),
                },
                TranscriptWord {
                    start: 0.45,
                    end: 0.9,
                    text: "world".into(),
                },
                // A pause splits the second phrase.
                TranscriptWord {
                    start: 1.6,
                    end: 2.0,
                    text: "again".into(),
                },
            ],
        );
        let blocks = CaptionLayout::blocks(&project, &|id| transcripts.get(&id).cloned());
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].text(), "hello world");
        assert_eq!(blocks[1].text(), "again");

        // A caption text fix changes the laid-out text on the next layout.
        project.set_caption_text(&blocks[0], "hi there");
        let blocks = CaptionLayout::blocks(&project, &|id| transcripts.get(&id).cloned());
        assert_eq!(blocks[0].text(), "hi there");
        let fixes = project.caption_fixes.as_ref().expect("fixes");
        assert!(fixes.contains_key(&asset_id));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Writes an executable script atomically (temp + chmod + rename) so
    /// exec never sees the file open for writing (ETXTBSY on virtiofs).
    fn write_executable_script(path: &std::path::Path, body: &str) {
        use std::io::Write as _;
        static NEXT_TMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("script");
        let temp = parent.join(format!(
            ".{name}.tmp-{}-{}",
            std::process::id(),
            NEXT_TMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        {
            let mut file = std::fs::File::create(&temp).expect("script temp creates");
            file.write_all(body.as_bytes()).expect("script writes");
        }
        let mut permissions = std::fs::metadata(&temp)
            .expect("script metadata")
            .permissions();
        {
            use std::os::unix::fs::PermissionsExt;
            permissions.set_mode(0o755);
        }
        std::fs::set_permissions(&temp, permissions).expect("script chmod");
        std::fs::rename(&temp, path).expect("script rename");
    }

    /// A fake whisper.cpp CLI writing `WHISPER_CPP_JSON` to its `-of` base and
    /// counting every invocation in `counter`.
    fn fake_whisper(dir: &std::path::Path, counter: &std::path::Path) -> PathBuf {
        let script = dir.join("fake-whisper-cli");
        let json = r#"{"transcription":[{"offsets":{"from":0,"to":900},"text":"quick brown","tokens":[{"text":" quick","t0":0,"t1":400},{"text":" brown","t0":450,"t1":900}]}]}"#;
        let body = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"{}\"\nout=\"\"\nprev=\"\"\nfor a in \"$@\"; do\n  if [ \"$prev\" = \"-of\" ]; then out=\"$a\"; fi\n  prev=\"$a\"\ndone\nprintf '%s' '{}' > \"$out.json\"\n",
            counter.display(),
            json.replace('\'', "'\\''"),
        );
        write_executable_script(&script, &body);
        script
    }

    fn scratch(name: &str) -> PathBuf {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().expect("cwd").join("target"));
        let dir = base.join("editroom-app-tests").join("captions").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn worker_reads_the_cache_first_and_does_not_retranscribe_a_hit() {
        use editroom_analysis::{CliFlavor, WhisperCli, WhisperCliConfig};
        let dir = scratch("cache-hit");
        let media = dir.join("voice.wav");
        std::fs::write(&media, b"0123456789").expect("media");
        let model = dir.join("model.bin");
        std::fs::write(&model, b"model").expect("model");
        let counter = dir.join("calls.log");
        let script = fake_whisper(&dir, &counter);
        let cache = dir.join("cache");
        let config = AnalysisConfig {
            whisper_bin: Some(script.clone()),
            whisper_model: Some(model.clone()),
            whisper_flavor: Some(CliFlavor::WhisperCpp),
            whisper_language: Some("en".into()),
            whisper_timeout: std::time::Duration::from_secs(10),
            cache_dir: Some(cache.clone()),
            ..AnalysisConfig::default()
        };
        assert!(std::path::Path::new(&media).is_file());

        // First run: no cache, so the worker transcribes once.
        let (tx, rx) = mpsc::channel();
        run_worker(
            config.clone(),
            vec![asset("voice", media.clone())],
            tx,
            CancelToken::new(),
        );
        let messages: Vec<CaptionMsg> = rx.try_iter().collect();
        let (status, pending, index_words) = match &messages[0] {
            CaptionMsg::Index {
                words,
                status,
                pending,
            } => (status.clone(), *pending, words.len()),
            _ => panic!("Index first"),
        };
        assert!(status.available, "{status:?}");
        assert_eq!(pending, 1, "cache miss needs a run");
        assert_eq!(index_words, 0);
        let mut updated = None;
        for message in &messages[1..] {
            if let CaptionMsg::Update {
                asset_id,
                words,
                failure,
            } = message
            {
                assert!(failure.is_none(), "{failure:?}");
                updated = Some((*asset_id, words.clone().expect("words")));
            }
        }
        let (_, words) = updated.expect("fresh transcript");
        assert_eq!(
            words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(),
            vec!["quick", "brown"]
        );
        let calls = std::fs::read_to_string(&counter).expect("calls");
        assert_eq!(calls.lines().count(), 1, "one whisper call: {calls}");

        // Second run: the cache hits and the worker never runs the CLI again.
        let (tx, rx) = mpsc::channel();
        run_worker(
            config.clone(),
            vec![asset("voice", media.clone())],
            tx,
            CancelToken::new(),
        );
        let messages: Vec<CaptionMsg> = rx.try_iter().collect();
        match &messages[0] {
            CaptionMsg::Index { words, pending, .. } => {
                assert_eq!(*pending, 0, "cache hit is ready immediately");
                assert_eq!(words.len(), 1);
                assert_eq!(words[0].1.len(), 2);
            }
            _ => panic!("Index first"),
        }
        assert!(
            matches!(messages.last(), Some(CaptionMsg::Finished)),
            "worker finishes after a cached index"
        );
        let calls = std::fs::read_to_string(&counter).expect("calls");
        assert_eq!(
            calls.lines().count(),
            1,
            "no second call on a cache hit: {calls}"
        );

        // Pre-seeding the cache directly (as the Search panel's run would
        // leave it) is also a hit for a distinct asset file.
        let media2 = dir.join("voice2.wav");
        std::fs::write(&media2, b"abcdefghij").expect("media2");
        let provider = WhisperCli::new(WhisperCliConfig {
            program: Some(script.clone()),
            model: Some(model.clone()),
            flavor: Some(CliFlavor::WhisperCpp),
            args: None,
            language: Some("en".into()),
            timeout: std::time::Duration::from_secs(10),
            word_timestamps: true,
        });
        let store = TranscriptStore::new(&cache);
        let request = TranscriptRequest::new(&media2);
        let key = store.key(&provider, &request).expect("cache key");
        let seeded = editroom_analysis::Transcript {
            language: "en".into(),
            provider: "whisper-cli".into(),
            provider_version: provider.version().to_owned(),
            words: vec![editroom_analysis::Word {
                start: 0.0,
                end: 0.5,
                text: "seeded".into(),
                confidence: None,
            }],
            segments: Vec::new(),
        };
        store
            .cache()
            .write("transcripts", &key, &seeded)
            .expect("seed cache");
        let (tx, rx) = mpsc::channel();
        run_worker(
            config.clone(),
            vec![asset("voice2", media2.clone())],
            tx,
            CancelToken::new(),
        );
        let messages: Vec<CaptionMsg> = rx.try_iter().collect();
        match &messages[0] {
            CaptionMsg::Index { words, pending, .. } => {
                assert_eq!(*pending, 0, "pre-seeded cache is a hit");
                assert_eq!(words[0].1[0].text, "seeded");
            }
            _ => panic!("Index first"),
        }
        let calls = std::fs::read_to_string(&counter).expect("calls");
        assert_eq!(calls.lines().count(), 1, "no call for the seeded asset");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unavailable_provider_reports_its_reason_and_no_words() {
        let dir = scratch("unavailable");
        let media = dir.join("voice.wav");
        std::fs::write(&media, b"x").expect("media");
        let config = AnalysisConfig {
            whisper_bin: Some(PathBuf::from("/nonexistent/whisper-cli")),
            whisper_model: None,
            cache_dir: Some(dir.join("cache")),
            ..AnalysisConfig::default()
        };
        let (tx, rx) = mpsc::channel();
        run_worker(config, vec![asset("voice", media)], tx, CancelToken::new());
        let messages: Vec<CaptionMsg> = rx.try_iter().collect();
        match &messages[0] {
            CaptionMsg::Index {
                words,
                status,
                pending,
            } => {
                assert!(!status.available);
                assert_eq!(*pending, 0);
                assert!(words.is_empty());
                assert!(status.reason.is_some(), "the reason says why");
            }
            _ => panic!("Index first"),
        }
        assert!(matches!(messages.last(), Some(CaptionMsg::Finished)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn caption_state_tracks_index_updates_and_status() {
        let mut state = CaptionState {
            total: 2,
            pending: 2,
            ..CaptionState::default()
        };
        assert_eq!(
            compute_status(&state),
            CaptionStatusView::Listening { done: 0, total: 2 }
        );
        let asset_id = editroom_project::Marker::new(0.0, "").id;
        state.provider = Some(ProviderStatus::available("whisper-cli", "v1"));
        state.transcripts.insert(
            asset_id,
            vec![TranscriptWord {
                start: 0.0,
                end: 0.5,
                text: "hi".into(),
            }],
        );
        state.transcripts_generation = 1;
        state.pending = 1;
        assert_eq!(
            compute_status(&state),
            CaptionStatusView::Listening { done: 1, total: 2 }
        );
        state.pending = 0;
        state.blocks = vec![CaptionBlock {
            clip_id: editroom_project::Marker::new(0.0, "").id,
            asset_id,
            start: 0.0,
            end: 0.5,
            words: vec![editroom_project::captions::CaptionWord {
                start: 0.0,
                end: 0.5,
                text: "hi".into(),
                source: 0.0,
                covers: vec![0.0],
            }],
        }];
        assert_eq!(compute_status(&state), CaptionStatusView::Ready);
        state.blocks.clear();
        assert_eq!(compute_status(&state), CaptionStatusView::NoSpeech);
        state.failures.push("voice: transcription: boom".into());
        assert_eq!(
            compute_status(&state),
            CaptionStatusView::Error {
                reason: "voice: transcription: boom".into()
            }
        );
        state.provider = Some(ProviderStatus::unavailable("whisper-cli", "no model"));
        assert_eq!(
            compute_status(&state),
            CaptionStatusView::Unavailable {
                reason: "no model".into()
            }
        );
    }

    #[test]
    fn overlay_key_changes_when_blocks_or_style_move() {
        use editroom_project::captions::CaptionWord;
        let block = CaptionBlock {
            clip_id: editroom_project::Marker::new(0.0, "").id,
            asset_id: editroom_project::Marker::new(0.0, "").id,
            start: 0.0,
            end: 1.0,
            words: vec![CaptionWord {
                start: 0.0,
                end: 1.0,
                text: "hi".into(),
                source: 0.0,
                covers: vec![0.0],
            }],
        };
        let overlay = Some(CaptionOverlay {
            style: CaptionStyle::default(),
            blocks: vec![block.clone()],
        });
        let key = overlay_fingerprint(&overlay);
        assert_ne!(key, overlay_fingerprint(&None));
        assert_eq!(key, overlay_fingerprint(&overlay.clone()));
        let mut restyled = overlay.clone();
        restyled.as_mut().unwrap().style.size = 90.0;
        assert_ne!(key, overlay_fingerprint(&restyled));
        let mut more = overlay.clone();
        more.as_mut().unwrap().blocks[0].end = 2.0;
        assert_ne!(key, overlay_fingerprint(&more));
    }
    #[test]
    fn refresh_captions_wires_messages_blocks_view_and_overlay() {
        let dir = scratch("state-wire");
        let media = dir.join("voice.wav");
        std::fs::write(&media, b"x").expect("media");
        let project = project_with_captioned_audio(&media);
        let asset_id = project.clips[0].asset_id.expect("asset");
        let room = dir.join("captions.room");
        project.save(&room).expect("save project");
        let editor = editroom_editor::Editor::open(&room).expect("open project");
        let mut backend = EditorBackend::new(editor);
        let clip_id = backend.editor.as_ref().expect("editor").project().clips[0].id;
        let view_clip = backend.ids.clip_view_id(clip_id);
        let config = AnalysisConfig {
            whisper_bin: Some(PathBuf::from("/nonexistent/whisper-cli")),
            cache_dir: Some(dir.join("cache")),
            ..AnalysisConfig::default()
        };
        let assets = {
            let (assets, _, _) = caption_assets(backend.editor.as_ref().expect("editor").project());
            assets
        };
        assert_eq!(assets.len(), 1);
        let key = caption_key(&assets, &config);
        let revision = backend.editor.as_ref().expect("editor").revision();
        // A pre-built job channel with the matching key: refresh folds the
        // worker's messages without spawning one.
        let (tx, rx) = mpsc::channel();
        backend.captions = CaptionState {
            key: Some(key),
            job: Some(CaptionJob {
                rx,
                cancel: CancelToken::new(),
            }),
            total: 1,
            pending: 1,
            transcripts_generation: 1,
            ..CaptionState::default()
        };
        tx.send(CaptionMsg::Index {
            words: vec![(
                asset_id,
                vec![TranscriptWord {
                    start: 0.0,
                    end: 0.4,
                    text: "hello".into(),
                }],
            )],
            status: ProviderStatus::available("whisper-cli", "v1"),
            pending: 0,
        })
        .expect("send index");
        tx.send(CaptionMsg::Finished).expect("send finished");
        drop(tx);
        refresh_captions_with_config(&mut backend, revision, config.clone());

        let view = captions_view(&backend);
        assert!(view.present);
        assert!(!view.hidden);
        assert_eq!(view.blocks.len(), 1);
        assert_eq!(view.blocks[0].text, "hello");
        assert_eq!(view.blocks[0].words.len(), 1);
        assert_eq!(
            view.blocks[0].clip_id,
            Some(view_clip),
            "the clip's view id"
        );
        assert_eq!(view.status, CaptionStatusView::Ready);
        let block_id = view.blocks[0].id.clone();
        assert!(caption_block_view(&backend, &block_id).is_some());
        assert!(block_by_id(&mut backend, &block_id).is_some());
        assert_eq!(blocks_for_export(&mut backend).len(), 1);
        let shown = overlay(&backend);
        assert!(shown.is_some());
        assert_ne!(overlay_fingerprint(&shown), overlay_fingerprint(&None));
        assert_eq!(overlay_key(&backend), overlay_fingerprint(&shown));

        // Hiding the track keeps the blocks (the timeline still lays them
        // out) but the preview/export overlay draws nothing.
        backend
            .editor
            .as_mut()
            .expect("editor")
            .set_captions_hidden(true)
            .expect("hide");
        let revision = backend.editor.as_ref().expect("editor").revision();
        refresh_captions_with_config(
            &mut backend,
            revision,
            AnalysisConfig {
                whisper_bin: Some(PathBuf::from("/nonexistent/whisper-cli")),
                cache_dir: Some(dir.join("cache")),
                ..AnalysisConfig::default()
            },
        );
        let view = captions_view(&backend);
        assert!(view.hidden);
        assert_eq!(view.blocks.len(), 1, "blocks stay laid out while hidden");
        assert_eq!(
            view.status,
            CaptionStatusView::Ready,
            "hiding does not restart the job"
        );
        assert!(overlay(&backend).is_none(), "hidden draws nothing");
        assert_eq!(overlay_key(&backend), overlay_fingerprint(&None));

        // Editing the block's text through the Editor changes the laid-out
        // text at the new revision.
        let block = block_by_id(&mut backend, &block_id).expect("block");
        backend
            .editor
            .as_mut()
            .expect("editor")
            .set_caption_text(&block, "hi there")
            .expect("edit text");
        // Export recomputes the layout for the current revision before
        // refresh: the edit is already in the exported blocks.
        let fresh = blocks_for_export(&mut backend);
        assert_eq!(fresh[0].text(), "hi there");
        let revision = backend.editor.as_ref().expect("editor").revision();
        refresh_captions_with_config(&mut backend, revision, config);
        let view = captions_view(&backend);
        assert_eq!(view.blocks[0].text, "hi there");
        assert!(view.blocks[0].id.starts_with(&block_id));
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn a_transcription_failure_is_kept_in_notes_not_only_failures() {
        let mut backend = EditorBackend::new(editroom_editor::Editor::empty());
        let (tx, rx) = mpsc::channel();
        backend.captions = CaptionState {
            job: Some(CaptionJob {
                rx,
                cancel: CancelToken::new(),
            }),
            total: 1,
            pending: 1,
            ..CaptionState::default()
        };
        tx.send(CaptionMsg::Index {
            words: Vec::new(),
            status: ProviderStatus::available("whisper-cli", "v1"),
            pending: 1,
        })
        .expect("index");
        tx.send(CaptionMsg::Update {
            asset_id: editroom_project::Marker::new(0.0, "").id,
            words: None,
            failure: Some("voice.wav: transcription: model crashed".into()),
        })
        .expect("failure");
        tx.send(CaptionMsg::Finished).expect("finished");
        drop(tx);
        poll_job(&mut backend);
        assert_eq!(backend.captions.failures.len(), 1);
        assert!(
            backend
                .captions
                .notes
                .iter()
                .any(|note| note.contains("model crashed")),
            "the failed asset is surfaced in notes: {:?}",
            backend.captions.notes
        );
        assert_eq!(
            compute_status(&backend.captions),
            CaptionStatusView::Error {
                reason: "voice.wav: transcription: model crashed".into()
            }
        );
    }
    #[test]
    fn offline_caption_asset_is_picked_up_when_its_file_appears() {
        let dir = scratch("offline-recovery");
        let media = dir.join("voice.wav");
        let project = project_with_captioned_audio(&media);
        let room = dir.join("captions.room");
        project.save(&room).expect("save project");
        let editor = editroom_editor::Editor::open(&room).expect("open project");
        let mut backend = EditorBackend::new(editor);
        let config = AnalysisConfig {
            whisper_bin: Some(PathBuf::from("/nonexistent/whisper-cli")),
            cache_dir: Some(dir.join("cache")),
            ..AnalysisConfig::default()
        };
        let revision = backend.editor.as_ref().expect("editor").revision();
        refresh_captions_with_config(&mut backend, revision, config.clone());
        let view = captions_view(&backend);
        assert!(
            view.notes.iter().any(|note| note.contains("offline")),
            "offline asset note: {:?}",
            view.notes
        );
        assert_eq!(view.status, CaptionStatusView::NoSpeech);
        assert!(backend.captions.offline_watch);

        // The file appears (mounted volume): the next refresh re-scans,
        // restarts with the asset and clears the offline note — no project
        // edit/revision change needed.
        std::fs::write(&media, b"wav").expect("media appears");
        refresh_captions_with_config(&mut backend, revision, config.clone());
        assert_eq!(backend.captions.total, 1, "the asset was picked up");
        assert!(!backend.captions.offline_watch);
        let view = captions_view(&backend);
        assert!(
            !view.notes.iter().any(|note| note.contains("offline")),
            "offline note cleared: {:?}",
            view.notes
        );
        // Wait (with a wall-clock deadline, not a fixed yield count: under a
        // loaded `cargo test -j8` the worker may not be scheduled for longer
        // than 2000 yields take) until the worker has sent its provider
        // status and Finished, polling its messages on every refresh.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while job_running(&backend) {
            refresh_captions_with_config(&mut backend, revision, config.clone());
            if !job_running(&backend) {
                break;
            }
            if std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(
            !job_running(&backend),
            "the caption worker finished within the wait deadline"
        );
        let view = captions_view(&backend);
        assert!(
            matches!(view.status, CaptionStatusView::Unavailable { .. }),
            "worker ran and reported the missing provider: {:?}",
            view.status
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_asset_notes_keeps_worker_error_notes() {
        let mut state = CaptionState {
            asset_notes: vec!["voice.wav: media file is offline; its captions are skipped".into()],
            notes: vec![
                "voice.wav: media file is offline; its captions are skipped".into(),
                "voice.wav: transcription: model crashed".into(),
            ],
            ..CaptionState::default()
        };
        replace_asset_notes(&mut state, Vec::new());
        assert_eq!(
            state.notes,
            vec!["voice.wav: transcription: model crashed".to_string()],
            "the asset note is replaced while the worker error stays"
        );
        replace_asset_notes(
            &mut state,
            vec!["clip.mp4: has no audio to transcribe; captions skipped".into()],
        );
        assert_eq!(state.notes.len(), 2);
        assert!(state.notes[0].contains("no audio"));
        assert!(state.notes[1].contains("model crashed"));
    }

    #[cfg(unix)]
    fn slow_whisper_config(dir: &std::path::Path, script: PathBuf) -> AnalysisConfig {
        let model = dir.join("model.bin");
        std::fs::write(&model, b"model").expect("model");
        AnalysisConfig {
            whisper_bin: Some(script),
            whisper_model: Some(model),
            whisper_flavor: Some(editroom_analysis::CliFlavor::WhisperCpp),
            whisper_language: Some("en".into()),
            whisper_timeout: std::time::Duration::from_secs(300),
            cache_dir: Some(dir.join("cache")),
            ..AnalysisConfig::default()
        }
    }

    #[cfg(unix)]
    #[test]
    fn dropping_the_caption_job_cancels_its_running_whisper_child() {
        use std::time::{Duration, Instant};
        let dir = scratch("cancel-caption-job");
        let media = dir.join("voice.wav");
        std::fs::write(&media, b"fake wav").expect("media");
        let pid_file = dir.join("pids");
        let script = blocking_cli(&dir, "slow-whisper-cli", &pid_file);
        let config = slow_whisper_config(&dir, script);
        let (tx, rx) = mpsc::channel();
        let cancel = CancelToken::new();
        let worker_cancel = cancel.clone();
        let (done_tx, done_rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run_worker(config, vec![asset("voice", media)], tx, worker_cancel);
            let _ = done_tx.send(());
        });
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(CaptionMsg::Index { pending, .. }) => assert_eq!(pending, 1),
            _ => panic!("the worker sends its Index message first"),
        }
        let job = CaptionJob { rx, cancel };
        let pids = wait_for_pids(&pid_file);
        let cancelled_at = Instant::now();
        drop(job);
        done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("dropping the job stops the worker within seconds of the cancel");
        assert!(cancelled_at.elapsed() < Duration::from_secs(5));
        worker.join().expect("worker thread");
        assert_pids_gone(&pids);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn backend_shutdown_cancels_a_running_caption_worker_and_kills_its_child() {
        let dir = scratch("cancel-on-shutdown");
        let media = dir.join("voice.wav");
        std::fs::write(&media, b"fake wav").expect("media");
        let project = project_with_captioned_audio(&media);
        let room = dir.join("captions.room");
        project.save(&room).expect("save project");
        let editor = editroom_editor::Editor::open(&room).expect("open project");
        let mut backend = EditorBackend::new(editor);
        let pid_file = dir.join("pids");
        let script = blocking_cli(&dir, "slow-whisper-cli", &pid_file);
        let config = slow_whisper_config(&dir, script);
        let revision = backend.editor.as_ref().expect("editor").revision();
        refresh_captions_with_config(&mut backend, revision, config);
        assert!(
            backend.captions.job.is_some(),
            "the caption worker is running"
        );
        let pids = wait_for_pids(&pid_file);
        let started = std::time::Instant::now();
        backend.shutdown();
        assert!(backend.captions.job.is_none());
        assert_pids_gone(&pids);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_caption_worker_cancelled_before_it_starts_sends_nothing() {
        let (tx, rx) = mpsc::channel();
        let cancel = CancelToken::new();
        cancel.cancel();
        run_worker(AnalysisConfig::default(), Vec::new(), tx, cancel);
        assert!(
            rx.try_iter().next().is_none(),
            "a worker cancelled before it starts returns before probing the provider \
             and sends no Index message"
        );
    }
}

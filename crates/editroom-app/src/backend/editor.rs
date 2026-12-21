//! The real backend: an `editroom_editor::Editor` session plus the
//! `Playback` player.
//!
//! Everything the window shows comes from the editor core: `snapshot()`
//! polls the background jobs (`Editor::poll_jobs`), asks for the thumbnails,
//! filmstrips, waveforms and still frame of what is visible
//! (`request_thumbnail` / `request_filmstrip` / `request_waveform` /
//! `request_frame`), and maps `editor.project()`, `timeline_snapshot()`,
//! `library()` and `clip_visuals()` onto the existing view models.
//!
//! Playback: `start_playback` opens `Playback` lazily (with a silent
//! fallback when no audio device can be opened), `sync_timeline` runs after
//! every project revision so the player plays the cut as it is now, and the
//! viewer shows `Playback::frame()` while playing and `Editor::frame()` when
//! paused or scrubbing. Nothing here decodes or probes on the calling
//! thread: probes happen once in `Editor::import` / `Editor::open`, decodes
//! on the editor's worker pool and the player's own threads.
//!
//! Readiness (`WorkspaceView::ready`, what `--capture` waits for): paused —
//! no background job out and the still frame for the playhead settled;
//! playing — the player running, a decoded frame present (when the cut has
//! video), the playhead moved past its start and the background jobs done.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use gpui::RenderImage;

use editroom_editor::commands::{self, CommandOutcome};
use editroom_editor::interaction::{apply_click, retain_existing};
use editroom_editor::playback::Playback;
use editroom_editor::{
    AssetId, BgraFrame, ClipId as EditorClipId, CommandContext, Edge, Editor, EditorError,
    ExportJob, MarkerId as EditorMarkerId, PlayerOptions, SavePrepared, StillFrame,
    TimelineSnapshot, TrackId,
};
use editroom_project::{
    ClipKind as ProjectClipKind, MarkerTint, MediaKind, TrackKind as ProjectTrackKind,
};

mod captions;
mod scrub;
mod search;
mod wave1;

use super::{Backend, BackendEvent, bgra_to_render, inspector_state_for, reveal};
use crate::cli;
use crate::folder_cache::DirCache;
use crate::view_model::{
    self, ClipId, ClipKind, ClipView, ExportPhase, ExportView, FolderView, InspectorState,
    LibraryItemId, LibraryItemView, LibraryKind, MarkerView, TimelineView, TrackId as ViewTrackId,
    TrackKind, TrackView, TransportState, WorkspaceView,
};

/// Frames requested per clip filmstrip (the demo's count) and the height the
/// frames are decoded at (2× the 48 pt row tile, for Retina displays).
const FILM_FRAMES: usize = 8;
const FILM_HEIGHT: u32 = 96;
/// Waveform resolution requested per clip.
const WAVE_PPS: u32 = 50;

/// Stable 64-bit view ids for the project's UUID ids, so the views (which
/// speak `u64`) and the editor (which speaks UUIDs) can talk to each other.
#[derive(Default)]
struct IdTable {
    next: u64,
    clip_by_view: HashMap<ClipId, EditorClipId>,
    view_by_clip: HashMap<EditorClipId, ClipId>,
    track_by_view: HashMap<ViewTrackId, TrackId>,
    view_by_track: HashMap<TrackId, ViewTrackId>,
    asset_by_view: HashMap<LibraryItemId, AssetId>,
    view_by_asset: HashMap<AssetId, LibraryItemId>,
    marker_by_view: HashMap<u64, EditorMarkerId>,
    view_by_marker: HashMap<EditorMarkerId, u64>,
}

impl IdTable {
    fn mint(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn clip_view_id(&mut self, id: EditorClipId) -> ClipId {
        if let Some(view) = self.view_by_clip.get(&id) {
            return *view;
        }
        let view = self.mint();
        self.view_by_clip.insert(id, view);
        self.clip_by_view.insert(view, id);
        view
    }

    fn track_view_id(&mut self, id: TrackId) -> ViewTrackId {
        if let Some(view) = self.view_by_track.get(&id) {
            return *view;
        }
        let view = self.mint();
        self.view_by_track.insert(id, view);
        self.track_by_view.insert(view, id);
        view
    }

    fn asset_view_id(&mut self, id: AssetId) -> LibraryItemId {
        if let Some(view) = self.view_by_asset.get(&id) {
            return *view;
        }
        let view = self.mint();
        self.view_by_asset.insert(id, view);
        self.asset_by_view.insert(view, id);
        view
    }

    fn marker_view_id(&mut self, id: EditorMarkerId) -> u64 {
        if let Some(view) = self.view_by_marker.get(&id) {
            return *view;
        }
        let view = self.mint();
        self.view_by_marker.insert(id, view);
        self.marker_by_view.insert(view, id);
        view
    }

    fn clear(&mut self) {
        self.next = 0;
        self.clip_by_view.clear();
        self.view_by_clip.clear();
        self.track_by_view.clear();
        self.view_by_track.clear();
        self.asset_by_view.clear();
        self.view_by_asset.clear();
        self.marker_by_view.clear();
        self.view_by_marker.clear();
    }

    /// Drops the mappings of clips/assets/markers that are no longer in the
    /// document, so the table does not grow with every clip an undo removed.
    fn prune(
        &mut self,
        clips: &HashSet<EditorClipId>,
        assets: &HashSet<AssetId>,
        markers: &HashSet<EditorMarkerId>,
        tracks: &HashSet<TrackId>,
    ) {
        self.view_by_clip.retain(|id, _| clips.contains(id));
        self.clip_by_view.retain(|_, id| clips.contains(id));
        self.view_by_track.retain(|id, _| tracks.contains(id));
        self.track_by_view.retain(|_, id| tracks.contains(id));
        self.view_by_asset.retain(|id, _| assets.contains(id));
        self.asset_by_view.retain(|_, id| assets.contains(id));
        self.view_by_marker.retain(|id, _| markers.contains(id));
        self.marker_by_view.retain(|_, id| markers.contains(id));
    }
}

type FilmFrames = std::sync::Arc<[std::sync::Arc<RenderImage>]>;

/// What a cached filmstrip or waveform was converted from: the clip's source
/// span and file path as real values (so a trim, relink or different clip
/// never hits another entry by a recycled pointer).
#[derive(Clone, Debug, PartialEq, Eq)]
struct ClipVisualKey {
    asset: Option<AssetId>,
    path: String,
    source_start_bits: u64,
    duration_bits: u64,
    speed_bits: u64,
}

fn clip_visual_key(editor: &Editor, row: &editroom_editor::ClipRow) -> ClipVisualKey {
    let path = row
        .asset
        .and_then(|id| editor.project().asset(id))
        .map(|asset| asset.url().to_owned())
        .unwrap_or_default();
    ClipVisualKey {
        asset: row.asset,
        path,
        source_start_bits: row.source_start.to_bits(),
        duration_bits: row.duration.to_bits(),
        speed_bits: row.speed.to_bits(),
    }
}

struct StripCache {
    key: ClipVisualKey,
    /// First source frame, held so its address cannot be recycled (ABA).
    source: Option<std::sync::Arc<BgraFrame>>,
    frames: FilmFrames,
    width: f32,
}

struct WaveCache {
    key: ClipVisualKey,
    wave: std::sync::Arc<view_model::Waveform>,
}

enum ThumbEntry {
    Ready {
        path: String,
        source: std::sync::Arc<BgraFrame>,
        image: std::sync::Arc<RenderImage>,
    },
    /// A frame whose buffer shape was wrong: remembered so the next 30 Hz
    /// tick does not retry the conversion and log again.
    Failed {
        path: String,
        source: std::sync::Arc<BgraFrame>,
    },
}

enum StillEntry {
    Ready {
        t_bits: u64,
        source: std::sync::Arc<BgraFrame>,
        image: std::sync::Arc<RenderImage>,
    },
    Failed {
        t_bits: u64,
        source: std::sync::Arc<BgraFrame>,
    },
}

/// Converted images kept between frames, keyed by the content identity of the
/// decoded source (file path + span / still time + the held source frame
/// Arc, whose address cannot be recycled while it is held). Entries of clips
/// and assets that left the document are pruned on revision changes.
#[derive(Default)]
struct VisualCache {
    thumbs: HashMap<AssetId, ThumbEntry>,
    strips: HashMap<EditorClipId, StripCache>,
    waves: HashMap<EditorClipId, WaveCache>,
    still: Option<StillEntry>,
    play: Option<(u64, Option<std::sync::Arc<RenderImage>>)>,
}

impl VisualCache {
    fn clear(&mut self) {
        *self = Self::default();
    }

    fn prune(&mut self, clips: &HashSet<EditorClipId>, assets: &HashSet<AssetId>) {
        self.thumbs.retain(|id, _| assets.contains(id));
        self.strips.retain(|id, _| clips.contains(id));
        self.waves.retain(|id, _| clips.contains(id));
    }

    fn thumb(
        &mut self,
        asset: AssetId,
        path: &str,
        source: &std::sync::Arc<BgraFrame>,
        failures: &mut usize,
    ) -> Option<std::sync::Arc<RenderImage>> {
        match self.thumbs.get(&asset) {
            Some(ThumbEntry::Ready {
                path: cached_path,
                source: cached_source,
                image,
            }) if cached_path == path && std::sync::Arc::ptr_eq(cached_source, source) => {
                return Some(image.clone());
            }
            Some(ThumbEntry::Failed {
                path: cached_path,
                source: cached_source,
            }) if cached_path == path && std::sync::Arc::ptr_eq(cached_source, source) => {
                return None;
            }
            _ => {}
        }
        match bgra_to_render(source) {
            Some(image) => {
                self.thumbs.insert(
                    asset,
                    ThumbEntry::Ready {
                        path: path.to_owned(),
                        source: source.clone(),
                        image: image.clone(),
                    },
                );
                Some(image)
            }
            None => {
                *failures += 1;
                eprintln!(
                    "editroom-app: decode failed (thumbnail of {path}): frame buffer shape mismatch"
                );
                self.thumbs.insert(
                    asset,
                    ThumbEntry::Failed {
                        path: path.to_owned(),
                        source: source.clone(),
                    },
                );
                None
            }
        }
    }

    fn strip(
        &mut self,
        clip: EditorClipId,
        key: ClipVisualKey,
        strip: &editroom_editor::Filmstrip,
        failures: &mut usize,
        name: &str,
    ) -> (FilmFrames, f32) {
        let source = strip.frames.first().cloned();
        let same_source = |cached: &Option<std::sync::Arc<BgraFrame>>| match (cached, &source) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if let Some(cached) = self.strips.get(&clip)
            && cached.key == key
            && same_source(&cached.source)
        {
            return (cached.frames.clone(), cached.width);
        }
        let mut frames = Vec::with_capacity(strip.frames.len());
        let mut failed = false;
        for frame in &strip.frames {
            match bgra_to_render(frame) {
                Some(image) => frames.push(image),
                None => failed = true,
            }
        }
        if failed {
            *failures += 1;
            eprintln!(
                "editroom-app: decode failed (filmstrip of {name}): frame buffer shape mismatch"
            );
        }
        let width = strip
            .frames
            .first()
            .map(|frame| 48.0 * frame.width as f32 / frame.height.max(1) as f32)
            .unwrap_or(48.0 * 16.0 / 9.0);
        let frames: FilmFrames = frames.into();
        self.strips.insert(
            clip,
            StripCache {
                key,
                source,
                frames: frames.clone(),
                width,
            },
        );
        (frames, width)
    }

    fn wave(
        &mut self,
        clip: EditorClipId,
        key: ClipVisualKey,
        wave: &editroom_media::Waveform,
    ) -> std::sync::Arc<view_model::Waveform> {
        if let Some(cached) = self.waves.get(&clip)
            && cached.key == key
            && cached.wave.peaks == wave.rms
            && cached.wave.peaks_per_second == wave.peaks_per_second as f64
        {
            return cached.wave.clone();
        }
        let wave = std::sync::Arc::new(view_model::Waveform {
            peaks: wave.rms.clone(),
            peaks_per_second: wave.peaks_per_second as f64,
        });
        self.waves.insert(
            clip,
            WaveCache {
                key,
                wave: wave.clone(),
            },
        );
        wave
    }

    fn still(
        &mut self,
        still: &StillFrame,
        failures: &mut usize,
    ) -> Option<std::sync::Arc<RenderImage>> {
        let t_bits = still.t.to_bits();
        match &self.still {
            Some(StillEntry::Ready {
                t_bits: cached_t,
                source,
                image,
            }) if *cached_t == t_bits && std::sync::Arc::ptr_eq(source, &still.image) => {
                return Some(image.clone());
            }
            Some(StillEntry::Failed {
                t_bits: cached_t,
                source,
            }) if *cached_t == t_bits && std::sync::Arc::ptr_eq(source, &still.image) => {
                return None;
            }
            _ => {}
        }
        match bgra_to_render(&still.image) {
            Some(image) => {
                self.still = Some(StillEntry::Ready {
                    t_bits,
                    source: still.image.clone(),
                    image: image.clone(),
                });
                Some(image)
            }
            None => {
                *failures += 1;
                eprintln!(
                    "editroom-app: decode failed (still frame): {}x{} pixels did not fill the buffer",
                    still.image.width, still.image.height
                );
                self.still = Some(StillEntry::Failed {
                    t_bits,
                    source: still.image.clone(),
                });
                None
            }
        }
    }
}

/// One background file operation's result (probe/import, open, save).
/// Produced on a worker thread and applied on the UI thread by `poll_io`.
enum IoDone {
    Import {
        scan: editroom_editor::ImportScanPlan,
    },
    /// A folder job (sync, Reload Folder from Disk, Locate Folder) planned
    /// on a worker thread; applied on the UI thread by `poll_io`.
    FolderJob {
        job: editroom_editor::FolderJob,
        result: Box<Result<editroom_editor::FolderPlan, EditorError>>,
    },
    Open {
        path: PathBuf,
        result: Box<Result<Editor, String>>,
    },
    Save {
        path: PathBuf,
        result: Box<Result<SavePrepared, String>>,
    },
}

/// Spawns a named worker that sends its single result through a channel.
fn spawn_io(
    name: &str,
    work: impl FnOnce() -> IoDone + Send + 'static,
) -> Result<Receiver<IoDone>, String> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let _ = tx.send(work());
        })
        .map_err(|error| format!("cannot start {name}: {error}"))?;
    Ok(rx)
}

/// The editable backend: one open project on an `Editor`, an optional
/// `Playback` player and the shell-side session state (selection, playhead,
/// loop, export handle).
pub struct EditorBackend {
    editor: Option<Editor>,
    playback: Option<Playback>,
    /// The revision the player's timeline was last synced to.
    synced_revision: u64,
    /// A failed Playback::open, cached so each play attempt does not retry
    /// and leak workers; shown in the status bar.
    playback_error: Option<String>,
    playhead: f64,
    /// The playhead when the current play started (for the `--play` ready
    /// check).
    play_started: f64,
    /// The time under the pointer while skimming: the viewer previews this
    /// frame while the playhead stays put (`EditorModel.skimTime`).
    skim_time: Option<f64>,
    playing: bool,
    loop_on: bool,
    selection: Vec<EditorClipId>,
    library_selected: Option<AssetId>,
    failures: usize,
    seen_job_error: Option<String>,
    /// Library assets whose file is missing on disk; refreshed when the
    /// project revision moves or a project is opened.
    offline: HashSet<AssetId>,
    offline_revision: Option<u64>,
    /// Cached `is_dir` answers for linked folders: `refresh()` runs every
    /// frame, so the folder flags must not stat the disk per frame. Cleared
    /// on project reset, folder-set changes and every folder job
    /// (sync / reload / locate) start and completion.
    folder_dirs: Arc<DirCache>,
    /// The linked folder paths the cache was last keyed for; a changed list
    /// (open, undo, import, delete) invalidates it.
    folder_list: Vec<String>,
    export: Option<ExportJob>,
    ids: IdTable,
    cache: VisualCache,
    /// The (revision, playhead) the still frame was last requested for.
    frame_key: Option<(u64, u64)>,
    status: Option<String>,
    /// A document file operation running on its worker thread (open read,
    /// save write); `refresh` polls it without blocking.
    io: Option<Receiver<IoDone>>,
    /// A media/folder operation running on its worker thread (import scan +
    /// probes, folder sync/reload/locate); separate from `io` so saving the
    /// project is never blocked by a long folder scan, while opening/creating
    /// another project waits for it (or drops its result).
    media_io: Option<Receiver<IoDone>>,
    /// Completed background operations waiting for the shell to drain them.
    events: Vec<BackendEvent>,
    // ---- Wave-1 capability wiring (see `wave1`) --------------------------
    /// The composited-preview worker (only while the project needs it).
    preview: Option<crate::backend::preview_worker::PreviewWorker>,
    preview_seq: u64,
    /// Latest request's (revision, playhead bits, caption key, seq).
    preview_requested: Option<(u64, u64, u64, u64)>,
    /// The frame rendered for (revision, playhead bits, caption key).
    preview_image: Option<(u64, u64, u64, std::sync::Arc<RenderImage>)>,
    preview_failed: Option<(u64, u64, u64, String)>,
    preview_error: Option<String>,
    /// Whether the current project needs the compositor for the viewer,
    /// cached for the revision it was computed at (the check is O(n²)).
    composed_mode: bool,
    composed_revision: Option<u64>,
    search: crate::view_model::SearchView,
    search_query: String,
    /// The library signature the cached search index was built from:
    /// (asset id, name, url, kind, duration bits).
    search_library_key: Vec<(AssetId, String, String, String, u64, bool)>,
    /// Digest of the analysis configuration (`analysis.*` + env fallbacks)
    /// the index (providers, caches) was built with; a change rebuilds it so
    /// new provider paths/languages/tagger settings apply. Unrelated settings
    /// changes do not restart analysis.
    search_config_digest: Option<u64>,
    /// asset id string -> (view id, display name) for hit mapping.
    search_meta: Vec<(String, u64, String)>,
    search_index: Option<editroom_analysis::SearchIndex>,
    /// The entries of the current index, patched as fresh analysis lands.
    search_entries: Vec<editroom_analysis::SearchEntry>,
    /// The tagger provider status the index was built with.
    search_tagger: Option<editroom_analysis::ProviderStatus>,
    /// Cached whisper provider status (structured; the panel composes and
    /// localizes its line).
    search_transcript: Option<editroom_analysis::ProviderStatus>,
    /// The language the published SearchView status lines were built in.
    search_lang: Option<crate::i18n::Lang>,
    /// The background analysis worker for the current build, if running.
    search_job: Option<search::SearchJob>,
    /// Assets of the current build still waiting for a fresh transcript/tags.
    search_pending: usize,
    /// Assets in the current build.
    search_total: usize,
    /// The current build reached the end of its asset list.
    search_complete: bool,
    /// Per-asset analysis failures, shown in the Search panel.
    search_notes: Vec<String>,
    /// The SearchIndex object must be rebuilt from `search_entries`.
    search_stale: bool,
    /// The published SearchView is out of date (index, statuses or query
    /// moved): re-run the query on the next refresh.
    search_dirty: bool,
    magic: crate::view_model::MagicView,
    magic_plan: Option<editroom_magic::MagicPlan>,
    /// The stamp the provider statuses were derived at (settings edits hot
    /// reload into `ProviderSettings`; refresh the rows when it moves).
    magic_providers_stamp: Option<editroom_settings::Stamp>,
    /// The language the provider rows were built in (rebuilt on a switch).
    magic_providers_lang: Option<crate::i18n::Lang>,
    /// The language the Magic plan preview lines were built in.
    magic_lines_lang: Option<crate::i18n::Lang>,
    /// A provider Check running on a worker thread: (provider name, result).
    magic_check: Option<(String, std::sync::mpsc::Receiver<Result<String, String>>)>,
    composed_export: Option<crate::backend::export_composed::ComposedExportJob>,
    /// Caption transcription state and laid-out blocks (see `captions`).
    captions: captions::CaptionState,
    // ---- Audio scrubbing (see `scrub`) -----------------------------------
    scrub: Option<scrub::ScrubAudio>,
    scrub_unavailable: Option<String>,
    scrub_status: String,
    scrub_last_time: Option<f64>,
    /// When the last snippet was decoded/played (throttles rapid pointer
    /// moves so the UI-thread decode runs at most ~25 times/s).
    scrub_last_play: Option<std::time::Instant>,
    scrub_requests: u64,
    scrub_played: u64,
    scrub_clips: usize,
}

impl EditorBackend {
    /// Wraps an editor session (opened, newly created or built from the CLI).
    pub fn new(editor: Editor) -> Self {
        let synced_revision = editor.revision();
        Self {
            editor: Some(editor),
            playback: None,
            synced_revision,
            playback_error: None,
            playhead: 0.0,
            play_started: 0.0,
            skim_time: None,
            playing: false,
            loop_on: false,
            selection: Vec::new(),
            library_selected: None,
            failures: 0,
            seen_job_error: None,
            offline: HashSet::new(),
            offline_revision: None,
            folder_dirs: Arc::new(DirCache::new()),
            folder_list: Vec::new(),
            export: None,
            ids: IdTable::default(),
            cache: VisualCache::default(),
            frame_key: None,
            status: None,
            io: None,
            media_io: None,
            events: Vec::new(),
            preview: None,
            preview_seq: 0,
            preview_requested: None,
            preview_image: None,
            preview_failed: None,
            preview_error: None,
            composed_mode: false,
            composed_revision: None,
            search: crate::view_model::SearchView::default(),
            search_query: String::new(),
            search_library_key: Vec::new(),
            search_config_digest: None,
            search_meta: Vec::new(),
            search_index: None,
            search_entries: Vec::new(),
            search_tagger: None,
            search_transcript: None,
            search_lang: None,
            search_job: None,
            search_pending: 0,
            search_total: 0,
            search_complete: true,
            search_notes: Vec::new(),
            search_stale: false,
            search_dirty: false,
            magic: crate::view_model::MagicView::default(),
            magic_plan: None,
            magic_providers_stamp: None,
            magic_providers_lang: None,
            magic_lines_lang: None,
            magic_check: None,
            composed_export: None,
            captions: captions::CaptionState::default(),
            scrub: None,
            scrub_unavailable: None,
            scrub_status: String::new(),
            scrub_last_time: None,
            scrub_last_play: None,
            scrub_requests: 0,
            scrub_played: 0,
            scrub_clips: 0,
        }
    }

    /// Drops the cached still frame, composed preview and playback frame,
    /// and marks the search index stale, so the next frame re-decodes from
    /// the files as they are now (original clears `sourcePreview` after a
    /// reload or relink).
    fn reset_media_view(&mut self) {
        self.frame_key = None;
        self.cache.still = None;
        self.cache.play = None;
        self.preview_requested = None;
        self.preview_image = None;
        self.preview_failed = None;
        self.composed_revision = None;
        self.search_stale = true;
        self.search_dirty = true;
    }

    fn reset_with(&mut self, editor: Editor) {
        self.stop_playback();
        if let Some(mut worker) = self.preview.take() {
            worker.shutdown();
        }
        self.preview_seq = 0;
        self.preview_requested = None;
        self.preview_image = None;
        self.preview_failed = None;
        self.preview_error = None;
        self.composed_mode = false;
        self.composed_revision = None;
        self.search = crate::view_model::SearchView::default();
        self.search_library_key.clear();
        self.search_config_digest = None;
        self.search_meta.clear();
        self.search_index = None;
        self.search_entries.clear();
        self.search_tagger = None;
        self.search_transcript = None;
        self.search_lang = None;
        self.search_job = None;
        self.search_pending = 0;
        self.search_total = 0;
        self.search_complete = true;
        self.search_notes.clear();
        self.search_stale = false;
        self.search_dirty = false;
        self.magic = crate::view_model::MagicView::default();
        self.magic_plan = None;
        self.magic_providers_stamp = None;
        self.magic_providers_lang = None;
        self.magic_lines_lang = None;
        self.magic_check = None;
        self.scrub_requests = 0;
        self.scrub_played = 0;
        self.scrub_clips = 0;
        self.scrub_last_time = None;
        self.scrub_last_play = None;
        if let Some(audio) = &self.scrub {
            audio.stop();
        }
        if let Some(job) = self.composed_export.take() {
            job.shutdown(Duration::from_secs(2));
        }
        // Dropping the search job cancels the analysis worker and its child.
        self.search_job = None;
        // Dropping the caption job cancels its worker and its child too.
        self.captions = captions::CaptionState::default();
        self.synced_revision = editor.revision();
        self.playback_error = None;
        self.playhead = 0.0;
        self.play_started = 0.0;
        self.playing = false;
        self.selection.clear();
        self.library_selected = None;
        self.export = None;
        self.ids.clear();
        self.cache.clear();
        self.frame_key = None;
        self.skim_time = None;
        self.status = None;
        self.seen_job_error = None;
        self.failures = 0;
        self.offline.clear();
        self.offline_revision = None;
        self.folder_dirs.invalidate();
        self.folder_list.clear();
        // A folder/import worker still running belongs to the old session;
        // dropping its receiver discards its result (it finishes and exits).
        self.media_io = None;
        if let Some(old) = self.editor.replace(editor) {
            // Dropping an Editor joins its workers and stops a running
            // export; do that off the UI thread so opening/creating a project
            // never freezes the window.
            drop_editor_in_background(old);
        }
    }

    /// Applies completed background file operations on the UI thread. The
    /// document slot (`io`: open/save) is handled first: a finished Open
    /// installs a new session and drops any media-job receiver of the old
    /// one, so the media slot (`media_io`: import, folder jobs) is polled
    /// only afterwards — a result from before the open can never be applied
    /// to the new project. A save finishes alongside a running media worker.
    fn poll_io(&mut self) {
        if let Some(done) = Self::try_recv_io(&mut self.io, "document") {
            self.apply_io_done(done);
        }
        if let Some(done) = Self::try_recv_io(&mut self.media_io, "media/folder") {
            self.apply_io_done(done);
        }
    }

    /// Takes one completed result from `slot` without blocking.
    fn try_recv_io(slot: &mut Option<Receiver<IoDone>>, what: &str) -> Option<IoDone> {
        let rx = slot.as_ref()?;
        match rx.try_recv() {
            Ok(done) => {
                *slot = None;
                Some(done)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                eprintln!("editroom-app: a background {what} operation ended without a result");
                *slot = None;
                None
            }
        }
    }

    fn apply_io_done(&mut self, done: IoDone) {
        match done {
            IoDone::Import { scan } => {
                let Some(editor) = self.editor.as_mut() else {
                    return;
                };
                let outcome = editor.import_scanned(
                    scan.folders,
                    scan.direct_files,
                    scan.assets,
                    scan.failed,
                );
                self.offline_revision = None;
                self.folder_dirs.invalidate();
                if outcome.failed.is_empty() && outcome.empty_folders.is_empty() {
                    self.status = Some(format!("Imported {} file(s)", outcome.added.len()));
                    self.events.push(BackendEvent::Imported {
                        count: outcome.added.len(),
                        failed: 0,
                    });
                } else {
                    let mut msg = String::new();
                    if !outcome.failed.is_empty() {
                        msg.push_str(&format!(
                            "{} file(s) could not be imported:",
                            outcome.failed.len()
                        ));
                        for (path, error) in &outcome.failed {
                            eprintln!("editroom-app: import failed {}: {error}", path.display());
                            msg.push_str(&format!("\n{}: {error}", path.display()));
                        }
                        self.failures += outcome.failed.len();
                    }
                    for path in &outcome.empty_folders {
                        eprintln!("editroom-app: import: no media in {path}");
                        if !msg.is_empty() {
                            msg.push('\n');
                        }
                        msg.push_str(&format!(
                            "There's no media in “{}”.",
                            editroom_project::folders::folder_name(path)
                        ));
                    }
                    self.status = Some(msg);
                    self.events.push(BackendEvent::Imported {
                        count: outcome.added.len(),
                        failed: outcome.failed.len(),
                    });
                }
            }
            IoDone::FolderJob { job, result } => self.finish_folder_job(job, *result),
            IoDone::Open { path, result } => match *result {
                Ok(editor) => {
                    self.reset_with(editor);
                    self.status = Some(format!("Opened {}", path.display()));
                    self.events.push(BackendEvent::Opened(path));
                }
                Err(error) => {
                    eprintln!("editroom-app: open failed: {error}");
                    self.status = Some(format!("Open failed: {error}"));
                    self.events.push(BackendEvent::OpenFailed(error));
                }
            },
            IoDone::Save { path, result } => match *result {
                Ok(prepared) => {
                    if let Some(editor) = self.editor.as_mut() {
                        editor.finish_save(prepared);
                    }
                    self.status = Some(format!("Saved {}", path.display()));
                    self.events.push(BackendEvent::Saved(path));
                }
                Err(error) => {
                    eprintln!("editroom-app: save failed: {error}");
                    self.status = Some(format!("Save failed: {error}"));
                    self.events.push(BackendEvent::SaveFailed(error));
                }
            },
        }
    }

    /// Applies a finished folder job's plan on the UI thread, resets the
    /// media caches and reports the outcome (warnings are listed in the
    /// event; the applied changes stand).
    fn finish_folder_job(
        &mut self,
        job: editroom_editor::FolderJob,
        result: Result<editroom_editor::FolderPlan, EditorError>,
    ) {
        let reload_flag = matches!(job, editroom_editor::FolderJob::Reload { .. });
        let failed = |error: String| crate::backend::FolderEvent::Failed {
            reload: reload_flag,
            error,
        };
        // The job scanned / relocated folders: the next snapshot re-probes
        // whether each linked folder is still a directory.
        self.folder_dirs.invalidate();
        let plan = match result {
            Ok(plan) => plan,
            Err(error) => {
                eprintln!("editroom-app: folder job failed: {error}");
                self.events
                    .push(BackendEvent::Folder(failed(error.to_string())));
                return;
            }
        };
        let applied = match self.editor.as_mut() {
            Some(editor) => match editor.apply_folder_plan(plan) {
                Ok(applied) => applied,
                Err(error) => {
                    eprintln!("editroom-app: folder job failed: {error}");
                    self.events
                        .push(BackendEvent::Folder(failed(error.to_string())));
                    return;
                }
            },
            None => return,
        };
        self.offline_revision = None;
        self.reset_media_view();
        let event = {
            let Some(editor) = self.editor.as_ref() else {
                return;
            };
            if self
                .library_selected
                .is_some_and(|selected| editor.project().asset(selected).is_none())
            {
                self.library_selected = None;
            }
            match (job, applied) {
                (
                    editroom_editor::FolderJob::Sync,
                    editroom_editor::FolderApplied::Sync(outcome),
                ) => crate::backend::FolderEvent::Synced {
                    warnings: sync_warnings(&outcome),
                },
                (
                    editroom_editor::FolderJob::Reload { folder },
                    editroom_editor::FolderApplied::Reload(outcome),
                ) => {
                    let mut warnings = sync_warnings(&outcome.sync);
                    for (id, error) in &outcome.reload.failed {
                        let name = editor
                            .project()
                            .asset(*id)
                            .map(|asset| asset.name.clone())
                            .unwrap_or_else(|| id.to_string());
                        eprintln!("editroom-app: reload {name} failed: {error}");
                        warnings.push(format!("{name}: {error}"));
                    }
                    crate::backend::FolderEvent::Reloaded {
                        folder,
                        reloaded: outcome.reload.reloaded,
                        warnings,
                    }
                }
                (
                    editroom_editor::FolderJob::Locate { old, new },
                    editroom_editor::FolderApplied::Sync(outcome),
                ) => crate::backend::FolderEvent::Located {
                    old,
                    new,
                    warnings: sync_warnings(&outcome),
                },
                _ => return,
            }
        };
        self.events.push(BackendEvent::Folder(event));
    }

    /// Starts a folder job on a worker thread (the disk scan, bookmark
    /// resolution and probes run there on a snapshot of the document; the
    /// UI thread applies the plan when it arrives).
    fn start_folder_job(&mut self, job: editroom_editor::FolderJob) -> Result<(), String> {
        let Some(editor) = self.editor.as_ref() else {
            return Err("no project is open".into());
        };
        // A sync/reload/locate is a refresh point: the folder flags re-probe
        // on the next snapshot (and again when the job finishes).
        self.folder_dirs.invalidate();
        if self.io.is_some() || self.media_io.is_some() {
            return Err("a file operation is already running".into());
        }
        let context = editor.folder_job_context();
        let worker_job = job.clone();
        let rx = spawn_io("editroom-io-folders", move || {
            let result = context.plan(&worker_job);
            IoDone::FolderJob {
                job: worker_job,
                result: Box::new(result),
            }
        })?;
        self.media_io = Some(rx);
        Ok(())
    }

    fn stop_playback(&mut self) {
        if let Some(playback) = &self.playback {
            // Pause only: stop() seeks to zero, which triggers a decode for
            // a frame nobody will ever show. Dropping the player releases its
            // workers with the bounded shutdown.
            playback.pause();
        }
        self.playback = None;
        self.playing = false;
    }

    /// Pauses the player where it is and asks for that still frame.
    fn pause(&mut self) {
        if let Some(playback) = &self.playback {
            playback.pause();
            self.playhead = playback.position().as_secs_f64();
        }
        self.playing = false;
        self.frame_key = None;
    }

    fn start_playback(&mut self) {
        // Hot-read the `app.playFromSkimmer` switch on every play: on (the
        // default, as in Final Cut) playback starts from the skimmer, off
        // from the playhead (the original `EditorModel.play` /
        // `playFromSkimmerKey`).
        let from_skimmer = editroom_settings::Settings::current()
            .bool(editroom_settings::keys::app::PLAY_FROM_SKIMMER);
        self.start_playback_with(from_skimmer);
    }

    /// [`EditorBackend::start_playback`] with the `app.playFromSkimmer`
    /// decision passed in (tests drive both branches without touching the
    /// settings file). The skimmer is always cleared; any skim scrub snippet
    /// still sounding is stopped.
    fn start_playback_with(&mut self, play_from_skimmer: bool) {
        // Playing while skimming clears the skimmer: on plays from where the
        // skimmer is (the original's default), off stays on the playhead
        // (`engine.seek(to: playhead)`: the viewer returns to the playhead's
        // frame because the skimmer is gone).
        scrub::stop_scrub(self);
        if let Some(skim) = self.skim_time.take() {
            if play_from_skimmer {
                self.playhead = skim;
            }
            self.frame_key = None;
        }
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        let timeline = editor.timeline_snapshot();
        let duration = timeline.duration;
        if timeline.clips.is_empty() {
            self.status = Some("Nothing to play: add a clip to the timeline".into());
            return;
        }
        if self.playhead < 0.0 || (duration > 0.0 && self.playhead >= duration - 1e-6) {
            self.playhead = 0.0;
        }
        if self.playback.is_none() {
            if let Some(error) = &self.playback_error {
                // Opening failed before: report the cached error instead of
                // reopening (and spawning workers again) on every toggle.
                self.status = Some(error.clone());
                return;
            }
            // One open attempt. The player falls back to the system clock on
            // its own when no audio device is usable, so there is no second
            // silent attempt here.
            match Playback::open(editor.project(), PlayerOptions::default()) {
                Ok(playback) => {
                    self.playback = Some(playback);
                    self.synced_revision = editor.revision();
                    self.cache.play = None;
                }
                Err(error) => {
                    let msg = format!("Playback unavailable: {error}");
                    eprintln!("editroom-app: {msg}");
                    self.status = Some(msg.clone());
                    self.playback_error = Some(msg);
                    return;
                }
            }
        }
        if let Some(playback) = self.playback.as_mut() {
            if self.synced_revision != editor.revision() {
                if let Err(error) = playback.sync_timeline(editor.project()) {
                    let msg = format!("Playback sync failed: {error}");
                    eprintln!("editroom-app: {msg}");
                    self.status = Some(msg);
                    return;
                }
                self.synced_revision = editor.revision();
            }
            let start = secs_duration(self.playhead.max(0.0));
            playback.seek(start);
            match playback.play() {
                Ok(()) => {
                    self.playing = true;
                    self.play_started = self.playhead;
                    self.status = None;
                }
                Err(error) => {
                    let msg = format!("Playback failed to start: {error}");
                    eprintln!("editroom-app: {msg}");
                    self.status = Some(msg);
                }
            }
        }
    }

    /// Stops the player, cancels any export and drops the editor (its drop
    /// joins the worker pool and an in-flight export within its budget).
    /// Running search/caption analysis is cancelled too: dropping the jobs
    /// fires their [`editroom_analysis::CancelToken`], which kills a
    /// whisper/tagger child that is already running within milliseconds
    /// (issue 15) instead of leaving it until `analysis.whisperTimeoutSecs`.
    pub fn shutdown(&mut self) {
        self.playing = false;
        if let Some(playback) = &self.playback {
            playback.pause();
        }
        self.playback = None;
        self.export = None;
        if let Some(audio) = self.scrub.take() {
            audio.stop();
        }
        if let Some(mut worker) = self.preview.take() {
            worker.shutdown();
        }
        if let Some(job) = self.composed_export.take() {
            job.shutdown(Duration::from_secs(2));
        }
        // Dropping these jobs cancels their workers and any running child.
        self.search_job = None;
        self.captions = captions::CaptionState::default();
        if let Some(editor) = self.editor.take() {
            drop_editor_in_background(editor);
        }
        // Dropping the receivers discards any worker result still in flight
        // (the worker finishes its current job and exits).
        self.io = None;
        self.media_io = None;
    }

    /// Reads the session into the window's view models; also the per-frame
    /// tick (poll jobs, issue missing requests, advance playback).
    fn refresh(&mut self) -> WorkspaceView {
        self.poll_io();
        wave1::poll_magic_check(self);
        // Hot-reloaded switch: when audio scrubbing is turned off (in the
        // Settings panel or in the file), close the output stream instead of
        // keeping the audio device open for the rest of the session.
        if self.scrub.is_some()
            && !editroom_settings::Settings::current()
                .bool(editroom_settings::keys::app::AUDIO_SCRUBBING)
        {
            if let Some(audio) = self.scrub.take() {
                audio.stop();
            }
            self.scrub_status = "off".to_string();
        }
        let Some(editor) = self.editor.as_mut() else {
            return empty_view();
        };
        let arrived = editor.poll_jobs();
        let _ = arrived;

        // A failed background job (decode / probe) is reported once per new
        // message, logged to stderr and counted so capture refuses success.
        match editor.last_job_error() {
            Some(error) => {
                let msg = format!("{}: {}", error.request, error.error);
                if self.seen_job_error.as_deref() != Some(msg.as_str()) {
                    eprintln!("editroom-app: background job failed: {msg}");
                    self.seen_job_error = Some(msg.clone());
                    self.failures += 1;
                    self.status = Some(msg);
                }
            }
            None => self.seen_job_error = None,
        }

        // Keep the player on the current cut.
        if self.playing && self.synced_revision != editor.revision() {
            if let Some(playback) = self.playback.as_mut()
                && let Err(error) = playback.sync_timeline(editor.project())
            {
                let msg = format!("Playback sync failed: {error}");
                eprintln!("editroom-app: {msg}");
                self.status = Some(msg);
            }
            self.synced_revision = editor.revision();
        }

        let timeline = editor.timeline_snapshot();
        let duration = timeline.duration;
        let (project_width, project_height, project_fps, in_point, out_point) = {
            let project = editor.project();
            (
                project.width,
                project.height,
                project.fps,
                project.in_point,
                project.out_point,
            )
        };
        // Linked folders (in stored order; missing ones flagged) and each
        // track's duck target / amount, read while the editor is borrowed.
        // The `is_dir` answer comes from the cache: a folder-set change
        // invalidates it here, and folder jobs invalidate it explicitly, so
        // this per-frame snapshot does no filesystem work in the steady state.
        let folder_paths: Vec<String> = editor
            .project()
            .folders
            .as_ref()
            .map(|list| list.iter().map(|folder| folder.path.clone()).collect())
            .unwrap_or_default();
        if folder_paths != self.folder_list {
            self.folder_dirs.invalidate();
            self.folder_list = folder_paths;
        }
        let project_folders: Vec<FolderView> = editor
            .project()
            .folders
            .as_ref()
            .map(|list| {
                list.iter()
                    .map(|folder| FolderView {
                        path: folder.path.clone(),
                        name: folder.name(),
                        missing: !self.folder_dirs.is_dir(&folder.path),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let project_track_info: HashMap<TrackId, (Option<TrackId>, f64)> = editor
            .project()
            .video_tracks
            .iter()
            .chain(&editor.project().audio_tracks)
            .map(|track| (track.id, (track.duck_under, track.duck_db)))
            .collect();
        // Clips per asset, counting a linked video/sound pair as one (the
        // delete confirmation's clip count).
        let mut used_groups: HashMap<AssetId, HashSet<EditorClipId>> = HashMap::new();
        for row in &timeline.clips {
            if let Some(asset) = row.asset {
                used_groups
                    .entry(asset)
                    .or_default()
                    .insert(row.link.unwrap_or(row.id));
            }
        }
        retain_existing(&timeline, &mut self.selection);

        // Offline items and cache pruning follow the project revision (open,
        // import, edit, relink, undo): the mapping is the editor's own
        // missing_assets() view, and caches of clips/assets that disappeared
        // are dropped instead of kept forever.
        let revision = editor.revision();
        if self.offline_revision != Some(revision) {
            self.offline = editor.missing_assets().into_iter().collect();
            let live_clips: HashSet<EditorClipId> = timeline.clips.iter().map(|c| c.id).collect();
            let live_assets: HashSet<AssetId> =
                editor.project().assets.iter().map(|a| a.id).collect();
            let live_markers: HashSet<EditorMarkerId> =
                timeline.markers.iter().map(|m| m.id).collect();
            let live_tracks: HashSet<TrackId> = timeline.tracks.iter().map(|t| t.id).collect();
            self.cache.prune(&live_clips, &live_assets);
            self.ids
                .prune(&live_clips, &live_assets, &live_markers, &live_tracks);
            self.offline_revision = Some(revision);
        }

        // Ask for what is visible but not cached yet. Every request is a
        // cheap no-op when cached, in flight or not applicable.
        let need_thumbs: Vec<AssetId> = editor
            .library()
            .iter()
            .filter(|item| item.thumb.is_none() && item.asset.kind != MediaKind::Audio)
            .map(|item| item.asset.id)
            .collect();
        for asset in need_thumbs {
            editor.request_thumbnail(asset, editroom_editor::visuals::THUMBNAIL_WIDTH);
        }
        for clip in &timeline.clips {
            editor.request_filmstrip(clip.id, FILM_FRAMES, FILM_HEIGHT);
            editor.request_waveform(clip.id, WAVE_PPS);
        }

        // Playback progression: follow the player's clock and stop (or loop)
        // at the end of the cut.
        if self.playing {
            let mut stop = false;
            let mut restart = false;
            match self.playback.as_ref() {
                Some(playback) => {
                    if playback.is_playing() {
                        self.playhead = playback.position().as_secs_f64();
                        if !self.loop_on && duration > 0.0 && self.playhead >= duration {
                            self.playhead = duration;
                            stop = true;
                        }
                    } else {
                        let pos = playback.position().as_secs_f64();
                        if self.loop_on && duration > 0.0 && pos >= duration - 0.1 {
                            restart = true;
                        } else {
                            stop = true;
                            self.playhead = if duration > 0.0 {
                                pos.clamp(0.0, duration)
                            } else {
                                0.0
                            };
                        }
                    }
                }
                None => stop = true,
            }
            if restart {
                if let Some(playback) = self.playback.as_ref() {
                    playback.seek(Duration::ZERO);
                    if let Err(error) = playback.play() {
                        let msg = format!("Playback failed to restart: {error}");
                        eprintln!("editroom-app: {msg}");
                        self.status = Some(msg);
                        playback.pause();
                        self.playing = false;
                        self.frame_key = None;
                    }
                }
                self.playhead = 0.0;
                self.play_started = 0.0;
            } else if stop {
                if let Some(playback) = self.playback.as_ref() {
                    playback.pause();
                }
                self.playing = false;
                self.frame_key = None;
            }
        }
        if !self.playing {
            let shown = self.skim_time.unwrap_or(self.playhead);
            let key = (editor.revision(), shown.to_bits());
            if self.frame_key != Some(key) {
                editor.request_frame(shown);
                self.frame_key = Some(key);
            }
        }

        // Library: real probes, real durations and sizes, real posters.
        let mut library = Vec::new();
        for item in editor.library() {
            let view_id = self.ids.asset_view_id(item.asset.id);
            let thumb = match &item.thumb {
                Some(frame) => {
                    self.cache
                        .thumb(item.asset.id, &item.asset.path, frame, &mut self.failures)
                }
                None => None,
            };
            let kind = match item.asset.kind {
                MediaKind::Video => LibraryKind::Video,
                MediaKind::Audio => LibraryKind::Audio,
                MediaKind::Image => LibraryKind::Image,
            };
            let matches_sequence = item.asset.kind == MediaKind::Video
                && item.asset.width == i64::from(project_width)
                && item.asset.height == i64::from(project_height)
                && editroom_editor::standard_fps(item.asset.fps) == project_fps;
            library.push(LibraryItemView {
                id: view_id,
                name: item.asset.name.clone(),
                duration: item.asset.duration,
                width: item.asset.width.max(0) as u32,
                height: item.asset.height.max(0) as u32,
                audio_only: item.asset.kind == MediaKind::Audio,
                kind,
                path: item.asset.path.clone(),
                matches_sequence,
                used_clips: used_groups
                    .get(&item.asset.id)
                    .map(|groups| groups.len())
                    .unwrap_or(0),
                offline: self.offline.contains(&item.asset.id),
                selected: self.library_selected == Some(item.asset.id),
                thumb,
                scrub: None,
            });
        }

        // Tracks, top to bottom (Vn … V1, A1 … An) as the snapshot gives them.
        let track_pos: HashMap<TrackId, usize> = timeline
            .tracks
            .iter()
            .enumerate()
            .map(|(i, track)| (track.id, i))
            .collect();
        let track_view_ids: HashMap<TrackId, ViewTrackId> = timeline
            .tracks
            .iter()
            .map(|track| (track.id, self.ids.track_view_id(track.id)))
            .collect();
        let tracks: Vec<TrackView> = timeline
            .tracks
            .iter()
            .map(|track| {
                let kind = match track.kind {
                    ProjectTrackKind::Video => TrackKind::Video,
                    ProjectTrackKind::Audio => TrackKind::Audio,
                };
                let label = format!(
                    "{}{}",
                    if kind == TrackKind::Video { "V" } else { "A" },
                    track.index + 1
                );
                let (duck_under_id, duck_db) = project_track_info
                    .get(&track.id)
                    .copied()
                    .unwrap_or((None, -12.0));
                let duck_under = duck_under_id.and_then(|id| track_view_ids.get(&id).copied());
                TrackView {
                    id: track_view_ids[&track.id],
                    kind,
                    label,
                    name: (!track.name.is_empty()).then(|| track.name.clone()),
                    hidden: track.hidden,
                    locked: track.locked,
                    muted: track.muted,
                    solo: track.solo,
                    gain_db: track.gain_db as f32,
                    duck_under,
                    duck_db: duck_db as f32,
                    ducks_under: duck_under.is_some(),
                }
            })
            .collect();

        // Clips, with their filmstrips / waveforms from the editor's caches.
        let mut clips = Vec::with_capacity(timeline.clips.len());
        for row in &timeline.clips {
            let view_id = self.ids.clip_view_id(row.id);
            let mut linked_view = None;
            if let Some(link) = row.link {
                for other in &timeline.clips {
                    if other.id != row.id && other.link == Some(link) {
                        linked_view = Some(self.ids.clip_view_id(other.id));
                        break;
                    }
                }
            }
            let offline = row
                .asset
                .map(|asset| {
                    self.offline.contains(&asset) || editor.project().asset(asset).is_none()
                })
                .unwrap_or(false);
            let source = row.asset.map(|asset| self.ids.asset_view_id(asset));
            let track = track_pos.get(&row.track).copied().unwrap_or(0);
            let kind = match row.kind {
                ProjectClipKind::Audio => ClipKind::Audio,
                ProjectClipKind::Text => ClipKind::Text,
                _ => ClipKind::Video,
            };
            let speed_percent = if (row.speed - 1.0).abs() > 1e-9 && row.speed > 0.0 {
                Some((row.speed * 100.0).round().max(1.0) as u32)
            } else {
                None
            };

            let visuals = editor.clip_visuals(row.id);
            let key = clip_visual_key(editor, row);
            let mut tile_w = 48.0 * 16.0 / 9.0;
            let mut film_tiles: Option<FilmFrames> = None;
            if let Some(strip) = visuals.filmstrip {
                let (frames, width) =
                    self.cache
                        .strip(row.id, key.clone(), strip, &mut self.failures, &row.name);
                film_tiles = Some(frames);
                tile_w = width;
            }
            let mut waveform = None;
            if let Some(wave) = visuals.waveform {
                waveform = Some(self.cache.wave(row.id, key, wave));
            }

            let mut view = ClipView {
                id: view_id,
                track,
                kind,
                name: row.name.clone(),
                note: None,
                start: row.start,
                duration: row.duration,
                speed_percent,
                transition_in: None,
                gain_db: row.gain_db as f32,
                fade_in: row.fade_in as f32,
                fade_out: row.fade_out as f32,
                offline,
                graded: false,
                tile_w,
                selected: self.selection.contains(&row.id),
                linked: linked_view,
                source,
                film_tiles,
                waveform,
                title_text: None,
                transition_kind: None,
                freeze: false,
                reversed: false,
                text_string: None,
                fade_in_curve: "linear",
                fade_out_curve: "linear",
                linked_selected: false,
                ramp: false,
            };
            wave1::fill_clip_extras(editor, row.id, &self.selection, &mut view);
            clips.push(view);
        }

        let mut markers = Vec::with_capacity(timeline.markers.len());
        for marker in &timeline.markers {
            markers.push(MarkerView {
                id: self.ids.marker_view_id(marker.id),
                time: marker.time,
                name: marker.name.clone(),
                color: marker_color(marker.tint),
                tint: marker_tint_index(marker.tint),
            });
        }

        // The viewer picture: the player's frame while playing, the editor's
        // still frame when paused (or the skimmer's frame while skimming).
        let shown_time = self.skim_time.unwrap_or(self.playhead);
        let mut frame_image: Option<std::sync::Arc<RenderImage>> = None;
        if self.playing {
            if let Some(playback) = self.playback.as_ref() {
                frame_image = convert_playback_frame(&mut self.cache, &mut self.failures, playback);
            }
        } else if let Some(still) = editor
            .frame()
            .filter(|still| still_matches_playhead(still.t, shown_time))
        {
            frame_image = self.cache.still(still, &mut self.failures);
        } else if let Some(playback) = self.playback.as_ref() {
            // Paused just now (or a still is still decoding): keep the
            // player's last decoded frame on screen instead of an older
            // Editor still frame from another playhead.
            frame_image = convert_playback_frame(&mut self.cache, &mut self.failures, playback);
        }

        // Readiness for the offscreen capture.
        let pending = editor.pending_jobs();
        let has_video = timeline
            .clips
            .iter()
            .any(|clip| clip.kind != ProjectClipKind::Audio && clip.asset.is_some());
        let ready = if self.playing {
            let running = self
                .playback
                .as_ref()
                .is_some_and(|playback| playback.is_playing());
            let frame_ok = !has_video || frame_image.is_some();
            pending == 0
                && self.io.is_none()
                && self.media_io.is_none()
                && running
                && frame_ok
                && self.playhead > self.play_started + 0.02
        } else {
            pending == 0 && self.io.is_none() && self.media_io.is_none()
        };

        let mut inspector = inspector_state(&clips, &tracks);
        inspector.detail = wave1::inspector_detail(
            editor,
            &self.ids,
            &self.selection,
            self.playhead,
            &timeline,
            &clips,
            &tracks,
        );

        let search_items: Vec<(AssetId, String, String, MediaKind, f64, bool)> = editor
            .library()
            .iter()
            .map(|item| {
                (
                    item.asset.id,
                    item.asset.name.clone(),
                    item.asset.url().to_string(),
                    item.asset.kind,
                    item.asset.duration,
                    item.asset.has_audio,
                )
            })
            .collect();
        let command_ctx = CommandContext {
            playhead: self.playhead,
            selection: self.selection.clone(),
            pointer: None,
        };
        let command_enabled = wave1::command_enabled_map(editor, &command_ctx);
        let revision_now = editor.revision();
        let project_name = editor.title().to_string();
        let saved = !editor.is_dirty();
        let is_empty = clips.is_empty();
        let fps = timeline.fps;

        // Everything that needed the editor borrow is collected; the Wave-1
        // helpers below run on the backend's own fields. Captions refresh
        // first: the composited preview needs the newly laid-out blocks.
        captions::refresh_captions(self, revision_now);
        let composed = wave1::composed_preview(self);
        if let Some((Some(image), _)) = &composed {
            frame_image = Some(image.clone());
        }
        let composed_ready = match &composed {
            Some((_, ready)) => *ready,
            None => true,
        };
        let ready = ready && composed_ready;
        search::refresh_search(self, &search_items, revision_now);
        wave1::ensure_provider_statuses(self);
        wave1::ensure_magic_localized(self);

        let export = if let Some(job) = &self.composed_export {
            let phase = match job.result() {
                None => ExportPhase::Running,
                Some(Ok(summary)) => ExportPhase::Done(summary.message()),
                Some(Err(error)) => ExportPhase::Failed(error.clone()),
            };
            Some(ExportView {
                output: job.output().display().to_string(),
                progress: job.progress(),
                phase,
            })
        } else {
            self.export.as_ref().map(|job| {
                let phase = match job.result() {
                    None => ExportPhase::Running,
                    Some(Ok(report)) => {
                        ExportPhase::Done(format!("Done in {:.2}s", report.elapsed.as_secs_f64()))
                    }
                    Some(Err(error)) => ExportPhase::Failed(error.to_string()),
                };
                ExportView {
                    output: job.output().display().to_string(),
                    progress: job.progress(),
                    phase,
                }
            })
        };

        WorkspaceView {
            project_name,
            saved,
            editable: true,
            empty: is_empty,
            project_width,
            project_height,
            in_point,
            out_point,
            ready,
            decode_failures: self.failures,
            library,
            folders: project_folders,
            timeline: TimelineView {
                tracks,
                clips,
                markers,
                duration,
            },
            transport: TransportState {
                position: self.playhead,
                duration,
                fps,
                playing: self.playing,
                frame: frame_image,
                overlay_text: None,
                loop_on: self.loop_on,
            },
            inspector,
            export,
            status: self.status.clone(),
            command_enabled,
            player_stats: wave1::player_stats(self),
            search: self.search.clone(),
            magic: self.magic.clone(),
            captions: captions::captions_view(self),
        }
    }
}

impl Drop for EditorBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Backend for EditorBackend {
    fn snapshot(&mut self) -> WorkspaceView {
        self.refresh()
    }

    fn seek(&mut self, to: f64) {
        let duration = self
            .editor
            .as_ref()
            .map(|editor| editor.project().duration().max(0.0))
            .unwrap_or(0.0);
        let target = to.clamp(0.0, duration);
        self.playhead = target;
        if self.skim_time.take().is_some() {
            // A seek ends skimming; its scrub snippet must stop with it.
            scrub::stop_scrub(self);
        }
        if self.playing {
            if let Some(playback) = &self.playback {
                playback.seek(secs_duration(target));
            }
        } else {
            self.frame_key = None;
        }
    }

    fn toggle_play(&mut self) {
        if self.playing {
            self.pause();
        } else {
            self.start_playback();
        }
    }

    fn start_playback(&mut self) {
        // The inherent `start_playback` reads and clears the skimmer itself.
        self.start_playback();
    }

    fn set_skim(&mut self, to: Option<f64>) {
        let duration = self
            .editor
            .as_ref()
            .map(|editor| editor.project().duration().max(0.0))
            .unwrap_or(0.0);
        let next = to.map(|t| {
            if t.is_finite() {
                t.clamp(0.0, duration)
            } else {
                0.0
            }
        });
        if self.skim_time != next {
            self.skim_time = next;
            self.frame_key = None;
        }
    }

    fn is_playing(&self) -> bool {
        self.playing
    }

    fn toggle_loop(&mut self) {
        self.loop_on = !self.loop_on;
    }
    fn scrub_audio(&mut self, at: f64) {
        scrub::scrub_audio(self, at);
    }

    fn stop_scrub(&mut self) {
        scrub::stop_scrub(self);
    }

    fn import(&mut self, paths: &[PathBuf]) -> Result<(), String> {
        let Some(editor) = self.editor.as_ref() else {
            return Err("no project is open".into());
        };
        // A document operation (open/save) is in flight: refuse, like the
        // folder jobs do, so an import can never land on another session.
        if self.io.is_some() || self.media_io.is_some() {
            return Err("a file operation is already running".into());
        }
        // Files already in the library are not probed again.
        let known: HashSet<String> = editor
            .project()
            .assets
            .iter()
            .map(|asset| asset.path.clone())
            .collect();
        let paths = paths.to_vec();
        // Scanning folders and probing (ffprobe) runs here, on a worker
        // thread; the results are applied to the Editor on the UI thread in
        // refresh().
        let rx = spawn_io("editroom-io-import", move || {
            let scan = editroom_editor::scan_import_paths(&paths, &known);
            IoDone::Import { scan }
        })?;
        self.media_io = Some(rx);
        self.status = Some("Importing…".into());
        Ok(())
    }

    fn append_asset(&mut self, library_id: LibraryItemId) -> Result<(), String> {
        let Some(asset) = self.ids.asset_by_view.get(&library_id).copied() else {
            return Err("unknown library item".into());
        };
        let Some(editor) = self.editor.as_mut() else {
            return Err("no project is open".into());
        };
        let created = editor
            .append_to_timeline(&[asset], editroom_editor::TimelineTarget::default())
            .map_err(|error| error.to_string())?;
        self.selection = created;
        self.library_selected = Some(asset);
        self.status = None;
        Ok(())
    }

    fn shutdown(&mut self) {
        EditorBackend::shutdown(self);
    }

    fn split_at(&mut self, at: f64) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if let Err(error) = editor.split_at(at, &self.selection) {
            eprintln!("editroom-app: split failed: {error}");
            self.status = Some(format!("Split failed: {error}"));
        }
    }

    fn split_clip(&mut self, clip: EditorClipId, at: f64) -> Result<(), String> {
        let Some(editor) = self.editor.as_mut() else {
            return Err("no project is open".into());
        };
        editor
            .split(clip, at)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn trim(&mut self, id: EditorClipId, edge: Edge, to: f64) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if let Err(error) = editor.trim(id, edge, to) {
            eprintln!("editroom-app: trim failed: {error}");
            self.status = Some(format!("Trim failed: {error}"));
        }
    }

    fn trim_group(&mut self, clips: &[EditorClipId], edge: Edge, to: f64) -> Result<(), String> {
        let Some(editor) = self.editor.as_mut() else {
            return Err("no project is open".into());
        };
        editor.trim_group(clips, edge, to).map_err(|error| {
            eprintln!("editroom-app: trim failed: {error}");
            error.to_string()
        })
    }

    fn delete(&mut self, ids: &[EditorClipId], ripple: bool) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if let Err(error) = editor.delete(ids, ripple) {
            eprintln!("editroom-app: delete failed: {error}");
            self.status = Some(format!("Delete failed: {error}"));
        }
    }

    fn undo(&mut self) {
        if let Some(editor) = self.editor.as_mut() {
            editor.undo();
        }
    }

    fn redo(&mut self) {
        if let Some(editor) = self.editor.as_mut() {
            editor.redo();
        }
    }

    fn add_marker(&mut self, at: f64) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if let Err(error) = editor.add_marker(at, "") {
            eprintln!("editroom-app: add marker failed: {error}");
            self.status = Some(format!("Marker: {error}"));
        }
    }

    fn set_track_switch(
        &mut self,
        track: ViewTrackId,
        switch: editroom_editor::TrackSwitch,
        on: bool,
    ) -> Result<(), String> {
        let editor = self
            .editor
            .as_mut()
            .ok_or_else(|| "no project is open".to_string())?;
        let track_id = self
            .ids
            .track_by_view
            .get(&track)
            .copied()
            .ok_or_else(|| format!("unknown track {track}"))?;
        editor
            .set_track_switch(track_id, switch, on)
            .map_err(|error| error.to_string())
    }

    fn set_track_gain(&mut self, track: ViewTrackId, db: f64) -> Result<(), String> {
        let editor = self
            .editor
            .as_mut()
            .ok_or_else(|| "no project is open".to_string())?;
        let track_id = self
            .ids
            .track_by_view
            .get(&track)
            .copied()
            .ok_or_else(|| format!("unknown track {track}"))?;
        if let Some(found) = editor.project().track(track_id)
            && found.kind != ProjectTrackKind::Audio
        {
            return Err(format!(
                "unsupported: track gain applies to audio tracks only; track {track_id} is a {} track",
                found.kind
            ));
        }
        editor
            .set_track_gain(track_id, db)
            .map_err(|error| error.to_string())
    }

    fn set_fade(&mut self, clip: EditorClipId, fade_in: f64, fade_out: f64) -> Result<(), String> {
        let editor = self
            .editor
            .as_mut()
            .ok_or_else(|| "no project is open".to_string())?;
        editor
            .set_fade(clip, fade_in, fade_out, None, None)
            .map_err(|error| error.to_string())
    }

    fn set_clip_gain(&mut self, clip: EditorClipId, db: f64) -> Result<(), String> {
        let editor = self
            .editor
            .as_mut()
            .ok_or_else(|| "no project is open".to_string())?;
        editor
            .set_clip_gain(clip, db)
            .map_err(|error| error.to_string())
    }

    fn clip_view_id(&self, clip: EditorClipId) -> Option<u64> {
        self.ids.view_by_clip.get(&clip).copied()
    }

    fn is_editable(&self) -> bool {
        self.editor.is_some()
    }

    fn is_dirty(&self) -> bool {
        self.editor.as_ref().is_some_and(Editor::is_dirty)
    }

    fn timeline(&self) -> Option<TimelineSnapshot> {
        self.editor.as_ref().map(Editor::timeline_snapshot)
    }

    fn selection(&self) -> Vec<EditorClipId> {
        self.selection.clone()
    }

    fn set_selection(&mut self, ids: Vec<EditorClipId>) {
        self.selection = ids;
    }

    fn clear_selection(&mut self) {
        self.selection.clear();
    }

    fn apply_click(&mut self, clip: EditorClipId, extend: bool) {
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        let timeline = editor.timeline_snapshot();
        apply_click(&timeline, clip, extend, &mut self.selection);
    }

    fn delete_marker(&mut self, marker: EditorMarkerId) -> Result<(), String> {
        let Some(editor) = self.editor.as_mut() else {
            return Err("no project is open".into());
        };
        editor.delete_marker(marker);
        Ok(())
    }

    fn rename_marker(&mut self, marker: EditorMarkerId, name: &str) -> Result<(), String> {
        let Some(editor) = self.editor.as_mut() else {
            return Err("no project is open".into());
        };
        editor.rename_marker(marker, name);
        Ok(())
    }

    fn set_marker_tint(&mut self, marker: EditorMarkerId, tint: u8) -> Result<(), String> {
        let Some(editor) = self.editor.as_mut() else {
            return Err("no project is open".into());
        };
        let tint =
            marker_tint_from_index(tint).ok_or_else(|| format!("unknown marker tint {tint}"))?;
        editor.set_marker_tint(marker, tint);
        Ok(())
    }

    fn move_marker(&mut self, marker: EditorMarkerId, time: f64) -> Result<(), String> {
        let Some(editor) = self.editor.as_mut() else {
            return Err("no project is open".into());
        };
        editor
            .move_marker(marker, time)
            .map_err(|error| error.to_string())
    }

    fn end_live_edit(&mut self) {
        if let Some(editor) = self.editor.as_mut() {
            editor.end_live_edit();
        }
    }

    fn discard_live_edit(&mut self) {
        if let Some(editor) = self.editor.as_mut() {
            editor.discard_live_edit();
        }
    }

    fn marker_id(&self, view: u64) -> Option<EditorMarkerId> {
        self.ids.marker_by_view.get(&view).copied()
    }

    fn marker_view_id(&self, id: EditorMarkerId) -> Option<u64> {
        self.ids.view_by_marker.get(&id).copied()
    }

    fn run_command(
        &mut self,
        id: &'static str,
        context: &CommandContext,
    ) -> Result<CommandOutcome, String> {
        let Some(editor) = self.editor.as_mut() else {
            return Err("commands need an open project (New ⌘N or Open ⌘O)".into());
        };
        let Some(spec) = commands::find(editroom_editor::CommandId(id)) else {
            return Err(format!("unknown command {id:?}"));
        };
        if !(spec.enabled)(editor, context) {
            return Ok(CommandOutcome::none());
        }
        (spec.run)(editor, context).map_err(|error| error.to_string())
    }

    fn open(&mut self, path: &Path) -> Result<(), String> {
        // Opening replaces the whole session: wait until any document
        // operation and any folder/import worker of the old session is done
        // (a save may run alongside a media worker, but not an open).
        if self.io.is_some() || self.media_io.is_some() {
            return Err("a file operation is already running".into());
        }
        let path = path.to_path_buf();
        // Reading/parsing the .room file happens on a worker thread; the new
        // Editor is installed on the UI thread in refresh().
        let rx = spawn_io("editroom-io-open", {
            let path = path.clone();
            move || {
                let result = Editor::open(&path)
                    .map_err(|error| format!("cannot open {}: {error}", path.display()));
                IoDone::Open {
                    path,
                    result: Box::new(result),
                }
            }
        })?;
        self.io = Some(rx);
        self.status = Some(format!("Opening {}…", path.display()));
        Ok(())
    }

    fn new_project(&mut self) -> Result<(), String> {
        if self.io.is_some() || self.media_io.is_some() {
            return Err("a file operation is already running".into());
        }
        self.reset_with(Editor::empty());
        Ok(())
    }

    fn save_to(&mut self, path: Option<&Path>) -> Result<PathBuf, String> {
        // Only another document operation blocks a save: an import or folder
        // worker in `media_io` carries on while the project is written (a
        // folder change applied meanwhile moves the revision, so
        // `finish_save` keeps that change and leaves the project dirty).
        if self.io.is_some() {
            return Err("a file operation is already running".into());
        }
        let Some(editor) = self.editor.as_ref() else {
            return Err("no project is open".into());
        };
        let target = match path {
            Some(path) => path.to_path_buf(),
            None => editor
                .project_path()
                .map(Path::to_path_buf)
                .ok_or_else(|| "the project has no file yet: use Save As".to_string())?,
        };
        // Prepare on the UI thread (cheap clone + path checks), then write,
        // fsync and rename on a worker thread so the window does not freeze.
        let prepared = editor
            .prepare_save(&target)
            .map_err(|error| format!("cannot save {}: {error}", target.display()))?;
        // Report the resolved target (a relative Save As path lands beside
        // the project file or in the home folder, not in the process cwd).
        let resolved = prepared.path().to_path_buf();
        let rx = spawn_io("editroom-io-save", move || {
            let path = prepared.path().to_path_buf();
            let result = prepared
                .write()
                .map_err(|error| format!("cannot save {}: {error}", path.display()));
            IoDone::Save {
                path,
                result: Box::new(result),
            }
        })?;
        self.io = Some(rx);
        self.status = Some(format!("Saving {}…", resolved.display()));
        Ok(resolved)
    }

    fn take_events(&mut self) -> Vec<BackendEvent> {
        std::mem::take(&mut self.events)
    }

    fn project_path(&self) -> Option<PathBuf> {
        self.editor
            .as_ref()
            .and_then(|editor| editor.project_path().map(Path::to_path_buf))
    }

    fn default_export_path(&self) -> Option<PathBuf> {
        let editor = self.editor.as_ref()?;
        Some(cli::default_export_path(
            editor.project_path(),
            editor.title(),
        ))
    }

    fn reveal_asset(&mut self, asset: AssetId) -> bool {
        if self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.project().asset(asset).is_some())
        {
            self.library_selected = Some(asset);
            true
        } else {
            false
        }
    }

    fn start_export_with(&mut self, output: PathBuf, overwrite: bool) -> Result<(), String> {
        let Some(editor) = self.editor.as_mut() else {
            return Err("no project is open".into());
        };
        let job = editor
            .start_export_with(output, overwrite)
            .map_err(|error| error.to_string())?;
        self.export = Some(job);
        self.status = None;
        Ok(())
    }

    fn cancel_export(&mut self) {
        if let Some(job) = &self.export {
            job.cancel();
        }
        wave1::cancel_export(self);
    }

    fn cut_to_beats(&mut self) -> Result<String, String> {
        use editroom_project::ClipKind;
        let Some(editor) = self.editor.as_mut() else {
            return Err("Cut to Beat needs an open project".into());
        };
        let selection = self.selection.clone();
        if selection.is_empty() {
            return Err("Select an audio clip to cut to its beats".into());
        }
        // The first selected sound clip provides the beats; its linked
        // partners are cut with it by Editor::cut_to_beats.
        let source = {
            let project = editor.project();
            let clip = selection
                .iter()
                .filter_map(|id| project.clip(*id))
                .find(|clip| clip.kind == ClipKind::Audio)
                .ok_or_else(|| "Select an audio clip (A1/A2) to cut to its beats".to_string())?;
            let asset = clip
                .asset_id
                .and_then(|id| project.asset(id))
                .ok_or_else(|| "The selected sound clip has no media file".to_string())?;
            let speed = if clip.speed > 0.0 { clip.speed } else { 1.0 };
            (
                std::path::PathBuf::from(asset.url()),
                clip.start,
                clip.end(),
                clip.source_start.max(0.0),
                clip.source_start.max(0.0) + clip.duration * speed,
                speed,
            )
        };
        let (path, start, end, from, to, speed) = source;
        if to <= from {
            return Err("The selected clip is too short to analyse".into());
        }
        let pcm = editroom_media::decode_audio_stereo(
            &path,
            std::time::Duration::from_secs_f64(from),
            std::time::Duration::from_secs_f64(to),
            48_000,
        )
        .map_err(|error| format!("Cannot decode the clip's audio: {error}"))?;
        let mono: Vec<f32> = pcm
            .samples
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| (pair[0] + pair[1]) * 0.5)
            .collect();
        let analysis = editroom_audio::detect_beats(&mono, f64::from(pcm.sample_rate))
            .ok_or_else(|| "No steady beat found in the selected clip".to_string())?;
        let beats: Vec<f64> = analysis
            .beats
            .iter()
            .map(|beat| start + beat / speed)
            .filter(|time| *time > start + 0.01 && *time < end - 0.01)
            .collect();
        if beats.is_empty() {
            return Err("No beat fell inside the selected clip".into());
        }
        let cuts = editor
            .cut_to_beats(&selection, &beats)
            .map_err(|error| error.to_string())?;
        Ok(format!(
            "Cut to Beat: {cuts} cut(s) at {} beat(s) ({:.0} BPM)",
            analysis.beats.len(),
            analysis.bpm
        ))
    }

    fn command_context(&self) -> CommandContext {
        CommandContext {
            playhead: self.playhead,
            selection: self.selection.clone(),
            pointer: None,
        }
    }

    fn command_enabled(&self, id: &'static str, context: &CommandContext) -> bool {
        let Some(editor) = self.editor.as_ref() else {
            return false;
        };
        commands::find(editroom_editor::CommandId(id))
            .map(|spec| (spec.enabled)(editor, context))
            .unwrap_or(false)
    }

    fn command_title(&self, id: &'static str, context: &CommandContext) -> String {
        match self.editor.as_ref() {
            Some(editor) => wave1::command_title(editor, id, &context.selection),
            None => commands::find(editroom_editor::CommandId(id))
                .map(|spec| spec.title.to_string())
                .unwrap_or_else(|| id.to_string()),
        }
    }

    fn captions_removing(&self, context: &CommandContext) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|editor| editor.all_captioned(&context.selection))
    }

    fn inspector_apply(
        &mut self,
        action: &crate::actions::InspectorAction,
    ) -> Result<String, String> {
        wave1::inspector_apply(self, action)
    }

    fn set_caption_style(&mut self, style: editroom_project::CaptionStyle) -> Result<(), String> {
        let editor = self
            .editor
            .as_mut()
            .ok_or_else(|| "no project is open".to_string())?;
        editor
            .set_caption_style(style)
            .map_err(|error| error.to_string())
    }

    fn reset_caption_style(&mut self) -> Result<(), String> {
        let editor = self
            .editor
            .as_mut()
            .ok_or_else(|| "no project is open".to_string())?;
        editor
            .reset_caption_style()
            .map_err(|error| error.to_string())
    }

    fn set_captions_hidden(&mut self, hidden: bool) -> Result<(), String> {
        let editor = self
            .editor
            .as_mut()
            .ok_or_else(|| "no project is open".to_string())?;
        editor
            .set_captions_hidden(hidden)
            .map_err(|error| error.to_string())
    }

    fn remove_caption_track(&mut self) -> Result<(), String> {
        let editor = self
            .editor
            .as_mut()
            .ok_or_else(|| "no project is open".to_string())?;
        editor
            .remove_caption_track()
            .map_err(|error| error.to_string())
    }

    fn remove_captions_from_clip(&mut self, clip_view_id: u64) -> Result<usize, String> {
        let clip = self
            .ids
            .clip_by_view
            .get(&clip_view_id)
            .copied()
            .ok_or_else(|| format!("unknown clip {clip_view_id}"))?;
        let editor = self
            .editor
            .as_mut()
            .ok_or_else(|| "no project is open".to_string())?;
        editor
            .remove_captions_from_clip(clip)
            .map_err(|error| error.to_string())
    }

    fn set_caption_text(&mut self, block_id: &str, text: &str) -> Result<(), String> {
        let block = captions::block_by_id(self, block_id)
            .ok_or_else(|| format!("no caption block {block_id:?}"))?;
        let editor = self
            .editor
            .as_mut()
            .ok_or_else(|| "no project is open".to_string())?;
        editor
            .set_caption_text(&block, text)
            .map_err(|error| error.to_string())
    }

    fn caption_block(&self, block_id: &str) -> Option<crate::view_model::CaptionBlockView> {
        captions::caption_block_view(self, block_id)
    }

    fn set_search(&mut self, query: &str) {
        self.search_query = query.to_string();
    }

    fn magic_plan(&mut self, prompt: &str) -> Result<(), String> {
        wave1::magic_plan(self, prompt)
    }

    fn magic_apply(&mut self) -> Result<(), String> {
        wave1::magic_apply(self)
    }

    fn magic_check_provider(&mut self, name: &str) -> Result<String, String> {
        wave1::magic_check_provider(self, name)
    }

    fn magic_cancel(&mut self) {
        wave1::magic_cancel(self);
    }

    fn remove_assets(&mut self, library_ids: &[LibraryItemId]) -> Result<usize, String> {
        let mut assets = Vec::with_capacity(library_ids.len());
        for id in library_ids {
            assets.push(
                self.ids
                    .asset_by_view
                    .get(id)
                    .copied()
                    .ok_or_else(|| format!("unknown library item {id}"))?,
            );
        }
        let editor = self
            .editor
            .as_mut()
            .ok_or_else(|| "no project is open".to_string())?;
        let removed = editor
            .remove_assets(&assets)
            .map_err(|error| error.to_string())?;
        if self
            .library_selected
            .is_some_and(|selected| assets.contains(&selected))
        {
            self.library_selected = None;
        }
        self.offline_revision = None;
        self.folder_dirs.invalidate();
        Ok(removed)
    }

    fn reload_assets(&mut self, library_ids: &[LibraryItemId]) -> Result<usize, String> {
        let mut assets = Vec::with_capacity(library_ids.len());
        for id in library_ids {
            assets.push(
                self.ids
                    .asset_by_view
                    .get(id)
                    .copied()
                    .ok_or_else(|| format!("unknown library item {id}"))?,
            );
        }
        let editor = self
            .editor
            .as_mut()
            .ok_or_else(|| "no project is open".to_string())?;
        let outcome = editor.reload_assets(&assets);
        self.offline_revision = None;
        if !outcome.failed.is_empty() {
            let messages: Vec<String> = outcome
                .failed
                .iter()
                .map(|(id, error)| {
                    let name = editor
                        .project()
                        .asset(*id)
                        .map(|asset| asset.name.clone())
                        .unwrap_or_else(|| id.to_string());
                    eprintln!("editroom-app: reload {name} failed: {error}");
                    format!("{name}: {error}")
                })
                .collect();
            let message = messages.join("; ");
            self.status = Some(message.clone());
            return Err(message);
        }
        // A successful reload drops the cached still frame, composed preview
        // and playback frame, and marks the search index stale, so the next
        // frame re-decodes from the file as it is now even when the probed
        // metadata did not change (original clears `sourcePreview`).
        self.reset_media_view();
        Ok(outcome.reloaded)
    }

    fn reload_folder(&mut self, folder: &str) -> Result<(), String> {
        self.start_folder_job(editroom_editor::FolderJob::Reload {
            folder: folder.to_string(),
        })
    }

    fn locate_folder(&mut self, old: &str, new: &Path) -> Result<(), String> {
        let new = std::path::absolute(new).unwrap_or_else(|_| new.to_path_buf());
        self.start_folder_job(editroom_editor::FolderJob::Locate {
            old: old.to_string(),
            new,
        })
    }

    fn sync_folders(&mut self) {
        if self.editor.is_none() || self.io.is_some() || self.media_io.is_some() {
            return;
        }
        // Always run the Sync job, even with no linked folders: its plan
        // also follows directly imported files renamed or moved on disk (by
        // bookmark) and adopts same-stem replacements (plan_sync steps 2/4),
        // and the job's completion is the refresh point for the folder
        // status / media view. A plan that changes nothing no longer commits
        // an open live edit (`Editor::apply_folder_plan`, issue 43).
        if let Err(error) = self.start_folder_job(editroom_editor::FolderJob::Sync) {
            eprintln!("editroom-app: folder sync not started: {error}");
        }
    }

    fn invalidate_folder_status(&mut self) {
        self.folder_dirs.invalidate();
    }

    fn remove_folder(&mut self, folder: &str) -> Result<usize, String> {
        let editor = self
            .editor
            .as_mut()
            .ok_or_else(|| "no project is open".to_string())?;
        let removed = editor
            .remove_folder(folder)
            .map_err(|error| error.to_string())?;
        if let Some(selected) = self.library_selected
            && editor.project().asset(selected).is_none()
        {
            self.library_selected = None;
        }
        self.offline_revision = None;
        self.folder_dirs.invalidate();
        Ok(removed)
    }

    fn match_sequence(&mut self, library_id: LibraryItemId) -> Result<(), String> {
        let asset = self
            .ids
            .asset_by_view
            .get(&library_id)
            .copied()
            .ok_or_else(|| "unknown library item".to_string())?;
        let editor = self
            .editor
            .as_mut()
            .ok_or_else(|| "no project is open".to_string())?;
        editor
            .match_sequence(asset)
            .map_err(|error| error.to_string())?;
        self.status = None;
        Ok(())
    }

    fn show_in_finder(&mut self, library_id: LibraryItemId) -> Result<(), String> {
        let asset = self
            .ids
            .asset_by_view
            .get(&library_id)
            .copied()
            .ok_or_else(|| "unknown library item".to_string())?;
        let editor = self
            .editor
            .as_ref()
            .ok_or_else(|| "no project is open".to_string())?;
        let path = editor
            .project()
            .asset(asset)
            .map(|asset| asset.path.clone())
            .ok_or_else(|| "unknown library item".to_string())?;
        let result = reveal::reveal(Path::new(&path));
        if let Err(message) = &result {
            self.status = Some(message.clone());
        }
        result
    }

    fn reveal_folder(&mut self, folder: &str) -> Result<(), String> {
        if self.editor.is_none() {
            return Err("no project is open".to_string());
        }
        let result = reveal::reveal(Path::new(folder));
        if let Err(message) = &result {
            self.status = Some(message.clone());
        }
        result
    }

    fn rename_track(&mut self, track: ViewTrackId, name: &str) -> Result<(), String> {
        let track_id = self
            .ids
            .track_by_view
            .get(&track)
            .copied()
            .ok_or_else(|| format!("unknown track {track}"))?;
        let editor = self
            .editor
            .as_mut()
            .ok_or_else(|| "no project is open".to_string())?;
        editor
            .rename_track(track_id, name)
            .map_err(|error| error.to_string())
    }

    fn remove_track(&mut self, track: ViewTrackId) -> Result<(), String> {
        let track_id = self
            .ids
            .track_by_view
            .get(&track)
            .copied()
            .ok_or_else(|| format!("unknown track {track}"))?;
        let editor = self
            .editor
            .as_mut()
            .ok_or_else(|| "no project is open".to_string())?;
        editor
            .remove_track(track_id)
            .map_err(|error| error.to_string())
    }

    fn set_duck(
        &mut self,
        track: ViewTrackId,
        under: Option<ViewTrackId>,
        amount: Option<f64>,
    ) -> Result<(), String> {
        let track_id = self
            .ids
            .track_by_view
            .get(&track)
            .copied()
            .ok_or_else(|| format!("unknown track {track}"))?;
        let under_id = match under {
            Some(view) => Some(
                *self
                    .ids
                    .track_by_view
                    .get(&view)
                    .ok_or_else(|| format!("unknown track {view}"))?,
            ),
            None => None,
        };
        let editor = self
            .editor
            .as_mut()
            .ok_or_else(|| "no project is open".to_string())?;
        let Some(found) = editor.project().track(track_id) else {
            return Err(format!("unknown track {track_id}"));
        };
        if found.kind != ProjectTrackKind::Audio {
            return Err(format!(
                "unsupported: ducking applies to audio tracks only; track {track_id} is a {} track",
                found.kind
            ));
        }
        if under_id == Some(track_id) {
            return Err("a track cannot duck under itself".to_string());
        }
        if let Some(voice) = under_id
            && editor
                .project()
                .track(voice)
                .is_none_or(|other| other.kind != ProjectTrackKind::Audio)
        {
            return Err(format!(
                "unsupported: a track ducks under an audio track only ({voice})"
            ));
        }
        editor
            .set_duck(track_id, under_id, amount)
            .map_err(|error| error.to_string())
    }

    fn relink(&mut self, library_id: LibraryItemId, path: &Path) -> Result<(), String> {
        wave1::relink(self, library_id, path).map(|_| ())
    }

    fn select_library(&mut self, library_id: LibraryItemId) {
        if let Some(asset) = self.ids.asset_by_view.get(&library_id).copied() {
            self.library_selected = Some(asset);
        }
    }

    fn start_export_request(
        &mut self,
        request: crate::actions::ExportRequest,
    ) -> Result<(), String> {
        wave1::start_export_request(self, request)
    }

    fn export_running(&self) -> bool {
        wave1::export_running(self)
    }

    fn script_state(&mut self) -> serde_json::Value {
        let view = self.refresh();
        wave1::script_state(self, &view)
    }

    fn script_is_idle(&self) -> bool {
        wave1::script_is_idle(self)
    }

    fn move_clips(&mut self, clips: &[EditorClipId], delta: f64) -> Result<(), String> {
        let Some(editor) = self.editor.as_mut() else {
            return Err("no project is open".into());
        };
        editor
            .move_clips_with(
                clips,
                delta,
                editroom_editor::MoveOptions {
                    track_delta: 0,
                    snap_tolerance: None,
                },
            )
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn plan_move(
        &self,
        clips: &[EditorClipId],
        raw_delta: f64,
        pps: f64,
        snapping: bool,
    ) -> (f64, Option<f64>, Vec<u64>) {
        let Some(editor) = self.editor.as_ref() else {
            return (raw_delta, None, Vec::new());
        };
        let project = editor.project();
        let snapshot = editor.timeline_snapshot();
        // The moved group: the clips plus their linked partners.
        let mut group: Vec<EditorClipId> = clips.to_vec();
        let links: HashSet<EditorClipId> = clips
            .iter()
            .filter_map(|id| project.clip(*id).and_then(|c| c.link_id))
            .collect();
        if !links.is_empty() {
            for clip in &project.clips {
                if clip.link_id.is_some_and(|l| links.contains(&l)) && !group.contains(&clip.id) {
                    group.push(clip.id);
                }
            }
        }
        let moved: Vec<&editroom_editor::ClipRow> = snapshot
            .clips
            .iter()
            .filter(|row| group.contains(&row.id))
            .collect();
        if moved.is_empty() {
            return (raw_delta, None, Vec::new());
        }
        let min_start = moved
            .iter()
            .map(|row| row.start)
            .fold(f64::INFINITY, f64::min);
        let mut delta = raw_delta.max(-min_start);
        let mut snap_to = None;
        if snapping && pps > 0.0 {
            let tolerance = 8.0 / pps;
            let targets = editroom_editor::interaction::snap_targets(&snapshot, &group);
            let mut best: Option<(f64, f64)> = None; // (distance, delta)
            for row in &moved {
                for edge in [row.start, row.end()] {
                    let moved_edge = edge + raw_delta;
                    let mut all: Vec<f64> = targets.clone();
                    all.push(0.0);
                    for target in all {
                        let dist = (moved_edge - target).abs();
                        if dist <= tolerance && best.map(|(d, _)| dist < d).unwrap_or(true) {
                            best = Some((dist, target - edge));
                        }
                    }
                }
            }
            if let Some((_, snapped)) = best {
                let snapped = snapped.max(-min_start);
                for row in &moved {
                    for edge in [row.start, row.end()] {
                        let target = edge + snapped;
                        if targets.iter().any(|t| (t - target).abs() <= 1e-6) {
                            snap_to = Some(target);
                        }
                    }
                }
                delta = snapped;
            }
        }
        let view_ids = group
            .iter()
            .filter_map(|id| self.ids.view_by_clip.get(id).copied())
            .collect();
        (delta, snap_to, view_ids)
    }

    fn ripple_range(&self, playhead: f64, head: bool) -> Option<(f64, f64)> {
        let editor = self.editor.as_ref()?;
        editor
            .ripple_trim_range(playhead, &self.selection, head)
            .map(|(a, b, _)| (a, b))
    }

    fn sticky_trim(
        &mut self,
        clips: &[EditorClipId],
        edge: Edge,
        delta: f64,
    ) -> Result<f64, String> {
        let Some(editor) = self.editor.as_mut() else {
            return Err("no project is open".into());
        };
        editor
            .sticky_trim(clips, edge, delta)
            .map_err(|error| error.to_string())
    }
}

/// Whether a still frame was decoded for the current playhead. The editor
/// keeps the previous still on show until the new request arrives, so its
/// `t` has to be compared with the playhead before drawing it.
fn still_matches_playhead(still_t: f64, playhead: f64) -> bool {
    (still_t - playhead).abs() <= 1e-6
}

/// Seconds to a `Duration` without panicking on NaN / infinity.
fn secs_duration(seconds: f64) -> Duration {
    Duration::try_from_secs_f64(seconds.max(0.0)).unwrap_or(Duration::ZERO)
}

/// Drops an old editor off the UI thread: dropping an `Editor` joins its
/// worker pool and (if one was running) cancels/joins an export, which must
/// not freeze the window when opening or creating another project.
fn drop_editor_in_background(editor: Editor) {
    let spawned = std::thread::Builder::new()
        .name("editroom-editor-drop".into())
        .spawn(move || drop(editor));
    if let Err(error) = spawned {
        eprintln!("editroom-app: could not drop the old editor in the background: {error}");
    }
}

/// The player's current frame as a GPUI image, cached per frame revision
/// (a failed conversion is remembered too, so it is not retried every tick).
fn convert_playback_frame(
    cache: &mut VisualCache,
    failures: &mut usize,
    playback: &Playback,
) -> Option<std::sync::Arc<RenderImage>> {
    let revision = playback.revision();
    if let Some((cached_revision, image)) = &cache.play
        && *cached_revision == revision
    {
        return image.clone();
    }
    let frame = playback.frame();
    let converted = frame.as_deref().and_then(bgra_to_render);
    if frame.is_some() && converted.is_none() {
        *failures += 1;
        eprintln!("editroom-app: decode failed (playback frame): frame buffer shape mismatch");
    }
    cache.play = Some((revision, converted.clone()));
    converted
}

/// A marker tint's index in `view_model::MARKER_TINTS` (the original's
/// `Marker.Tint` order: 0 = White … 5 = Red).
fn marker_tint_index(tint: MarkerTint) -> u8 {
    view_model::MARKER_TINTS
        .iter()
        .position(|(candidate, _)| *candidate == tint)
        .map_or(0, |index| index as u8)
}

/// A marker tint's flag colour: the shared `MARKER_TINTS` table (the panel's
/// swatches paint the same colours).
fn marker_color(tint: MarkerTint) -> u32 {
    view_model::MARKER_TINTS
        .get(usize::from(marker_tint_index(tint)))
        .map_or(view_model::MARKER_TINTS[0].1, |&(_, color)| color)
}

/// The tint for an index in `MARKER_TINTS`; `None` outside 0..6.
fn marker_tint_from_index(index: u8) -> Option<MarkerTint> {
    view_model::MARKER_TINTS
        .get(usize::from(index))
        .map(|&(tint, _)| tint)
}

/// The inspector's numbers for the selected clip(s), from the mapped view
/// clips: the selected clip's own fades and its linked partner's for the
/// AUDIO FADE rows (shared implementation in `backend.rs`).
fn inspector_state(clips: &[ClipView], tracks: &[TrackView]) -> InspectorState {
    let selected = clips.iter().find(|clip| clip.selected);
    inspector_state_for(selected, clips, |clip| {
        tracks
            .get(clip.track)
            .map(|track| track.label.clone())
            .unwrap_or_default()
    })
}

/// The failure notes of a folder sync, each logged to stderr and formatted
/// for the status/toast line.
fn sync_warnings(outcome: &editroom_editor::SyncOutcome) -> Vec<String> {
    let mut warnings = Vec::new();
    for (path, error) in &outcome.failed {
        eprintln!(
            "editroom-app: folder sync: {} failed: {error}",
            path.display()
        );
        warnings.push(format!("{}: {error}", path.display()));
    }
    warnings
}

/// The view after the editor was shut down (never drawn: shutdown runs as
/// the process exits).
fn empty_view() -> WorkspaceView {
    WorkspaceView {
        project_name: "Untitled".into(),
        saved: true,
        editable: false,
        empty: true,
        // No project: a 16:9 default so the export sheet's layout math stays
        // finite (an empty timeline cannot export anyway).
        project_width: 1920,
        project_height: 1080,
        in_point: None,
        out_point: None,
        ready: false,
        decode_failures: 0,
        library: Vec::new(),
        folders: Vec::new(),
        timeline: TimelineView {
            tracks: Vec::new(),
            clips: Vec::new(),
            markers: Vec::new(),
            duration: 0.0,
        },
        transport: TransportState {
            position: 0.0,
            duration: 0.0,
            fps: 30.0,
            playing: false,
            frame: None,
            overlay_text: None,
            loop_on: false,
        },
        inspector: inspector_state(&[], &[]),
        export: None,
        status: None,
        command_enabled: Vec::new(),
        player_stats: None,
        search: crate::view_model::SearchView::default(),
        magic: crate::view_model::MagicView::default(),
        captions: crate::view_model::CaptionsView::default(),
    }
}

/// Shared helpers for the cancellation tests in `search.rs` and
/// `captions.rs` (issue 15): a fake whisper CLI that records its own PID and
/// its `sleep` grandchild's PID, then blocks, plus PID liveness polls.
#[cfg(all(test, unix))]
pub(in crate::backend) mod cancel_test_support {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    /// A fake CLI that records its own PID and a blocking `sleep 60`
    /// grandchild's PID in `pid_file`, then waits (never finishes inside a
    /// test). The script ends in `wait`, so killing the process group is
    /// what removes both processes.
    pub(in crate::backend) fn blocking_cli(dir: &Path, name: &str, pid_file: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join(name);
        let body = format!(
            "#!/bin/sh\necho $$ > \"{pids}\"\nsleep 60 &\necho $! >> \"{pids}\"\nwait\n",
            pids = pid_file.display()
        );
        std::fs::write(&script, body).expect("write fake cli");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        script
    }

    /// Whether a PID is still alive (`kill -0` exits 0). A reaped process
    /// fails with ESRCH; a zombie (not yet reaped) still answers `kill -0`,
    /// so the poll in [`assert_pids_gone`] doubles as the "no zombie" check.
    pub(in crate::backend) fn pid_alive(pid: u32) -> bool {
        std::process::Command::new("kill")
            .arg("-0")
            .arg(pid.to_string())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    /// Waits up to 10 s for the fake CLI to write its own and its
    /// grandchild's PID (so the whole group runs before a cancel).
    pub(in crate::backend) fn wait_for_pids(pid_file: &Path) -> Vec<u32> {
        let started = Instant::now();
        loop {
            let pids: Vec<u32> = std::fs::read_to_string(pid_file)
                .unwrap_or_default()
                .lines()
                .filter_map(|line| line.trim().parse::<u32>().ok())
                .collect();
            if pids.len() >= 2 {
                return pids;
            }
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "the fake CLI did not start (pids: {pids:?})"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Asserts every PID is gone within 5 s of a cancel (the process-group
    /// kill leaves no grandchild behind; the killed child is reaped).
    pub(in crate::backend) fn assert_pids_gone(pids: &[u32]) {
        let started = Instant::now();
        loop {
            let alive: Vec<u32> = pids.iter().copied().filter(|pid| pid_alive(*pid)).collect();
            if alive.is_empty() {
                return;
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "processes {alive:?} still alive after the cancel"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::InspectorAction;
    use crate::view_model::Waveform;

    fn clip(
        id: ClipId,
        track: usize,
        kind: ClipKind,
        name: &str,
        start: f64,
        duration: f64,
    ) -> ClipView {
        ClipView {
            id,
            track,
            kind,
            name: name.into(),
            note: None,
            start,
            duration,
            speed_percent: None,
            transition_in: None,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            offline: false,
            graded: false,
            tile_w: 48.0,
            selected: false,
            linked: None,
            source: None,
            film_tiles: None,
            waveform: None,
            title_text: None,
            transition_kind: None,
            freeze: false,
            reversed: false,
            text_string: None,
            fade_in_curve: "linear",
            fade_out_curve: "linear",
            linked_selected: false,
            ramp: false,
        }
    }

    fn track(id: u64, kind: TrackKind, label: &str) -> TrackView {
        TrackView {
            id,
            kind,
            label: label.into(),
            name: None,
            hidden: false,
            locked: false,
            muted: false,
            solo: false,
            gain_db: 0.0,
            duck_under: None,
            duck_db: -12.0,
            ducks_under: false,
        }
    }

    #[test]
    fn refresh_caches_linked_folder_is_dir_until_invalidated() {
        let dir = std::env::temp_dir().join(format!(
            "editroom-folder-cache-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let folder = dir.join("B-roll");
        std::fs::create_dir_all(&folder).expect("scratch folder");
        // A wav so the folder links as a media folder.
        let samples = vec![0u8; 160];
        let data_len = samples.len() as u32;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&8000u32.to_le_bytes());
        wav.extend_from_slice(&16000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        wav.extend_from_slice(&samples);
        std::fs::write(folder.join("a.wav"), wav).expect("wav");

        let probes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = probes.clone();
        let mut backend = EditorBackend::new(Editor::empty());
        backend.folder_dirs = Arc::new(DirCache::with_probe(move |path| {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Path::new(path).is_dir()
        }));
        backend
            .import(std::slice::from_ref(&folder))
            .expect("start import");
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while backend.media_io.is_some() && std::time::Instant::now() < deadline {
            backend.refresh();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(backend.media_io.is_none(), "the import worker finished");

        let first = backend.refresh();
        assert_eq!(first.folders.len(), 1, "the folder is linked");
        let after_first = probes.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(after_first, 1, "the first snapshot probes once");
        // Every following frame reads the cache: no more filesystem calls.
        for _ in 0..5 {
            let view = backend.refresh();
            assert!(!view.folders[0].missing);
        }
        assert_eq!(
            probes.load(std::sync::atomic::Ordering::SeqCst),
            after_first,
            "steady-state frames do not stat linked folders"
        );

        // The folder disappears on disk: the cached answer stands until the
        // explicit refresh point (a sync) invalidates it.
        std::fs::remove_dir_all(&folder).expect("remove folder");
        let cached = backend.refresh();
        assert!(!cached.folders[0].missing, "still the cached answer");
        assert_eq!(
            probes.load(std::sync::atomic::Ordering::SeqCst),
            after_first
        );
        backend.sync_folders();
        let probed = backend.refresh();
        assert!(probed.folders[0].missing, "sync re-probes the folder");
        assert!(probes.load(std::sync::atomic::Ordering::SeqCst) > after_first);
        // Let the sync worker finish before the scratch dir is removed.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while backend.media_io.is_some() && std::time::Instant::now() < deadline {
            backend.refresh();
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reload_assets_drops_cached_still_preview_and_marks_search_stale() {
        let mut backend = EditorBackend::new(Editor::empty());
        backend.frame_key = Some((3, 4));
        backend.preview_requested = Some((1, 2, 3, 4));
        backend.preview_failed = Some((1, 2, 3, "old".into()));
        backend.composed_revision = Some(7);
        backend.search_stale = false;
        backend.search_dirty = false;
        // Nothing to reload: still a successful reload path that drops the
        // caches (the file may have changed while its metadata did not).
        assert_eq!(backend.reload_assets(&[]), Ok(0));
        assert!(backend.frame_key.is_none());
        assert!(backend.cache.still.is_none());
        assert!(backend.preview_requested.is_none());
        assert!(backend.preview_failed.is_none());
        assert!(backend.composed_revision.is_none());
        assert!(backend.search_stale, "the search index is rebuilt");
        assert!(backend.search_dirty);
    }

    #[test]
    fn backend_imports_a_folder_in_the_background_and_reports_empty_ones() {
        fn tiny_wav() -> Vec<u8> {
            let samples = vec![0u8; 160];
            let data_len = samples.len() as u32;
            let mut out = Vec::new();
            out.extend_from_slice(b"RIFF");
            out.extend_from_slice(&(36 + data_len).to_le_bytes());
            out.extend_from_slice(b"WAVEfmt ");
            out.extend_from_slice(&16u32.to_le_bytes());
            out.extend_from_slice(&1u16.to_le_bytes());
            out.extend_from_slice(&1u16.to_le_bytes());
            out.extend_from_slice(&8000u32.to_le_bytes());
            out.extend_from_slice(&16000u32.to_le_bytes());
            out.extend_from_slice(&2u16.to_le_bytes());
            out.extend_from_slice(&16u16.to_le_bytes());
            out.extend_from_slice(b"data");
            out.extend_from_slice(&data_len.to_le_bytes());
            out.extend_from_slice(&samples);
            out
        }
        fn wait_media(backend: &mut EditorBackend) {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while backend.media_io.is_some() && std::time::Instant::now() < deadline {
                backend.refresh();
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(backend.media_io.is_none(), "the media worker finished");
        }
        fn folder_events(backend: &mut EditorBackend) -> Vec<crate::backend::FolderEvent> {
            backend
                .take_events()
                .into_iter()
                .filter_map(|event| match event {
                    crate::backend::BackendEvent::Folder(folder) => Some(folder),
                    _ => None,
                })
                .collect()
        }
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!(
            "editroom-app-backend-folders8-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("B-roll");
        std::fs::create_dir_all(&folder).expect("dir");
        std::fs::write(folder.join("a.wav"), tiny_wav()).expect("wav");
        let mut backend = EditorBackend::new(Editor::empty());
        backend
            .import(std::slice::from_ref(&folder))
            .expect("start import");
        wait_media(&mut backend);
        let view = backend.refresh();
        assert_eq!(view.folders.len(), 1, "the folder is linked");
        assert_eq!(view.library.len(), 1, "its wav is in the library");
        assert!(view.library[0].path.ends_with("/B-roll/a.wav"));

        // Reload Folder from Disk runs on the worker: the result arrives as
        // a folder event carrying the reloaded count.
        backend
            .reload_folder(&view.folders[0].path)
            .expect("start reload");
        wait_media(&mut backend);
        let events = folder_events(&mut backend);
        assert!(
            matches!(
                events.as_slice(),
                [crate::backend::FolderEvent::Reloaded { reloaded: 1, warnings, .. }] if warnings.is_empty()
            ),
            "{events:?}"
        );

        // A file that fails to probe is a warning: the reload still succeeds
        // and the applied changes stand.
        std::fs::write(folder.join("broken.wav"), b"not media").expect("broken");
        backend
            .reload_folder(&view.folders[0].path)
            .expect("start reload with a broken file");
        wait_media(&mut backend);
        let events = folder_events(&mut backend);
        assert!(
            matches!(
                events.as_slice(),
                [crate::backend::FolderEvent::Reloaded { reloaded: 1, warnings, .. }]
                    if warnings.len() == 1 && warnings[0].contains("broken.wav")
            ),
            "{events:?}"
        );

        // A background sync (the window-activation path) brings in a new
        // file and reports it as a sync event.
        std::fs::write(folder.join("b.wav"), tiny_wav()).expect("wav");
        backend.sync_folders();
        assert!(backend.media_io.is_some(), "the sync worker started");
        wait_media(&mut backend);
        let events = folder_events(&mut backend);
        assert!(
            matches!(events.as_slice(), [crate::backend::FolderEvent::Synced { warnings }] if warnings.is_empty()),
            "{events:?}"
        );
        let view = backend.refresh();
        assert_eq!(view.library.len(), 2, "the background sync added b.wav");

        // An empty folder: nothing is linked and the status says why.
        let empty = dir.join("Empty");
        std::fs::create_dir_all(&empty).expect("empty");
        backend
            .import(std::slice::from_ref(&empty))
            .expect("start empty import");
        wait_media(&mut backend);
        let view = backend.refresh();
        assert_eq!(view.folders.len(), 1, "the empty folder was not linked");
        let status = view.status.expect("status");
        assert!(status.contains("There's no media in"), "{status}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_runs_alongside_a_folder_worker_while_open_and_new_wait() {
        fn tiny_wav() -> Vec<u8> {
            let samples = vec![0u8; 160];
            let data_len = samples.len() as u32;
            let mut out = Vec::new();
            out.extend_from_slice(b"RIFF");
            out.extend_from_slice(&(36 + data_len).to_le_bytes());
            out.extend_from_slice(b"WAVEfmt ");
            out.extend_from_slice(&16u32.to_le_bytes());
            out.extend_from_slice(&1u16.to_le_bytes());
            out.extend_from_slice(&1u16.to_le_bytes());
            out.extend_from_slice(&8000u32.to_le_bytes());
            out.extend_from_slice(&16000u32.to_le_bytes());
            out.extend_from_slice(&2u16.to_le_bytes());
            out.extend_from_slice(&16u16.to_le_bytes());
            out.extend_from_slice(b"data");
            out.extend_from_slice(&data_len.to_le_bytes());
            out.extend_from_slice(&samples);
            out
        }
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!(
            "editroom-app-backend-folders8-save-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("B-roll");
        std::fs::create_dir_all(&folder).expect("dir");
        std::fs::write(folder.join("a.wav"), tiny_wav()).expect("wav");
        let room = dir.join("cut.room");
        let mut backend = EditorBackend::new(Editor::empty());
        backend
            .import(std::slice::from_ref(&folder))
            .expect("start import");
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while backend.media_io.is_some() && std::time::Instant::now() < deadline {
            backend.refresh();
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = backend.take_events();
        let view = backend.refresh();
        let folder_path = view.folders[0].path.clone();
        // A file added while the project is about to be saved: the reload
        // worker and the save run together.
        std::fs::write(folder.join("b.wav"), tiny_wav()).expect("wav");
        backend.reload_folder(&folder_path).expect("start reload");
        assert!(backend.media_io.is_some(), "the folder worker is in flight");
        // Opening or creating another project waits for the worker ...
        assert!(backend.open(&room).is_err());
        assert!(backend.new_project().is_err());
        // ... while saving is not blocked by it.
        backend
            .save_to(Some(&room))
            .expect("save starts while the folder worker runs");
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while (backend.media_io.is_some() || backend.io.is_some())
            && std::time::Instant::now() < deadline
        {
            backend.refresh();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(backend.media_io.is_none() && backend.io.is_none());
        let view = backend.refresh();
        assert_eq!(
            view.library.len(),
            2,
            "the folder worker's new item applied"
        );
        assert!(room.is_file(), "the save wrote the project file");
        // The folder job changed the document after `prepare_save`, so the
        // save finish did not clear the dirty flag and the change is kept.
        assert!(
            backend.is_dirty(),
            "the concurrent folder change stays unsaved"
        );
        assert_eq!(backend.project_path(), Some(room.clone()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_open_in_flight_refuses_media_jobs_and_wins_over_a_same_frame_result() {
        fn tiny_wav() -> Vec<u8> {
            let samples = vec![0u8; 160];
            let data_len = samples.len() as u32;
            let mut out = Vec::new();
            out.extend_from_slice(b"RIFF");
            out.extend_from_slice(&(36 + data_len).to_le_bytes());
            out.extend_from_slice(b"WAVEfmt ");
            out.extend_from_slice(&16u32.to_le_bytes());
            out.extend_from_slice(&1u16.to_le_bytes());
            out.extend_from_slice(&1u16.to_le_bytes());
            out.extend_from_slice(&8000u32.to_le_bytes());
            out.extend_from_slice(&16000u32.to_le_bytes());
            out.extend_from_slice(&2u16.to_le_bytes());
            out.extend_from_slice(&16u16.to_le_bytes());
            out.extend_from_slice(b"data");
            out.extend_from_slice(&data_len.to_le_bytes());
            out.extend_from_slice(&samples);
            out
        }
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!(
            "editroom-app-backend-folders8-open-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let folder = dir.join("B-roll");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("a.wav"), tiny_wav()).expect("wav");
        let room = dir.join("cut.room");
        let mut saved = Editor::empty();
        saved.save(&room).expect("write project");
        drop(saved);

        // While an Open is in flight, import and folder jobs are refused
        // (the open worker replaces the session when it finishes).
        let mut backend = EditorBackend::new(Editor::empty());
        backend.open(&room).expect("open starts");
        assert!(backend.io.is_some(), "the open worker is in flight");
        let error = backend
            .import(std::slice::from_ref(&folder))
            .expect_err("import refused during open");
        assert!(error.contains("file operation"), "{error}");
        let error = backend
            .reload_folder(&folder.to_string_lossy())
            .expect_err("reload refused during open");
        assert!(error.contains("file operation"), "{error}");
        let error = backend
            .locate_folder("/no/old", &dir)
            .expect_err("locate refused during open");
        assert!(error.contains("file operation"), "{error}");
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while backend.io.is_some() && std::time::Instant::now() < deadline {
            backend.refresh();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(backend.io.is_none(), "the open finished");

        // Both a finished Open and a finished media job ready in the same
        // frame: the open installs its project first and drops the media
        // receiver, so the old project's import never touches the new one.
        let opened = Editor::open(&room).expect("open fixture");
        let folder_text = editroom_project::folders::standardized_path(&folder.to_string_lossy());
        let (doc_tx, doc_rx) = mpsc::channel();
        doc_tx
            .send(IoDone::Open {
                path: room.clone(),
                result: Box::new(Ok(opened)),
            })
            .expect("queue open");
        let (media_tx, media_rx) = mpsc::channel();
        media_tx
            .send(IoDone::Import {
                scan: editroom_editor::ImportScanPlan {
                    folders: vec![editroom_editor::FolderScan {
                        path: folder_text,
                        files: vec![],
                    }],
                    ..Default::default()
                },
            })
            .expect("queue import");
        let mut backend = EditorBackend::new(Editor::empty());
        backend.io = Some(doc_rx);
        backend.media_io = Some(media_rx);
        let view = backend.refresh();
        assert_eq!(view.project_name, "cut", "the opened project is installed");
        assert!(
            view.folders.is_empty(),
            "the stale import result was dropped with the old session"
        );
        assert!(
            backend
                .editor
                .as_ref()
                .expect("editor")
                .project()
                .folders
                .is_none()
        );
        assert!(backend.media_io.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn marker_tints_map_to_distinct_flag_colours() {
        let tints = [
            MarkerTint::White,
            MarkerTint::Yellow,
            MarkerTint::Green,
            MarkerTint::Blue,
            MarkerTint::Purple,
            MarkerTint::Red,
        ];
        let colors: Vec<u32> = tints.iter().map(|tint| marker_color(*tint)).collect();
        let mut unique = colors.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), tints.len());
        // The table's order is the original's Marker.Tint order: 0 = White
        // … 5 = Red, and both directions round-trip through it.
        for (index, tint) in tints.into_iter().enumerate() {
            assert_eq!(usize::from(marker_tint_index(tint)), index);
            assert_eq!(marker_tint_from_index(index as u8), Some(tint));
            assert_eq!(view_model::MARKER_TINTS[index], (tint, marker_color(tint)));
        }
        assert_eq!(marker_tint_from_index(6), None);
        // The palette is the original's Project.swift:643–660.
        assert_eq!(
            colors,
            [0xEDEDEA, 0xF2B33D, 0x6CC08B, 0x5B9BF0, 0xB07CF0, 0xF0503C]
        );
        assert_eq!(marker_color(MarkerTint::Yellow), 0xF2B33D);
    }

    fn tiny_frame(width: u32, height: u32, fill: u8) -> std::sync::Arc<BgraFrame> {
        std::sync::Arc::new(BgraFrame {
            width,
            height,
            data: vec![fill; (width * height * 4) as usize],
            pts: Duration::ZERO,
        })
    }

    fn empty_strip(frames: Vec<std::sync::Arc<BgraFrame>>) -> editroom_editor::Filmstrip {
        let count = frames.len();
        let times = vec![Duration::ZERO; count];
        editroom_editor::Filmstrip {
            frames,
            source_times: times,
            max_frames: count,
            height: 96,
        }
    }

    #[test]
    fn visual_cache_rebuilds_after_a_trim_and_prunes_removed_clips() {
        let clip = editroom_project::Marker::new(0.0, "").id;
        let key_before = ClipVisualKey {
            asset: Some(clip),
            path: "/m/a.mp4".into(),
            source_start_bits: 0.0_f64.to_bits(),
            duration_bits: 4.0_f64.to_bits(),
            speed_bits: 1.0_f64.to_bits(),
        };
        let key_after_trim = ClipVisualKey {
            duration_bits: 2.0_f64.to_bits(),
            ..key_before.clone()
        };
        let before = empty_strip(vec![tiny_frame(16, 9, 1), tiny_frame(16, 9, 2)]);
        let after = empty_strip(vec![tiny_frame(16, 9, 3)]);
        let mut cache = VisualCache::default();
        let mut failures = 0;

        let (frames_before, width_before) =
            cache.strip(clip, key_before.clone(), &before, &mut failures, "a");
        assert_eq!(frames_before.len(), 2);
        assert!((width_before - 48.0 * 16.0 / 9.0).abs() < 1e-6);
        // Same key and held source: cached hit, same allocation.
        let (again, _) = cache.strip(clip, key_before, &before, &mut failures, "a");
        assert!(
            std::sync::Arc::ptr_eq(&frames_before, &again)
                || std::sync::Arc::ptr_eq(&frames_before[0], &again[0])
        );
        assert_eq!(failures, 0);

        // Trimmed span: a different key, the filmstrip is converted again.
        let (frames_after, _) = cache.strip(clip, key_after_trim, &after, &mut failures, "a");
        assert_eq!(frames_after.len(), 1);
        assert!(!std::sync::Arc::ptr_eq(&frames_before, &frames_after));
        assert_eq!(failures, 0);

        // Clip removed from the document: pruning drops its cache entry.
        assert!(cache.strips.contains_key(&clip));
        cache.prune(&HashSet::new(), &HashSet::new());
        assert!(cache.strips.is_empty());
        assert!(cache.waves.is_empty());
        assert!(cache.thumbs.is_empty());
    }

    #[test]
    fn failed_thumbnail_conversion_is_remembered_not_retried_every_tick() {
        let asset = editroom_project::Marker::new(0.0, "").id;
        let bad = std::sync::Arc::new(BgraFrame {
            width: 3,
            height: 3,
            data: vec![0u8; 16],
            pts: Duration::ZERO,
        });
        let mut cache = VisualCache::default();
        let mut failures = 0;
        assert!(
            cache
                .thumb(asset, "/m/x.mp4", &bad, &mut failures)
                .is_none()
        );
        assert!(
            cache
                .thumb(asset, "/m/x.mp4", &bad, &mut failures)
                .is_none()
        );
        assert_eq!(failures, 1, "the negative cache prevents a 30 Hz retry/log");
    }

    #[test]
    fn opening_another_project_clears_failures() {
        let mut backend = EditorBackend::new(Editor::empty());
        backend.failures = 3;
        backend.reset_with(Editor::empty());
        assert_eq!(backend.failures, 0, "failures do not leak across projects");
    }

    #[test]
    fn a_still_only_matches_the_playhead_it_was_decoded_for() {
        assert!(still_matches_playhead(1.25, 1.25));
        assert!(still_matches_playhead(1.25, 1.25 + 1e-9));
        // The editor keeps the old still while the new one decodes: an
        // earlier playhead must not be accepted for the new position.
        assert!(!still_matches_playhead(0.0, 2.0));
        assert!(!still_matches_playhead(1.0, 1.01));
    }

    #[test]
    fn bgra_to_render_checks_the_buffer_shape() {
        let ok = BgraFrame {
            width: 2,
            height: 2,
            data: vec![0u8; 16],
            pts: Duration::ZERO,
        };
        assert!(bgra_to_render(&ok).is_some());
        let bad = BgraFrame {
            width: 3,
            height: 3,
            data: vec![0u8; 16],
            pts: Duration::ZERO,
        };
        // A buffer that does not match its dimensions is refused instead of
        // showing garbage.
        assert!(bgra_to_render(&bad).is_none());
    }

    #[test]
    fn inspector_follows_selection_and_linked_audio() {
        let tracks = [
            track(1, TrackKind::Video, "V1"),
            track(2, TrackKind::Audio, "A1"),
        ];
        let mut video = clip(10, 0, ClipKind::Video, "clip-a", 1.0, 2.0);
        video.selected = true;
        video.fade_in = 0.25;
        video.fade_out = 0.5;
        video.speed_percent = Some(200);
        let mut audio = clip(11, 1, ClipKind::Audio, "clip-a", 1.0, 2.0);
        audio.linked = Some(10);
        audio.fade_in = 0.1;
        audio.fade_out = 0.2;
        let clips = [video, audio];

        let state = inspector_state(&clips, &tracks);
        assert!(!state.selection_empty);
        assert_eq!(state.clip_name, "clip-a");
        assert_eq!(state.track_label, "V1");
        assert_eq!(state.speed_percent, 200);
        assert_eq!(state.range_start, 1.0);
        assert_eq!(state.range_end, 3.0);
        assert_eq!(state.fade_in, 0.25);
        assert_eq!(state.fade_out, 0.5);
        // The AUDIO FADE rows come from the linked audio clip.
        assert_eq!(state.audio_fade_in, 0.1);
        assert_eq!(state.audio_fade_out, 0.2);

        // No selection: the empty state, not a stale clip.
        let empty = inspector_state(&[], &tracks);
        assert!(empty.selection_empty);
        assert_eq!(empty.clip_name, "Sequence");
        assert_eq!(empty.track_label, "");
    }

    #[test]
    fn missing_files_map_to_offline_library_items_and_clips() {
        use editroom_project::{MediaAsset, MediaKind, Project, TrackKind};

        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().expect("cwd").join("target"));
        let dir = base.join("editroom-app-tests").join("offline-mapping");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let room = dir.join("missing.room");
        let missing = dir.join("gone.mp4");

        let mut project = Project::new(1920, 1080, 30.0);
        let asset = MediaAsset {
            id: editroom_project::Marker::new(0.0, "").id,
            path: missing.display().to_string(),
            relative_path: None,
            playable_path: None,
            name: "gone".into(),
            kind: MediaKind::Video,
            duration: 4.0,
            width: 640,
            height: 360,
            fps: 30.0,
            has_audio: false,
            bookmark: None,
            other: Default::default(),
        };
        project.assets.push(asset.clone());
        let video = project
            .video_tracks
            .iter()
            .find(|t| t.kind == TrackKind::Video)
            .expect("video track")
            .id;
        let audio = project
            .audio_tracks
            .iter()
            .find(|t| t.kind == TrackKind::Audio)
            .expect("audio track")
            .id;
        project
            .append_asset(asset.id, video, audio)
            .expect("append");
        project.save(&room).expect("save .room");

        let editor = Editor::open(&room).expect("open .room with a missing file");
        let mut backend = EditorBackend::new(editor);
        let view = backend.snapshot();
        assert_eq!(view.library.len(), 1);
        assert!(
            view.library[0].offline,
            "library item whose file is missing is offline"
        );
        assert!(!view.timeline.clips.is_empty());
        assert!(
            view.timeline.clips.iter().all(|clip| clip.offline),
            "every clip playing the missing asset is offline"
        );

        // Putting the file back and refreshing on a new revision clears it.
        std::fs::write(&missing, b"now it exists").expect("touch the file");
        let editor = backend.editor.as_mut().expect("editor");
        editor
            .add_marker(0.0, "bumped")
            .expect("marker bumps revision");
        let view = backend.snapshot();
        assert!(!view.library[0].offline, "the offline flag is refreshed");
        assert!(view.timeline.clips.iter().all(|clip| !clip.offline));
        backend.shutdown();
    }

    struct Fixture {
        backend: EditorBackend,
        a: EditorClipId,
        b: EditorClipId,
        c: EditorClipId,
        audio_clip: EditorClipId,
        video_track: TrackId,
        audio_track: TrackId,
    }

    /// Three video clips on V1 (A 0..2, B 2..4 touching, C 4.5..6) and a
    /// linked audio twin for A on A1, in a scratch `.room` file.
    fn fixture(name: &str) -> Fixture {
        use editroom_project::{Clip, ClipKind as PC, MediaAsset, MediaKind, Project, TrackKind};
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().expect("cwd").join("target"));
        let dir = base.join("editroom-app-tests").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let room = dir.join("fixture.room");
        let mut project = Project::new(1920, 1080, 30.0);
        let video_track = project
            .video_tracks
            .iter()
            .find(|t| t.kind == TrackKind::Video)
            .expect("video track")
            .id;
        let audio_track = project
            .audio_tracks
            .iter()
            .find(|t| t.kind == TrackKind::Audio)
            .expect("audio track")
            .id;
        let mut asset = |n: &str, kind: MediaKind, duration: f64| {
            let asset = MediaAsset {
                id: editroom_project::Marker::new(0.0, "").id,
                path: dir
                    .join(format!(
                        "{n}.{}",
                        if kind == MediaKind::Audio {
                            "wav"
                        } else {
                            "mp4"
                        }
                    ))
                    .display()
                    .to_string(),
                relative_path: None,
                playable_path: None,
                name: n.into(),
                kind,
                duration,
                width: if kind == MediaKind::Audio { 0 } else { 640 },
                height: if kind == MediaKind::Audio { 0 } else { 360 },
                fps: if kind == MediaKind::Audio { 0.0 } else { 30.0 },
                has_audio: kind == MediaKind::Audio,
                bookmark: None,
                other: Default::default(),
            };
            project.assets.push(asset.clone());
            asset.id
        };
        let va = asset("a", MediaKind::Video, 10.0);
        let vb = asset("b", MediaKind::Video, 10.0);
        let vc = asset("c", MediaKind::Video, 10.0);
        let au = asset("a-sound", MediaKind::Audio, 10.0);
        let link = editroom_project::Marker::new(0.0, "").id;
        let a = editroom_project::Marker::new(0.0, "").id;
        let b = editroom_project::Marker::new(0.0, "").id;
        let c = editroom_project::Marker::new(0.0, "").id;
        let audio_clip = editroom_project::Marker::new(0.0, "").id;
        let make = |id, track_id, kind, asset_id, start: f64, duration: f64| Clip {
            id,
            track_id,
            kind,
            asset_id: Some(asset_id),
            start,
            duration,
            link_id: None,
            ..Clip::default()
        };
        project.clips.push(Clip {
            link_id: Some(link),
            ..make(a, video_track, PC::Video, va, 0.0, 2.0)
        });
        project
            .clips
            .push(make(b, video_track, PC::Video, vb, 2.0, 2.0));
        project
            .clips
            .push(make(c, video_track, PC::Video, vc, 4.5, 1.5));
        project.clips.push(Clip {
            link_id: Some(link),
            ..make(audio_clip, audio_track, PC::Audio, au, 0.0, 2.0)
        });
        project.save(&room).expect("save fixture room");
        let editor = Editor::open(&room).expect("open fixture room");
        let mut backend = EditorBackend::new(editor);
        let _ = backend.snapshot();
        Fixture {
            backend,
            a,
            b,
            c,
            audio_clip,
            video_track,
            audio_track,
        }
    }

    #[test]
    fn sticky_trim_moves_the_following_clip_and_undoes_in_one_step() {
        let mut f = fixture("sticky-trim");
        // The drag's previewed tail edge is 1.75 s (from 2.0): the sticky
        // delta is -0.25 s. The following touching clip B rides along.
        let delta = 1.75 - 2.0;
        let applied = f
            .backend
            .sticky_trim(&[f.a], Edge::Tail, delta)
            .expect("sticky trim applies");
        assert!((applied - (-0.25)).abs() < 1e-9);
        let project = f.backend.editor.as_ref().unwrap().project();
        let a = project.clip(f.a).unwrap();
        assert!((a.duration - 1.75).abs() < 1e-9, "grabbed clip trimmed");
        let b = project.clip(f.b).unwrap();
        assert!(
            (b.start - 1.75).abs() < 1e-9,
            "the following touching clip is carried: start={}",
            b.start
        );
        assert!((b.duration - 2.0).abs() < 1e-9, "carried clip keeps length");
        let c = project.clip(f.c).unwrap();
        assert!((c.start - 4.5).abs() < 1e-9, "non-touching clip stays put");
        let audio = project.clip(f.audio_clip).unwrap();
        assert!((audio.duration - 1.75).abs() < 1e-9, "linked audio follows");
        // One undo step restores both clips.
        assert!(f.backend.editor.as_mut().unwrap().undo(), "one undo step");
        let project = f.backend.editor.as_ref().unwrap().project();
        assert!((project.clip(f.a).unwrap().duration - 2.0).abs() < 1e-9);
        assert!((project.clip(f.b).unwrap().start - 2.0).abs() < 1e-9);
        f.backend.shutdown();
    }

    #[test]
    fn move_plan_snaps_clamps_and_commits_with_undo() {
        let mut f = fixture("move-plan");
        // No snapping: raw delta passes through, view ids identify the moved
        // clip, and the commit moves it by exactly that delta.
        let (delta, snap, view_ids) = f.backend.plan_move(&[f.c], 0.5, 100.0, false);
        assert!((delta - 0.5).abs() < 1e-9);
        assert!(snap.is_none());
        assert!(!view_ids.is_empty());
        f.backend.move_clips(&[f.c], delta).expect("move");
        let project = f.backend.editor.as_ref().unwrap().project();
        assert!((project.clip(f.c).unwrap().start - 5.0).abs() < 1e-9);
        // Clamping at zero: moving A left past the timeline start is refused
        // as a negative delta space (A is at 0).
        let (clamped, _, _) = f.backend.plan_move(&[f.a], -5.0, 100.0, false);
        assert_eq!(clamped, 0.0);
        // Snapping: C now starts at 5.0 (end 6.5); moving it -2.48 puts its
        // end at 4.02, 0.02 s from B's end at 4.0 (within 8 px at 100 px/s
        // = 0.08 s), so it snaps to B's end (delta -2.5).
        let (snapped, snap_to, _) = f.backend.plan_move(&[f.c], -2.48, 100.0, true);
        assert!((snapped - (-2.5)).abs() < 1e-9, "delta {snapped}");
        assert!((snap_to.unwrap() - 4.0).abs() < 1e-6);
        // Undo the move commit (one step).
        assert!(f.backend.editor.as_mut().unwrap().undo());
        let project = f.backend.editor.as_ref().unwrap().project();
        assert!((project.clip(f.c).unwrap().start - 4.5).abs() < 1e-9);
        f.backend.shutdown();
    }

    #[test]
    fn inspector_actions_edit_the_model_in_one_step_and_target_the_right_clip_and_track() {
        use crate::actions::{GradeField, InspectorAction, TrackSwitchView};
        let mut f = fixture("inspector-apply");
        let view_a = f.backend.ids.view_by_clip[&f.a];
        let view_b = f.backend.ids.view_by_clip[&f.b];

        // Grade: exposure on the selected video clip, one undo step.
        f.backend.set_selection(vec![f.a]);
        let _ = f.backend.snapshot();
        f.backend
            .inspector_apply(&InspectorAction::Grade {
                field: GradeField::Exposure,
                value: 0.75,
            })
            .expect("grade");
        let project = f.backend.editor.as_ref().unwrap().project();
        assert!((project.clip(f.a).unwrap().grade.as_ref().unwrap().exposure - 0.75).abs() < 1e-9);
        assert!(f.backend.editor.as_mut().unwrap().undo(), "grade undo");
        assert!(
            f.backend
                .editor
                .as_ref()
                .unwrap()
                .project()
                .clip(f.a)
                .unwrap()
                .grade
                .is_none()
        );

        // Transition actions target the clip named by the action
        // (`TransitionDetail.clip_id`), not whatever re-resolution would
        // pick from the selection/playhead (here: selection is C, playhead 0).
        f.backend.set_selection(vec![f.c]);
        f.backend.playhead = 0.0;
        f.backend
            .inspector_apply(&InspectorAction::SetTransitionDuration {
                clip: view_b,
                duration: 1.25,
            })
            .expect("transition duration");
        f.backend
            .inspector_apply(&InspectorAction::SetTransitionKind {
                clip: view_b,
                kind: "wipe".into(),
            })
            .expect("transition kind");
        let project = f.backend.editor.as_ref().unwrap().project();
        let tr = project
            .clip(f.b)
            .unwrap()
            .transition_in
            .clone()
            .expect("transition");
        assert!((tr.duration - 1.25).abs() < 1e-9);
        assert_eq!(tr.kind, editroom_project::TransitionKind::Wipe);
        assert!(project.clip(f.c).unwrap().transition_in.is_none());

        // AUDIO MUTE acts on the audio target's track (the linked twin on
        // A1), not on the picture clip's video track.
        f.backend.set_selection(vec![f.a]);
        let _ = f.backend.snapshot();
        f.backend
            .inspector_apply(&InspectorAction::TrackSwitch {
                switch: TrackSwitchView::Muted,
                on: true,
                audio: true,
            })
            .expect("audio mute");
        let project = f.backend.editor.as_ref().unwrap().project();
        assert!(
            project
                .audio_tracks
                .iter()
                .find(|t| t.id == f.audio_track)
                .unwrap()
                .muted
        );
        assert!(
            !project
                .video_tracks
                .iter()
                .find(|t| t.id == f.video_track)
                .unwrap()
                .muted,
            "the video track is not muted by the AUDIO section"
        );
        let view = f.backend.snapshot();
        let detail = view.inspector.detail.as_ref().expect("detail");
        assert!(detail.track_muted, "detail shows the audio track's mute");
        assert!(
            detail.track_is_audio,
            "audio controls point at the audio track"
        );
        let _ = view_a;
        f.backend.shutdown();
    }

    #[test]
    fn waveform_mapping_keeps_peaks_and_rate() {
        // The view's waveform is the editor's RMS series at its own rate.
        let source = editroom_media::Waveform {
            peaks_per_second: 50,
            min: vec![-0.5, -0.25],
            max: vec![0.5, 0.25],
            rms: vec![0.3, 0.1],
        };
        let mapped = Waveform {
            peaks: source.rms.clone(),
            peaks_per_second: source.peaks_per_second as f64,
        };
        assert_eq!(mapped.peaks, vec![0.3, 0.1]);
        assert_eq!(mapped.peaks_per_second, 50.0);
    }
    #[test]
    fn pause_stops_a_playing_transport() {
        let mut backend = EditorBackend::new(Editor::empty());
        backend.playing = true;
        Backend::pause(&mut backend);
        assert!(!backend.playing, "pause turns a playing transport off");
        // Pausing an already paused backend is a no-op.
        Backend::pause(&mut backend);
        assert!(!backend.playing);
        backend.shutdown();
    }

    #[test]
    fn inspector_text_transform_and_blend_actions_go_through_the_editor_setters() {
        let mut f = fixture("inspector-text-transform");
        // Geometry on the video clip: scale, position, rotation, opacity and
        // blend mode all land in the model through the public setters.
        f.backend.set_selection(vec![f.a]);
        let _ = f.backend.snapshot();
        f.backend
            .inspector_apply(&InspectorAction::SetTransformScale(1.5))
            .expect("scale");
        f.backend
            .inspector_apply(&InspectorAction::SetTransformOffset {
                x: Some(0.1),
                y: Some(-0.05),
            })
            .expect("offset");
        f.backend
            .inspector_apply(&InspectorAction::SetTransformRotation(15.0))
            .expect("rotation");
        f.backend
            .inspector_apply(&InspectorAction::SetOpacity(75.0))
            .expect("opacity");
        f.backend
            .inspector_apply(&InspectorAction::SetBlendMode("multiply".into()))
            .expect("blend mode");
        {
            let project = f.backend.editor.as_ref().unwrap().project();
            let clip = project.clip(f.a).unwrap();
            let tf = clip.transform.as_ref().expect("transform");
            assert!((tf.scale - 1.5).abs() < 1e-9);
            assert!((tf.x - 0.1).abs() < 1e-9);
            assert!((tf.y + 0.05).abs() < 1e-9);
            assert_eq!(
                tf.other.get("rotation").and_then(|v| v.as_f64()),
                Some(15.0)
            );
            let blend = clip.blend.as_ref().expect("blend");
            assert!(blend.on);
            assert_eq!(blend.mode, editroom_project::BlendMode::Multiply);
            assert!((blend.opacity - 75.0).abs() < 1e-9);
        }
        // The snapshot exposes the same numbers to the inspector.
        let view = f.backend.snapshot();
        let detail = view.inspector.detail.as_ref().expect("detail");
        let tf = detail.transform.as_ref().expect("transform detail");
        assert!((tf.scale - 1.5).abs() < 1e-9);
        assert!((tf.rotation - 15.0).abs() < 1e-9);
        assert!((tf.opacity - 0.75).abs() < 1e-9);
        assert_eq!(tf.blend_mode, "Multiply");
        // An unknown blend mode is refused and changes nothing.
        assert!(
            f.backend
                .inspector_apply(&InspectorAction::SetBlendMode("nope".into()))
                .is_err()
        );
        // Undo reverts the blend-mode step only (one step per action).
        f.backend
            .inspector_apply(&InspectorAction::SetTransformReset)
            .expect("reset");
        assert!(
            f.backend
                .editor
                .as_ref()
                .unwrap()
                .project()
                .clip(f.a)
                .unwrap()
                .transform
                .is_none()
        );
        // Titles: every text-style action goes through set_text_style /
        // set_text_string and shows up in the detail.
        let text_id = f
            .backend
            .editor
            .as_mut()
            .unwrap()
            .add_text(0.0)
            .expect("add text");
        f.backend.set_selection(vec![text_id]);
        let _ = f.backend.snapshot();
        for action in [
            InspectorAction::SetTextString("Hello".into()),
            InspectorAction::SetTextFont("Helvetica".into()),
            InspectorAction::SetTextBold(false),
            InspectorAction::SetTextSize(150.0),
            InspectorAction::SetTextColorHex("#FF8000".into()),
            InspectorAction::SetTextPosition {
                x: Some(0.25),
                y: Some(0.4),
            },
            InspectorAction::SetTextTracking(Some(12.5)),
            InspectorAction::SetTextOutline(true),
            InspectorAction::SetTextShadow(true),
        ] {
            f.backend.inspector_apply(&action).expect("text action");
        }
        {
            let project = f.backend.editor.as_ref().unwrap().project();
            let style = &project.clip(text_id).unwrap().text;
            assert_eq!(style.string, "Hello");
            assert_eq!(style.font_name, "Helvetica");
            assert!(!style.bold);
            assert!((style.size - 150.0).abs() < 1e-9);
            assert!((style.color.r - 1.0).abs() < 0.01);
            assert!((style.color.g - 0.50196).abs() < 0.01);
            assert!((style.x - 0.25).abs() < 1e-9);
            assert!((style.y - 0.4).abs() < 1e-9);
            assert_eq!(style.tracking, Some(12.5));
            assert!(style.shows_outline());
            assert!(style.shows_shadow());
        }
        // A bad colour is refused and leaves the style untouched.
        assert!(
            f.backend
                .inspector_apply(&InspectorAction::SetTextColorHex("red".into()))
                .is_err()
        );
        let view = f.backend.snapshot();
        let detail = view.inspector.detail.as_ref().expect("detail");
        let text = detail.text.as_ref().expect("text detail");
        assert_eq!(text.string, "Hello");
        assert_eq!(text.tracking, Some(12.5));

        // Sound clips have no picture: no GEOMETRY detail, and transform /
        // text actions are refused by the editor.
        f.backend.set_selection(vec![f.audio_clip]);
        let view = f.backend.snapshot();
        let detail = view.inspector.detail.as_ref().expect("audio detail");
        assert!(
            detail.transform.is_none(),
            "audio clips never show a GEOMETRY section"
        );
        assert!(detail.text.is_none());
        assert!(
            f.backend
                .inspector_apply(&InspectorAction::SetTransformScale(1.5))
                .is_err()
        );
        assert!(
            f.backend
                .inspector_apply(&InspectorAction::SetTextString("x".into()))
                .is_err()
        );
        f.backend.shutdown();
    }

    #[test]
    fn lut_actions_and_the_inspector_agree_without_a_file_suffix() {
        let mut f = fixture("lut-look-rule");
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().expect("cwd").join("target"));
        let dir = base.join("editroom-app-tests").join("lut-look-rule");
        std::fs::create_dir_all(&dir).expect("scratch dir");
        // A valid cube at a path with NO `.cube` suffix: the Load path and
        // the inspector's LUT recognition must agree on it (issue 8).
        let cube = dir.join("swap.lut");
        std::fs::write(
            &cube,
            "TITLE \"swap\"\nLUT_3D_SIZE 2\n0 0 0\n0 0 1\n0 1 0\n0 1 1\n1 0 0\n1 0 1\n1 1 0\n1 1 1\n",
        )
        .expect("write cube");
        f.backend.set_selection(vec![f.a]);
        let _ = f.backend.snapshot();
        f.backend
            .inspector_apply(&InspectorAction::SetLut {
                path: Some(cube.display().to_string()),
            })
            .expect("SetLut accepts a cube without the suffix");
        let view = f.backend.snapshot();
        let detail = view.inspector.detail.as_ref().expect("detail");
        let lut = detail.lut.as_ref().expect("the inspector shows the LUT");
        assert!(lut.ok, "{}", lut.summary);
        assert!(lut.summary.contains("3D"), "{}", lut.summary);
        // A built-in look name is a look, not a LUT path (the original
        // GradeBaker rule: built-in name first, anything else a file path).
        assert!(!crate::actions::look_is_lut("Golden hour"));
        assert!(crate::actions::look_is_lut(&cube.display().to_string()));
        assert!(crate::actions::look_is_lut("  ").eq(&false));
        f.backend
            .inspector_apply(&InspectorAction::Look(Some("Golden hour".into())))
            .expect("built-in look");
        let view = f.backend.snapshot();
        let detail = view.inspector.detail.as_ref().expect("detail");
        assert!(
            detail.lut.is_none(),
            "a built-in look is not shown as a LUT"
        );
        assert_eq!(detail.grade.look.as_deref(), Some("Golden hour"));
        // Anything that is not a built-in look is tried as a LUT file; an
        // unreadable one is refused with the reason, not stored silently.
        let err = f
            .backend
            .inspector_apply(&InspectorAction::Look(Some(
                dir.join("missing.lut").display().to_string(),
            )))
            .expect_err("an unreadable LUT path is refused");
        assert!(err.contains("LUT"), "{err}");
        // SetLut on the same path is refused the same way.
        assert!(
            f.backend
                .inspector_apply(&InspectorAction::SetLut {
                    path: Some(dir.join("missing.lut").display().to_string()),
                })
                .is_err()
        );
        f.backend.shutdown();
    }

    #[test]
    fn skimming_previews_a_frame_without_moving_the_playhead() {
        let mut f = fixture("skim-preview");
        // The playhead sits at 1.5 s; skimming 3.5 s must not move it.
        f.backend.seek(1.5);
        let _ = f.backend.snapshot();
        assert_eq!(f.backend.playhead, 1.5);
        f.backend.set_skim(Some(3.5));
        let view = f.backend.snapshot();
        assert!(
            (view.transport.position - 1.5).abs() < 1e-9,
            "the playhead stays"
        );
        assert_eq!(f.backend.skim_time, Some(3.5));
        // Skimming clamps to the timeline and clears on request.
        f.backend.set_skim(Some(1e9));
        assert_eq!(f.backend.skim_time, Some(6.0));
        f.backend.set_skim(None);
        assert_eq!(f.backend.skim_time, None);
        // A seek ends skimming.
        f.backend.set_skim(Some(2.5));
        f.backend.seek(0.5);
        assert_eq!(f.backend.skim_time, None);
        // Space while skimming plays from the skimmer (the original's default
        // `playFromSkimmer = true`) and clears it. Driven through
        // `start_playback_with(true)` rather than `toggle_play`, whose hot-read
        // of the user's `app.playFromSkimmer` setting would make this test
        // depend on the real settings file.
        f.backend.seek(0.5);
        f.backend.set_skim(Some(2.5));
        f.backend.start_playback_with(true);
        assert_eq!(f.backend.skim_time, None);
        assert!(
            (f.backend.playhead - 2.5).abs() < 1e-9,
            "playback starts from the skimmer, playhead = {}",
            f.backend.playhead
        );
        Backend::pause(&mut f.backend);
        // `--play` without a skimmer plays from the playhead as before.
        f.backend.seek(1.0);
        Backend::start_playback(&mut f.backend);
        assert_eq!(f.backend.skim_time, None);
        assert!((f.backend.playhead - 1.0).abs() < 1e-9);
        Backend::pause(&mut f.backend);
        f.backend.shutdown();
    }

    #[test]
    fn play_from_skimmer_switches_between_skimmer_and_playhead() {
        let mut f = fixture("play-from-skimmer");
        // The `app.playFromSkimmer` setting (default on) picks where Space
        // starts playback while skimming: the skimmer (on) or the playhead
        // (off). Both branches clear the skimmer.
        f.backend.seek(1.5);
        let _ = f.backend.snapshot();
        f.backend.set_skim(Some(3.5));
        f.backend.start_playback_with(false);
        assert_eq!(f.backend.skim_time, None);
        assert!(
            (f.backend.playhead - 1.5).abs() < 1e-9,
            "playFromSkimmer off keeps the playhead: {}",
            f.backend.playhead
        );
        Backend::pause(&mut f.backend);
        f.backend.seek(1.5);
        f.backend.set_skim(Some(3.5));
        f.backend.start_playback_with(true);
        assert_eq!(f.backend.skim_time, None);
        assert!(
            (f.backend.playhead - 3.5).abs() < 1e-9,
            "playFromSkimmer on starts from the skimmer: {}",
            f.backend.playhead
        );
        Backend::pause(&mut f.backend);
        // The settings key exists with the original's default (true); the
        // hot-read path in `start_playback` uses `Settings::current()` on
        // every play.
        let key = editroom_settings::keys::lookup(editroom_settings::keys::app::PLAY_FROM_SKIMMER)
            .expect("app.playFromSkimmer is a known settings key");
        assert_eq!(key.kind, editroom_settings::Kind::Bool);
        assert_eq!(key.default, editroom_settings::Value::Bool(true));
        f.backend.shutdown();
    }

    #[test]
    fn track_and_clip_wiring_methods_edit_one_step_and_keep_fade_curves() {
        use editroom_project::FadeCurve;
        let mut f = fixture("wire6-backend-wiring");

        // Track view ids map to editor tracks (a snapshot mints them).
        let view = f.backend.snapshot();
        let video_view = view
            .timeline
            .tracks
            .iter()
            .find(|track| track.kind == TrackKind::Video)
            .expect("video track view")
            .id;
        let audio_view = view
            .timeline
            .tracks
            .iter()
            .find(|track| track.kind == TrackKind::Audio)
            .expect("audio track view")
            .id;
        assert_ne!(video_view, audio_view);

        // Track switches: one undo step, and the editor's kind rules apply
        // through the view id.
        Backend::set_track_switch(
            &mut f.backend,
            audio_view,
            editroom_editor::TrackSwitch::Muted,
            true,
        )
        .expect("mute through the view id");
        assert_eq!(
            f.backend
                .editor
                .as_ref()
                .unwrap()
                .project()
                .audio_tracks
                .iter()
                .filter(|track| track.muted)
                .count(),
            1
        );
        assert!(
            Backend::set_track_switch(
                &mut f.backend,
                audio_view,
                editroom_editor::TrackSwitch::Hidden,
                true,
            )
            .is_err(),
            "Hidden is a video-track switch"
        );
        assert!(f.backend.editor.as_mut().unwrap().undo());
        assert!(
            f.backend
                .editor
                .as_ref()
                .unwrap()
                .project()
                .audio_tracks
                .iter()
                .all(|track| !track.muted)
        );
        Backend::set_track_switch(
            &mut f.backend,
            video_view,
            editroom_editor::TrackSwitch::Locked,
            true,
        )
        .expect("lock a video track");
        assert!(
            f.backend
                .editor
                .as_ref()
                .unwrap()
                .project()
                .video_tracks
                .iter()
                .any(|track| track.locked)
        );
        assert!(f.backend.editor.as_mut().unwrap().undo());

        // Track gain: one undo step.
        Backend::set_track_gain(&mut f.backend, audio_view, -4.5).expect("track gain");
        assert!(
            f.backend
                .editor
                .as_ref()
                .unwrap()
                .project()
                .audio_tracks
                .iter()
                .any(|track| (track.gain_db + 4.5).abs() < 1e-9)
        );
        assert!(f.backend.editor.as_mut().unwrap().undo());
        assert!(
            f.backend
                .editor
                .as_ref()
                .unwrap()
                .project()
                .audio_tracks
                .iter()
                .all(|track| track.gain_db.abs() < 1e-9)
        );
        // Track gain applies to audio tracks only, like the switch rules.
        assert!(
            Backend::set_track_gain(&mut f.backend, video_view, -1.0).is_err(),
            "a video track has no gain"
        );
        assert!(
            f.backend
                .editor
                .as_ref()
                .unwrap()
                .project()
                .video_tracks
                .iter()
                .all(|track| track.gain_db.abs() < 1e-9)
        );

        // Clip gain: one undo step.
        Backend::set_clip_gain(&mut f.backend, f.audio_clip, -3.5).expect("clip gain");
        assert!(
            (f.backend
                .editor
                .as_ref()
                .unwrap()
                .project()
                .clip(f.audio_clip)
                .unwrap()
                .gain_db
                + 3.5)
                .abs()
                < 1e-9
        );
        assert!(f.backend.editor.as_mut().unwrap().undo());
        assert_eq!(
            f.backend
                .editor
                .as_ref()
                .unwrap()
                .project()
                .clip(f.audio_clip)
                .unwrap()
                .gain_db,
            0.0
        );

        // Clip fades: the backend's set_fade edits the lengths and keeps the
        // existing curves, one undo step.
        f.backend
            .editor
            .as_mut()
            .unwrap()
            .set_fade(
                f.a,
                0.5,
                0.5,
                Some(FadeCurve::EaseIn),
                Some(FadeCurve::Smooth),
            )
            .expect("seed curves");
        Backend::set_fade(&mut f.backend, f.a, 0.75, 0.25).expect("fade");
        {
            let project = f.backend.editor.as_ref().unwrap().project();
            let clip = project.clip(f.a).unwrap();
            assert!((clip.fade_in - 0.75).abs() < 1e-9);
            assert!((clip.fade_out - 0.25).abs() < 1e-9);
            assert_eq!(clip.in_curve(), FadeCurve::EaseIn);
            assert_eq!(clip.out_curve(), FadeCurve::Smooth);
        }
        assert!(f.backend.editor.as_mut().unwrap().undo());
        {
            let project = f.backend.editor.as_ref().unwrap().project();
            let clip = project.clip(f.a).unwrap();
            assert!((clip.fade_in - 0.5).abs() < 1e-9);
            assert!((clip.fade_out - 0.5).abs() < 1e-9);
        }
        assert!(f.backend.editor.as_mut().unwrap().undo());
        {
            let project = f.backend.editor.as_ref().unwrap().project();
            let clip = project.clip(f.a).unwrap();
            assert_eq!(clip.fade_in, 0.0);
            assert_eq!(clip.fade_out, 0.0);
        }

        // Clip view ids resolve for the drag previews.
        let snapshot = f.backend.timeline().expect("timeline");
        let audio_row = snapshot
            .clips
            .iter()
            .find(|row| row.id == f.audio_clip)
            .expect("audio row");
        assert!(f.backend.clip_view_id(audio_row.id).is_some());

        // With no open project the missing-project error wins over an
        // unknown track view id.
        f.backend.editor = None;
        assert_eq!(
            Backend::set_track_gain(&mut f.backend, 12345, 0.0).unwrap_err(),
            "no project is open"
        );
        assert_eq!(
            Backend::set_track_switch(
                &mut f.backend,
                12345,
                editroom_editor::TrackSwitch::Muted,
                true,
            )
            .unwrap_err(),
            "no project is open"
        );
        f.backend.shutdown();
    }

    /// Issue 43: a background folder Sync job that changes nothing (the
    /// window-activation path) must not commit an open live edit as its own
    /// step — otherwise Undo over a caption text session lands on an
    /// intermediate draft (the once-seen E2E `cmd-z` restoring
    /// "quick brown f"). The fix sits in `Editor::apply_folder_plan` (a
    /// no-op plan is applied to a staged copy and leaves the live session
    /// alone); this drives the real worker path end to end.
    #[test]
    fn a_noop_folder_sync_job_does_not_split_an_open_live_edit() {
        fn wait_media(backend: &mut EditorBackend) {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while backend.media_io.is_some() && std::time::Instant::now() < deadline {
                backend.refresh();
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(backend.media_io.is_none(), "the sync worker finished");
        }
        let mut backend = EditorBackend::new(Editor::empty());
        backend.add_marker(1.0);
        let marker = backend.editor.as_ref().expect("editor").project().markers()[0].id;
        backend.rename_marker(marker, "One").expect("rename");
        // Window activation starts the Sync job; nothing on disk changed, so
        // its plan is empty. Completing it must leave the session open.
        backend.sync_folders();
        assert!(backend.media_io.is_some(), "the sync job starts");
        wait_media(&mut backend);
        let history: Vec<String> = backend
            .editor
            .as_ref()
            .expect("editor")
            .history()
            .labels()
            .map(str::to_owned)
            .collect();
        assert_eq!(history, ["Add Marker"], "the no-op sync records nothing");
        // The second half of the rename joins the same session, so the
        // whole typing is ONE undo step.
        backend.rename_marker(marker, "Two").expect("rename again");
        backend.end_live_edit();
        let history: Vec<String> = backend
            .editor
            .as_ref()
            .expect("editor")
            .history()
            .labels()
            .map(str::to_owned)
            .collect();
        assert_eq!(history, ["Add Marker", "Rename Marker"]);
        backend.undo();
        assert_eq!(
            backend.timeline().expect("timeline").markers[0].name,
            "Marker 1",
            "one undo goes back before the whole live session"
        );
    }

    /// The app-side guard removed in review P2-1 would have been wrong: the
    /// Sync job also follows directly imported media renamed on disk (by
    /// bookmark — plan_sync step 2), which does not depend on linked
    /// folders. Window activation must still relink it.
    #[cfg(target_os = "macos")]
    #[test]
    fn window_activation_sync_relinks_directly_imported_media_without_linked_folders() {
        fn tiny_wav() -> Vec<u8> {
            let samples = vec![0u8; 160];
            let data_len = samples.len() as u32;
            let mut out = Vec::new();
            out.extend_from_slice(b"RIFF");
            out.extend_from_slice(&(36 + data_len).to_le_bytes());
            out.extend_from_slice(b"WAVEfmt ");
            out.extend_from_slice(&16u32.to_le_bytes());
            out.extend_from_slice(&1u16.to_le_bytes());
            out.extend_from_slice(&1u16.to_le_bytes());
            out.extend_from_slice(&8000u32.to_le_bytes());
            out.extend_from_slice(&16000u32.to_le_bytes());
            out.extend_from_slice(&2u16.to_le_bytes());
            out.extend_from_slice(&16u16.to_le_bytes());
            out.extend_from_slice(b"data");
            out.extend_from_slice(&data_len.to_le_bytes());
            out.extend_from_slice(&samples);
            out
        }
        fn wait_media(backend: &mut EditorBackend) {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while backend.media_io.is_some() && std::time::Instant::now() < deadline {
                backend.refresh();
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(backend.media_io.is_none(), "the media worker finished");
        }
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!(
            "editroom-app-direct-file-sync-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let before = dir.join("clip.wav");
        std::fs::write(&before, tiny_wav()).expect("wav");
        let mut backend = EditorBackend::new(Editor::empty());
        // A directly imported file: no linked folder at all.
        backend
            .import(std::slice::from_ref(&before))
            .expect("start import");
        wait_media(&mut backend);
        let view = backend.refresh();
        assert!(view.folders.is_empty(), "no linked folder");
        assert_eq!(view.library.len(), 1);
        let id = backend.editor.as_ref().expect("editor").project().assets[0].id;
        assert!(
            backend
                .editor
                .as_ref()
                .expect("editor")
                .project()
                .asset(id)
                .is_some_and(|asset| asset.bookmark.is_some()),
            "the imported file carries a bookmark"
        );
        // The user renames it on disk, then comes back to the window.
        let renamed = dir.join("clip-renamed.wav");
        std::fs::rename(&before, &renamed).expect("rename");
        backend.sync_folders();
        assert!(
            backend.media_io.is_some(),
            "window activation still starts the Sync job without linked folders"
        );
        wait_media(&mut backend);
        let view = backend.refresh();
        let asset = backend
            .editor
            .as_ref()
            .expect("editor")
            .project()
            .asset(id)
            .expect("same item")
            .clone();
        assert_eq!(
            asset.path,
            editroom_project::folders::standardized_path(&renamed.to_string_lossy()),
            "the directly imported item follows the rename"
        );
        assert_eq!(asset.name, "clip-renamed", "its default name follows too");
        assert_eq!(view.library.len(), 1, "no second item, no offline copy");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

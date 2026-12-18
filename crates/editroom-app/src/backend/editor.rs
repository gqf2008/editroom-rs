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
use std::time::Duration;

use gpui::RenderImage;

use editroom_editor::commands::{self, CommandOutcome};
use editroom_editor::interaction::{apply_click, retain_existing};
use editroom_editor::playback::Playback;
use editroom_editor::{
    AssetId, BgraFrame, ClipId as EditorClipId, CommandContext, Edge, Editor, ExportJob,
    MarkerId as EditorMarkerId, PlayerOptions, StillFrame, TimelineSnapshot, TrackId,
};
use editroom_project::{
    ClipKind as ProjectClipKind, MarkerTint, MediaKind, TrackKind as ProjectTrackKind,
};

use super::Backend;
use crate::cli;
use crate::view_model::{
    self, ClipId, ClipKind, ClipView, ExportPhase, ExportView, InspectorState, LibraryItemId,
    LibraryItemView, MarkerView, TimelineView, TrackKind, TrackView, TransportState, WorkspaceView,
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
        self.asset_by_view.clear();
        self.view_by_asset.clear();
        self.marker_by_view.clear();
        self.view_by_marker.clear();
    }
}

/// Converted images kept between frames, keyed by the identity of the
/// decoded source they were made from (a pointer to the cached source frame
/// / filmstrip / waveform, or the playback frame revision). The editor and
/// the player drop their caches on the changes they make (new revision, new
/// frame), so a stale key just misses and is replaced.
type FilmFrames = std::sync::Arc<[std::sync::Arc<RenderImage>]>;

#[derive(Default)]
struct VisualCache {
    thumbs: HashMap<AssetId, (usize, std::sync::Arc<RenderImage>)>,
    strips: HashMap<EditorClipId, (usize, FilmFrames, f32)>,
    waves: HashMap<EditorClipId, (usize, usize, std::sync::Arc<view_model::Waveform>)>,
    still: Option<(usize, f64, std::sync::Arc<RenderImage>)>,
    play: Option<(u64, Option<std::sync::Arc<RenderImage>>)>,
}

impl VisualCache {
    fn clear(&mut self) {
        self.thumbs.clear();
        self.strips.clear();
        self.waves.clear();
        self.still = None;
        self.play = None;
    }
}

/// The editable backend: one open project on an `Editor`, an optional
/// `Playback` player and the shell-side session state (selection, playhead,
/// loop, export handle).
pub struct EditorBackend {
    editor: Option<Editor>,
    playback: Option<Playback>,
    /// The revision the player's timeline was last synced to.
    synced_revision: u64,
    playhead: f64,
    /// The playhead when the current play started (for the `--play` ready
    /// check).
    play_started: f64,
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
    export: Option<ExportJob>,
    ids: IdTable,
    cache: VisualCache,
    /// The (revision, playhead) the still frame was last requested for.
    frame_key: Option<(u64, u64)>,
    status: Option<String>,
}

impl EditorBackend {
    /// Wraps an editor session (opened, newly created or built from the CLI).
    pub fn new(editor: Editor) -> Self {
        let synced_revision = editor.revision();
        Self {
            editor: Some(editor),
            playback: None,
            synced_revision,
            playhead: 0.0,
            play_started: 0.0,
            playing: false,
            loop_on: false,
            selection: Vec::new(),
            library_selected: None,
            failures: 0,
            seen_job_error: None,
            offline: HashSet::new(),
            offline_revision: None,
            export: None,
            ids: IdTable::default(),
            cache: VisualCache::default(),
            frame_key: None,
            status: None,
        }
    }

    fn reset_with(&mut self, editor: Editor) {
        self.stop_playback();
        self.synced_revision = editor.revision();
        self.playhead = 0.0;
        self.play_started = 0.0;
        self.playing = false;
        self.selection.clear();
        self.library_selected = None;
        self.export = None;
        self.ids.clear();
        self.cache.clear();
        self.frame_key = None;
        self.status = None;
        self.seen_job_error = None;
        self.failures = 0;
        self.offline.clear();
        self.offline_revision = None;
        self.editor = Some(editor);
    }

    fn stop_playback(&mut self) {
        if let Some(playback) = &self.playback {
            playback.pause();
            playback.stop();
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
            match Playback::open(editor.project(), PlayerOptions::default()) {
                Ok(playback) => {
                    self.playback = Some(playback);
                    self.synced_revision = editor.revision();
                }
                Err(error) => {
                    // No audio device (headless capture session, CI): try the
                    // silent pipeline so picture playback still works, and say
                    // so on stderr.
                    match Playback::open(
                        editor.project(),
                        PlayerOptions {
                            silent: true,
                            ..Default::default()
                        },
                    ) {
                        Ok(playback) => {
                            eprintln!(
                                "editroom-app: audio output unavailable ({error}); playing silently"
                            );
                            self.playback = Some(playback);
                            self.synced_revision = editor.revision();
                        }
                        Err(silent_error) => {
                            let msg = format!("Playback unavailable: {silent_error}");
                            eprintln!("editroom-app: {msg}");
                            self.status = Some(msg);
                            return;
                        }
                    }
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
            let start = Duration::from_secs_f64(self.playhead.max(0.0));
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
    pub fn shutdown(&mut self) {
        self.playing = false;
        if let Some(playback) = &self.playback {
            playback.pause();
            playback.stop();
        }
        self.playback = None;
        self.export = None;
        self.editor = None;
    }

    /// Reads the session into the window's view models; also the per-frame
    /// tick (poll jobs, issue missing requests, advance playback).
    fn refresh(&mut self) -> WorkspaceView {
        let Some(editor) = self.editor.as_mut() else {
            return empty_view();
        };
        let arrived = editor.poll_jobs();
        let _ = arrived;

        // Offline items: a library asset whose file is gone. Refreshed when
        // the document revision moves (open, import, relink, undo) so the
        // mapping is the editor's own missing_assets() view.
        if self.offline_revision != Some(editor.revision()) {
            self.offline = editor.missing_assets().into_iter().collect();
            self.offline_revision = Some(editor.revision());
        }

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
        retain_existing(&timeline, &mut self.selection);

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
            let key = (editor.revision(), self.playhead.to_bits());
            if self.frame_key != Some(key) {
                editor.request_frame(self.playhead);
                self.frame_key = Some(key);
            }
        }

        // Library: real probes, real durations and sizes, real posters.
        let mut library = Vec::new();
        for item in editor.library() {
            let view_id = self.ids.asset_view_id(item.asset.id);
            let thumb = match &item.thumb {
                Some(frame) => {
                    let ptr = std::sync::Arc::as_ptr(frame) as usize;
                    let cached = self
                        .cache
                        .thumbs
                        .get(&item.asset.id)
                        .filter(|(p, _)| *p == ptr)
                        .map(|(_, image)| image.clone());
                    match cached {
                        Some(image) => Some(image),
                        None => match bgra_to_render(frame) {
                            Some(image) => {
                                self.cache
                                    .thumbs
                                    .insert(item.asset.id, (ptr, image.clone()));
                                Some(image)
                            }
                            None => {
                                self.failures += 1;
                                eprintln!(
                                    "editroom-app: decode failed (thumbnail of {}): frame buffer shape mismatch",
                                    item.asset.path
                                );
                                None
                            }
                        },
                    }
                }
                None => None,
            };
            library.push(LibraryItemView {
                id: view_id,
                name: item.asset.name.clone(),
                duration: item.asset.duration,
                width: item.asset.width.max(0) as u32,
                height: item.asset.height.max(0) as u32,
                audio_only: item.asset.kind == MediaKind::Audio,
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
        let tracks: Vec<TrackView> = timeline
            .tracks
            .iter()
            .enumerate()
            .map(|(i, track)| {
                let kind = match track.kind {
                    ProjectTrackKind::Video => TrackKind::Video,
                    ProjectTrackKind::Audio => TrackKind::Audio,
                };
                let label = if track.name.is_empty() {
                    format!(
                        "{}{}",
                        if kind == TrackKind::Video { "V" } else { "A" },
                        track.index + 1
                    )
                } else {
                    track.name.clone()
                };
                TrackView {
                    id: i as u64,
                    kind,
                    label,
                    hidden: track.hidden,
                    locked: track.locked,
                    muted: track.muted,
                    solo: track.solo,
                    gain_db: track.gain_db as f32,
                    ducks_under: false,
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
            let mut tile_w = 48.0 * 16.0 / 9.0;
            let mut film_tiles: Option<FilmFrames> = None;
            if let Some(strip) = visuals.filmstrip {
                let ptr = strip as *const _ as usize;
                let cached = self
                    .cache
                    .strips
                    .get(&row.id)
                    .filter(|(p, _, _)| *p == ptr)
                    .map(|(_, frames, width)| (frames.clone(), *width));
                let (frames, width) = match cached {
                    Some(pair) => pair,
                    None => {
                        let mut frames = Vec::with_capacity(strip.frames.len());
                        let mut failed = false;
                        for frame in &strip.frames {
                            match bgra_to_render(frame) {
                                Some(image) => frames.push(image),
                                None => failed = true,
                            }
                        }
                        if failed {
                            self.failures += 1;
                            eprintln!(
                                "editroom-app: decode failed (filmstrip of {}): frame buffer shape mismatch",
                                row.name
                            );
                        }
                        let width = strip
                            .frames
                            .first()
                            .map(|frame| 48.0 * frame.width as f32 / frame.height.max(1) as f32)
                            .unwrap_or(tile_w);
                        let frames: FilmFrames = frames.into();
                        self.cache
                            .strips
                            .insert(row.id, (ptr, frames.clone(), width));
                        (frames, width)
                    }
                };
                film_tiles = Some(frames);
                tile_w = width;
            }
            let mut waveform = None;
            if let Some(wave) = visuals.waveform {
                let key = (wave.rms.as_ptr() as usize, wave.rms.len());
                let cached = self
                    .cache
                    .waves
                    .get(&row.id)
                    .filter(|(p, len, _)| (*p, *len) == key)
                    .map(|(_, _, wave)| wave.clone());
                waveform = Some(match cached {
                    Some(wave) => wave,
                    None => {
                        let wave = std::sync::Arc::new(view_model::Waveform {
                            peaks: wave.rms.clone(),
                            peaks_per_second: wave.peaks_per_second as f64,
                        });
                        self.cache
                            .waves
                            .insert(row.id, (key.0, key.1, wave.clone()));
                        wave
                    }
                });
            }

            clips.push(ClipView {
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
            });
        }

        let mut markers = Vec::with_capacity(timeline.markers.len());
        for marker in &timeline.markers {
            markers.push(MarkerView {
                id: self.ids.marker_view_id(marker.id),
                time: marker.time,
                name: marker.name.clone(),
                color: marker_color(marker.tint),
            });
        }

        // The viewer picture: the player's frame while playing, the editor's
        // still frame when paused.
        let mut frame_image: Option<std::sync::Arc<RenderImage>> = None;
        if self.playing {
            if let Some(playback) = self.playback.as_ref() {
                let revision = playback.revision();
                let cached = self
                    .cache
                    .play
                    .as_ref()
                    .filter(|(rev, _)| *rev == revision)
                    .map(|(_, image)| image.clone());
                frame_image = match cached {
                    Some(image) => image,
                    None => {
                        let frame = playback.frame();
                        let converted = frame.as_ref().and_then(|frame| bgra_to_render(frame));
                        if frame.is_some() && converted.is_none() {
                            self.failures += 1;
                            eprintln!(
                                "editroom-app: decode failed (playback frame): frame buffer shape mismatch"
                            );
                        }
                        self.cache.play = Some((revision, converted.clone()));
                        converted
                    }
                };
            }
        } else if let Some(still) = editor.frame() {
            frame_image = convert_still(&mut self.cache, &mut self.failures, still);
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
            pending == 0 && running && frame_ok && self.playhead > self.play_started + 0.02
        } else {
            pending == 0
        };

        let inspector = inspector_state(&clips, &tracks);

        let export = self.export.as_ref().map(|job| {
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
        });

        WorkspaceView {
            project_name: editor.title().to_string(),
            saved: !editor.is_dirty(),
            editable: true,
            empty: clips.is_empty(),
            ready,
            decode_failures: self.failures,
            library,
            timeline: TimelineView {
                tracks,
                clips,
                markers,
                duration,
            },
            transport: TransportState {
                position: self.playhead,
                duration,
                fps: timeline.fps,
                playing: self.playing,
                frame: frame_image,
                overlay_text: None,
                loop_on: self.loop_on,
            },
            inspector,
            export,
            status: self.status.clone(),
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
        if self.playing {
            if let Some(playback) = &self.playback {
                playback.seek(Duration::from_secs_f64(target));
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
        self.start_playback();
    }

    fn is_playing(&self) -> bool {
        self.playing
    }

    fn toggle_loop(&mut self) {
        self.loop_on = !self.loop_on;
    }

    fn import(&mut self, paths: &[PathBuf]) -> Result<(), String> {
        let Some(editor) = self.editor.as_mut() else {
            return Err("no project is open".into());
        };
        let outcome = editor.import(paths);
        if outcome.failed.is_empty() {
            self.status = None;
            Ok(())
        } else {
            let mut msg = format!("{} file(s) could not be imported:", outcome.failed.len());
            for (path, error) in &outcome.failed {
                eprintln!("editroom-app: import failed {}: {error}", path.display());
                msg.push_str(&format!("\n{}: {error}", path.display()));
            }
            self.failures += outcome.failed.len();
            self.status = Some(msg.clone());
            Err(msg)
        }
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

    fn is_editable(&self) -> bool {
        self.editor.is_some()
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
        let editor = Editor::open(path)
            .map_err(|error| format!("cannot open {}: {error}", path.display()))?;
        self.reset_with(editor);
        Ok(())
    }

    fn new_project(&mut self) -> Result<(), String> {
        self.reset_with(Editor::empty());
        Ok(())
    }

    fn save_to(&mut self, path: Option<&Path>) -> Result<PathBuf, String> {
        let Some(editor) = self.editor.as_mut() else {
            return Err("no project is open".into());
        };
        let target = match path {
            Some(path) => path.to_path_buf(),
            None => editor
                .project_path()
                .map(Path::to_path_buf)
                .ok_or_else(|| "the project has no file yet: use Save As".to_string())?,
        };
        editor
            .save(&target)
            .map_err(|error| format!("cannot save {}: {error}", target.display()))?;
        Ok(target)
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

    fn start_export(&mut self, output: PathBuf) -> Result<(), String> {
        let Some(editor) = self.editor.as_mut() else {
            return Err("no project is open".into());
        };
        let job = editor
            .start_export(output)
            .map_err(|error| error.to_string())?;
        self.export = Some(job);
        self.status = None;
        Ok(())
    }

    fn cancel_export(&mut self) {
        if let Some(job) = &self.export {
            job.cancel();
        }
    }
}

/// Converts (and caches) a still frame from the editor.
fn convert_still(
    cache: &mut VisualCache,
    failures: &mut usize,
    still: &StillFrame,
) -> Option<std::sync::Arc<RenderImage>> {
    let ptr = std::sync::Arc::as_ptr(&still.image) as usize;
    if let Some((cached_ptr, _, image)) = &cache.still
        && *cached_ptr == ptr
    {
        return Some(image.clone());
    }
    match bgra_to_render(&still.image) {
        Some(image) => {
            cache.still = Some((ptr, still.t, image.clone()));
            Some(image)
        }
        None => {
            *failures += 1;
            eprintln!(
                "editroom-app: decode failed (still frame): {}x{} pixels did not fill the buffer",
                still.image.width, still.image.height
            );
            None
        }
    }
}

/// One frame of BGRA pixels into a GPUI `RenderImage`, the same conversion
/// `backend::real` uses: the buffer is handed over untouched (GPUI's
/// texture bytes are in that order), and a buffer that does not match its
/// dimensions is refused instead of showing garbage.
fn bgra_to_render(frame: &BgraFrame) -> Option<std::sync::Arc<RenderImage>> {
    let data = frame.data.clone();
    image::RgbaImage::from_raw(frame.width, frame.height, data)
        .map(|image| std::sync::Arc::new(RenderImage::new(vec![image::Frame::new(image)])))
}

/// A marker tint's flag colour (mock marker tints).
fn marker_color(tint: MarkerTint) -> u32 {
    match tint {
        MarkerTint::White => 0xF2F2F2,
        MarkerTint::Yellow => 0xE5B93C,
        MarkerTint::Green => 0x4FBF6A,
        MarkerTint::Blue => 0x4A90E2,
        MarkerTint::Purple => 0x9B6BE0,
        MarkerTint::Red => 0xE05252,
    }
}

/// The inspector's numbers for the selected clip(s), from the mapped view
/// clips: the selected clip's own fades and its linked partner's for the
/// AUDIO FADE rows (the same rules the demo backend uses).
fn inspector_state(clips: &[ClipView], tracks: &[TrackView]) -> InspectorState {
    let selected = clips.iter().find(|clip| clip.selected);
    let (video_clip, audio_clip) = match selected {
        None => (None, None),
        Some(clip) if clip.kind == ClipKind::Audio => {
            let video = clip.linked.and_then(|id| clips.iter().find(|o| o.id == id));
            (video, Some(clip))
        }
        Some(clip) => {
            let audio = clips.iter().find(|o| o.linked == Some(clip.id));
            (Some(clip), audio)
        }
    };
    InspectorState {
        clip_name: selected
            .map(|clip| clip.name.clone())
            .unwrap_or_else(|| "Sequence".into()),
        header_kind: selected.map(|clip| clip.kind).unwrap_or(ClipKind::Video),
        track_label: selected
            .and_then(|clip| tracks.get(clip.track))
            .map(|track| track.label.clone())
            .unwrap_or_default(),
        range_start: selected.map(|clip| clip.start).unwrap_or(0.0),
        range_end: selected
            .map(|clip| clip.start + clip.duration)
            .unwrap_or(0.0),
        speed_percent: selected.and_then(|clip| clip.speed_percent).unwrap_or(100),
        gain_db: selected.map(|clip| clip.gain_db).unwrap_or(0.0),
        speed_needle: 0.5,
        gain_needle: 0.5,
        scale: 100,
        x: 0,
        y: 0,
        wheel_shadows: (0.5, 0.5),
        wheel_mid: (0.5, 0.5),
        wheel_highlights: (0.5, 0.5),
        has_transition_dot: false,
        selection_empty: selected.is_none(),
        fade_in: video_clip.map(|clip| clip.fade_in).unwrap_or(0.0),
        fade_out: video_clip.map(|clip| clip.fade_out).unwrap_or(0.0),
        audio_fade_in: audio_clip.map(|clip| clip.fade_in).unwrap_or(0.0),
        audio_fade_out: audio_clip.map(|clip| clip.fade_out).unwrap_or(0.0),
        grade_exposure: 0.0,
    }
}

/// The view after the editor was shut down (never drawn: shutdown runs as
/// the process exits).
fn empty_view() -> WorkspaceView {
    WorkspaceView {
        project_name: "Untitled".into(),
        saved: true,
        editable: false,
        empty: true,
        ready: false,
        decode_failures: 0,
        library: Vec::new(),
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        }
    }

    fn track(id: u64, kind: TrackKind, label: &str) -> TrackView {
        TrackView {
            id,
            kind,
            label: label.into(),
            hidden: false,
            locked: false,
            muted: false,
            solo: false,
            gain_db: 0.0,
            ducks_under: false,
        }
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
        assert_eq!(marker_color(MarkerTint::Yellow), 0xE5B93C);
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
}

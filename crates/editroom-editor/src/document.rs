//! The document session: one open project with its undo stack, dirty flag,
//! background caches and export slot.
//!
//! Every edit method here is one call into `editroom-project` plus the
//! session duties that crate doesn't have:
//!
//! - **One user action is one undo step**, taken before the change like the
//!   original's `EditorModel.mutate` (`EditorModel.swift:958`). A step is
//!   only recorded when the document actually changed (the original returns
//!   early on `p == project`); an error leaves the document untouched and
//!   pushes nothing.
//! - **The dirty flag** is set by every change and cleared by [`Editor::open`]
//!   and [`Editor::save` (the original's `isDirty`).
//! - **A revision counter** ([`Editor::revision`]) moves with every change, so
//!   a view can rebuild its [`TimelineSnapshot`] only when it must.
//!
//! The labels are this crate's own: the original's undo stack carries none
//! (its menu just says Undo). They read as "Undo Split", "Undo Import", …

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use editroom_project::{
    AssetId, ClipId, ClipKind, ColorGrade, CopiedProperties, EditError, Equalizer, ExportSettings,
    ExportShape, FadeCurve, GradeCopy, History, Marker, MediaAsset, MoveOptions, NormalizedCrop,
    Project, RenderPlan, TrackId, TrackKind, Transition,
};

use crate::MarkerId;
use crate::error::EditorError;
use crate::export_job::ExportJob;
use crate::import::{ImportOutcome, probe_asset};
use crate::jobs::SHUTDOWN_BUDGET;
use crate::timeline_map::TimelineSnapshot;
use crate::visuals::{THUMBNAIL_WIDTH, Visuals};

/// The label of the undo step an import records.
pub const IMPORT_LABEL: &str = "Import";

const LABEL_ADD: &str = "Add to Timeline";
const LABEL_SPLIT_AT: &str = "Split at Playhead";
const LABEL_SPLIT: &str = "Split";
const LABEL_TRIM: &str = "Trim";
const LABEL_DELETE: &str = "Delete";
const LABEL_RIPPLE_DELETE: &str = "Ripple Delete";
const LABEL_ADD_MARKER: &str = "Add Marker";
const LABEL_DELETE_MARKER: &str = "Delete Marker";
const LABEL_SET_IN: &str = "Set In";
const LABEL_CLEAR_IN: &str = "Clear In";
const LABEL_SET_OUT: &str = "Set Out";
const LABEL_CLEAR_OUT: &str = "Clear Out";
const LABEL_CLEAR_IN_OUT: &str = "Clear In and Out";
const LABEL_SET_IN_OUT: &str = "Set In and Out";
const LABEL_GAIN: &str = "Set Gain";
const LABEL_RELINK: &str = "Relink";
const LABEL_MOVE: &str = "Move";
const LABEL_RIPPLE_TRIM: &str = "Ripple Trim";
const LABEL_STICKY_TRIM: &str = "Sticky Trim";
const LABEL_DETACH_AUDIO: &str = "Detach Audio";
const LABEL_FREEZE_FRAME: &str = "Freeze Frame";
const LABEL_DUPLICATE: &str = "Duplicate";
const LABEL_ADD_TEXT: &str = "Add Text";
const LABEL_ADD_SOLID: &str = "Add Solid";
const LABEL_REVERSE: &str = "Reverse";
const LABEL_SET_GRADE: &str = "Set Grade";
const LABEL_CLEAR_GRADE: &str = "Clear Grade";
const LABEL_PASTE_GRADE: &str = "Paste Grade";
const LABEL_PASTE_PROPERTIES: &str = "Paste Properties";
const LABEL_ADD_DISSOLVE: &str = "Add Dissolve";
const LABEL_SET_TRANSITION: &str = "Set Transition";
const LABEL_REMOVE_TRANSITION: &str = "Remove Transition";
const LABEL_SPEED: &str = "Set Speed";
const LABEL_RAMP: &str = "Set Speed Ramp";
const LABEL_FADES: &str = "Set Fades";
const LABEL_EQ: &str = "Set Equalizer";
const LABEL_EVEN_OUT: &str = "Even Out Levels";
const LABEL_CLOSE_GAPS: &str = "Close All Gaps";
const LABEL_DELETE_GAP: &str = "Delete Gap";
const LABEL_ADD_TRACK: &str = "Add Track";
const LABEL_REMOVE_TRACK: &str = "Remove Track";
const LABEL_RENAME_TRACK: &str = "Rename Track";
const LABEL_TRACK_GAIN: &str = "Set Track Gain";
const LABEL_DUCK: &str = "Duck Track";
const LABEL_CAPTIONS: &str = "Add Captions";
const LABEL_REMOVE_CAPTIONS: &str = "Remove Captions";
const LABEL_CAPTIONS_TRACK: &str = "Remove Caption Track";
const LABEL_CAPTION_TEXT: &str = "Edit Caption";
const LABEL_SEQUENCE: &str = "Set Sequence";
const LABEL_MATCH_SEQUENCE: &str = "Match Sequence";
const LABEL_FPS: &str = "Set Frame Rate";
const LABEL_HDR: &str = "Set Dynamic Range";
const LABEL_CLEAR_MARKERS: &str = "Clear All Markers";

/// Standard frame rates `Match Sequence to Clip` snaps to (original
/// `EditorModel.frameRates`).
pub const STANDARD_FRAME_RATES: [f64; 11] = [
    23.976, 24.0, 25.0, 29.97, 30.0, 50.0, 59.94, 60.0, 100.0, 119.88, 120.0,
];

/// The standard frame rate nearest `fps`, as the original's `standardFPS`.
pub fn standard_fps(fps: f64) -> f64 {
    if fps.is_nan() || fps <= 1.0 {
        return 30.0;
    }
    STANDARD_FRAME_RATES
        .iter()
        .copied()
        .min_by(|a, b| (a - fps).abs().total_cmp(&(b - fps).abs()))
        .unwrap_or(30.0)
}

/// Which end of a clip a trim moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// The clip's start; the source in point follows.
    Head,
    /// The clip's end; the source out point follows.
    Tail,
}

/// One of a track's on/off switches (the track header's toggles).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackSwitch {
    /// Video only: the track's clips are left out of the picture.
    Hidden,
    /// The track's sound is silent.
    Muted,
    /// Audio only: while any track is soloed, only soloed tracks are heard.
    Solo,
    /// The track's clips can't be selected, moved, trimmed or cut.
    Locked,
}

/// Where [`Editor::append_to_timeline`] puts the clips it makes.
///
/// Indices count the way the original numbers tracks: video bottom-up
/// (`0` is V1), audio top-down (`0` is A1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimelineTarget {
    /// The video track for video and image clips, `0` = V1.
    pub video_track: usize,
    /// The audio track for audio clips and the sound of video clips, `0` = A1.
    pub audio_track: usize,
}

impl Default for TimelineTarget {
    /// V1 and A1.
    fn default() -> Self {
        TimelineTarget {
            video_track: 0,
            audio_track: 0,
        }
    }
}

impl TimelineTarget {
    /// A target naming the two tracks by index.
    pub fn new(video_track: usize, audio_track: usize) -> TimelineTarget {
        TimelineTarget {
            video_track,
            audio_track,
        }
    }
}

/// A project open in the editor: document + undo stack + dirty flag + media
/// caches + background jobs + export slot. No GUI type anywhere.
///
/// Use it from one thread (the UI thread). The background work runs on a
/// small worker pool the `Editor` owns; results come back through
/// [`Editor::poll_jobs`], which a view calls once per frame before drawing.
/// Dropping the `Editor` stops the pool: workers finish the job they are on
/// and exit within about a second; an export still running is cancelled.
pub struct Editor {
    pub(crate) project: Project,
    pub(crate) history: History,
    pub(crate) project_path: Option<PathBuf>,
    pub(crate) title: String,
    pub(crate) dirty: bool,
    pub(crate) revision: u64,
    pub(crate) visuals: Visuals,
    /// The one export that may be running; replaced when it has finished.
    pub(crate) export: Option<ExportJob>,
    /// The last grade copied with Copy Grade (⇧⌘C).
    pub(crate) copied_grade: Option<GradeCopy>,
    /// The last properties copied with Copy Properties (⌥⌘C).
    pub(crate) copied_properties: Option<CopiedProperties>,
    /// Export options the render plan and exporter consume (not part of the
    /// project document, as in the original).
    pub(crate) export_settings: ExportSettings,
    /// Cached composed-preview session (compositor + media provider), rebuilt
    /// whenever `revision` moves.
    pub(crate) preview: Option<crate::preview::PreviewCache>,
}

impl Editor {
    /// An empty project: 1920×1080 at 30 fps, no file, nothing on the
    /// timeline, titled "Untitled" (the original `EditorModel()`).
    pub fn empty() -> Editor {
        Editor::with_project(Project::new(1920, 1080, 30.0))
    }

    /// A session on an already-read document ([`Editor::open`]).
    pub(crate) fn with_project(project: Project) -> Editor {
        Editor {
            project,
            history: History::new(),
            project_path: None,
            title: "Untitled".to_owned(),
            dirty: false,
            revision: 0,
            visuals: Visuals::new(),
            export: None,
            copied_grade: None,
            copied_properties: None,
            export_settings: ExportSettings::default(),
            preview: None,
        }
    }

    /// The project document.
    pub fn project(&self) -> &Project {
        &self.project
    }

    /// The undo/redo stack.
    pub fn history(&self) -> &History {
        &self.history
    }

    /// Whether the document has changes that are not saved yet.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// The file the project was opened from or last saved to.
    pub fn project_path(&self) -> Option<&Path> {
        self.project_path.as_deref()
    }

    /// The project's name in a tab or window title: the file name without
    /// its extension, "Untitled" with no file (original `EditorModel.title`).
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Counts the changes made to the document since it was opened. A view
    /// keeps the value it last drew and rebuilds its [`TimelineSnapshot`]
    /// when the value moves.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The data a timeline view draws from, in display order.
    pub fn timeline_snapshot(&self) -> TimelineSnapshot {
        crate::timeline_map::snapshot(&self.project)
    }

    // ---- Media library / import

    /// Imports files into the media library: each is probed once and added
    /// as a library item named after its file; a file that can't be read is
    /// reported in `failed` on its own and does not stop the rest. A file
    /// already in the library is not added twice — its item is in `added`.
    ///
    /// This blocks while it probes (tens of milliseconds a file); the
    /// posters are made in the background ([`Editor::request_thumbnail`] is
    /// queued for every picture item). When anything was added, the whole
    /// call is one undo step, labelled [`IMPORT_LABEL`]; an import that
    /// added nothing changes nothing.
    ///
    /// Unlike the original, where imports are never undone ("the library
    /// isn't undone", `EditorModel.undo`), an undo here takes the items
    /// out again with everything else in the step.
    pub fn import(&mut self, paths: &[PathBuf]) -> ImportOutcome {
        // Probe first (the shell does this on its own thread and calls
        // `import_probed`), then apply the probed assets in one step.
        let mut assets = Vec::with_capacity(paths.len());
        let mut failed = Vec::new();
        for path in paths {
            match std::path::absolute(path) {
                Ok(absolute) => {
                    if let Some(known) = self
                        .project
                        .assets
                        .iter()
                        .find(|asset| Path::new(&asset.path) == absolute)
                    {
                        assets.push(known.clone());
                        continue;
                    }
                }
                Err(error) => {
                    failed.push((path.clone(), EditorError::Io(error)));
                    continue;
                }
            }
            match probe_asset(path) {
                Ok(asset) => assets.push(asset),
                Err(error) => failed.push((path.clone(), error)),
            }
        }
        self.import_probed(assets, failed)
    }

    /// Applies already-probed library items from a background import thread:
    /// an asset whose path is already in the library is not added twice.
    /// One undo step when anything was added; thumbnails are queued.
    pub fn import_probed(
        &mut self,
        assets: Vec<MediaAsset>,
        failed: Vec<(PathBuf, EditorError)>,
    ) -> ImportOutcome {
        let before = self.project.clone();
        let mut outcome = ImportOutcome {
            added: Vec::new(),
            failed,
        };
        for asset in assets {
            let known = self
                .project
                .assets
                .iter()
                .find(|existing| existing.path == asset.path)
                .map(|existing| existing.id);
            let id = match known {
                Some(id) => id,
                None => {
                    let id = asset.id;
                    self.project.assets.push(asset);
                    id
                }
            };
            if !outcome.added.contains(&id) {
                outcome.added.push(id);
            }
        }
        if self.changed_since(before, IMPORT_LABEL) {
            for asset in &outcome.added {
                self.request_thumbnail(*asset, THUMBNAIL_WIDTH);
            }
        }
        outcome
    }

    /// Library items whose file is gone (original `EditorModel.missingAssets`):
    /// the clip the asset plays stays on the timeline but has nothing to
    /// decode until [`Editor::relink`] points it at a file again.
    pub fn missing_assets(&self) -> Vec<AssetId> {
        self.project
            .assets
            .iter()
            .filter(|asset| !Path::new(asset.url()).exists())
            .map(|asset| asset.id)
            .collect()
    }

    /// Points a library item at a new file, keeping its id and its name and
    /// refreshing the probed metadata (original `EditorModel.relink(_:to:)`).
    /// The new file must hold the same kind of media as the old one; probing
    /// failure or a kind mismatch changes nothing. One undo step labelled
    /// `Relink`; cached posters, filmstrips and waveforms made from the old
    /// path are dropped.
    pub fn relink(&mut self, asset: AssetId, path: &Path) -> Result<(), EditorError> {
        let old_kind = self
            .project
            .asset(asset)
            .ok_or(EditorError::Edit(EditError::AssetNotFound(asset)))?
            .kind;
        let absolute = std::path::absolute(path)?;
        let fresh = probe_asset(&absolute)?;
        if fresh.kind != old_kind {
            return Err(EditorError::Unsupported(format!(
                "cannot relink a {old_kind:?} asset to {} ({:?})",
                absolute.display(),
                fresh.kind
            )));
        }
        let path_text = absolute.to_string_lossy().into_owned();
        self.edit(LABEL_RELINK, |project| {
            let index = project
                .assets
                .iter()
                .position(|item| item.id == asset)
                .ok_or(EditorError::Edit(EditError::AssetNotFound(asset)))?;
            let item = &mut project.assets[index];
            item.path = path_text;
            item.relative_path = None;
            item.playable_path = None;
            item.kind = fresh.kind;
            item.duration = fresh.duration;
            item.width = fresh.width;
            item.height = fresh.height;
            item.fps = fresh.fps;
            item.has_audio = fresh.has_audio;
            item.bookmark = None;
            Ok(())
        })?;
        self.visuals.invalidate_asset(asset);
        Ok(())
    }

    // ---- Timeline

    /// Puts library items on the timeline, after the last clip on their
    /// track, in the order given (`EditorModel.insert` of `makeClips`,
    /// `EditorModel.swift:2090`): a video with sound becomes a video clip on
    /// the target's video track and an audio clip of the same length at the
    /// same time on its audio track, the two linked; a silent video goes to
    /// the video track alone; audio goes to the audio track; a still image
    /// plays five seconds on the video track. Returns the clips created,
    /// video and audio alike.
    ///
    /// One call is one undo step, all or nothing: a bad asset id or a
    /// locked track leaves the timeline as it was.
    pub fn append_to_timeline(
        &mut self,
        assets: &[AssetId],
        target: TimelineTarget,
    ) -> Result<Vec<ClipId>, EditorError> {
        let video_track = self.track_id(TrackKind::Video, target.video_track)?;
        let audio_track = self.track_id(TrackKind::Audio, target.audio_track)?;
        self.edit(LABEL_ADD, |project| {
            let mut created = Vec::new();
            for asset in assets {
                created.extend(project.append_asset(*asset, video_track, audio_track)?);
            }
            Ok(created)
        })
    }

    /// The id of the video or audio track at `index` (0 = V1, 0 = A1).
    fn track_id(&self, kind: TrackKind, index: usize) -> Result<TrackId, EditorError> {
        let tracks = match kind {
            TrackKind::Video => &self.project.video_tracks,
            TrackKind::Audio => &self.project.audio_tracks,
        };
        tracks.get(index).map(|track| track.id).ok_or_else(|| {
            EditorError::Unsupported(format!(
                "no {} track number {} (the project has {})",
                kind,
                index + 1,
                tracks.len()
            ))
        })
    }

    // ---- Editing (each method is one undo step)

    /// Splits at the playhead: the selected clips under `t` and what's
    /// linked to them — or every unlocked clip under `t` when nothing
    /// selected is there (original `EditorModel.splitAtPlayhead`). Returns
    /// the new right-hand pieces; nothing to split is an empty list, not an
    /// error, and records no undo step.
    pub fn split_at(&mut self, t: f64, selection: &[ClipId]) -> Result<Vec<ClipId>, EditorError> {
        let t = self.finite_time(t, "split time")?;
        self.edit_project(LABEL_SPLIT_AT, |project| {
            project.split_at_playhead(t, selection)
        })
    }

    /// Splits one clip and its linked partner at `t` (original
    /// `EditorModel.split(clip:at:)`). Returns the new right-hand pieces. A
    /// clip (or linked partner) on a locked track is refused like trims and
    /// gain changes.
    pub fn split(&mut self, clip: ClipId, at: f64) -> Result<Vec<ClipId>, EditorError> {
        let at = self.finite_time(at, "split time")?;
        self.ensure_editable_group(clip)?;
        self.edit_project(LABEL_SPLIT, |project| project.split(clip, at))
    }

    /// Trims one end of a clip to `to` (original `Clip.trimHead`/`trimTail`
    /// with the full `Project.trimLimits`): the source in or out point
    /// follows, fades clamp, nothing else moves. Beyond the source's start or
    /// end, before time zero, into a neighbouring clip on the same track, or
    /// shorter than `max(MIN_CLIP, 1/fps)`, is an error and changes nothing.
    pub fn trim(&mut self, clip: ClipId, edge: Edge, to: f64) -> Result<(), EditorError> {
        self.trim_group(std::slice::from_ref(&clip), edge, to)
    }

    /// Trims the same end of a group of clips — a linked picture and its
    /// sound, or every clip selected for a trim — by one shared delta, as one
    /// undo step (original `TimelineCanvas.updateTrim`,
    /// `TimelineCanvas.swift:911–946`). The first clip is the reference: its
    /// edge moves to `to`, and every other clip's edge of the same side moves
    /// by the same amount. The limits all moving clips share are checked
    /// first, ignoring the clips moving with each other and their link
    /// groups; if any clip's limit is crossed the whole call fails and the
    /// document is unchanged.
    pub fn trim_group(&mut self, clips: &[ClipId], edge: Edge, to: f64) -> Result<(), EditorError> {
        let to = self.finite_time(to, "trim time")?;
        if clips.is_empty() {
            return Ok(());
        }
        for clip in clips {
            self.ensure_editable(*clip)?;
        }
        self.edit_project(LABEL_TRIM, |project| match edge {
            Edge::Head => project.trim_group_head(clips, to),
            Edge::Tail => project.trim_group_tail(clips, to),
        })
    }

    /// Deletes the clips and what's linked to them, except on locked
    /// tracks. With `ripple`, everything later on the same track slides left
    /// to close the gap (original `deleteSelection(ripple:)`).
    pub fn delete(&mut self, clips: &[ClipId], ripple: bool) -> Result<(), EditorError> {
        self.edit_project(
            if ripple {
                LABEL_RIPPLE_DELETE
            } else {
                LABEL_DELETE
            },
            |project| {
                if ripple {
                    project.ripple_delete(clips)
                } else {
                    project.delete(clips)
                }
            },
        )
    }

    /// Undoes the last step; `false` when there is none. The document is
    /// dirty afterwards, as in the original (`didChange`).
    pub fn undo(&mut self) -> bool {
        if self.history.undo(&mut self.project).is_none() {
            return false;
        }
        self.document_replaced();
        true
    }

    /// Redoes the step last undone; `false` when there is none.
    pub fn redo(&mut self) -> bool {
        if self.history.redo(&mut self.project).is_none() {
            return false;
        }
        self.document_replaced();
        true
    }

    /// Adds a marker at the nearest frame, unless one already sits within
    /// half a frame of it (then `Edit(MarkerAlreadyAt)`, and the original
    /// would open that marker's panel instead). An empty `name` becomes
    /// "Marker N", N counting the markers (original `addMarker`).
    pub fn add_marker(&mut self, t: f64, name: impl Into<String>) -> Result<Marker, EditorError> {
        let t = self.finite_time(t, "marker time")?;
        self.edit_project(LABEL_ADD_MARKER, |project| {
            let name = name.into();
            let count = project.markers().len();
            let name = if name.is_empty() {
                format!("Marker {}", count + 1)
            } else {
                name
            };
            project.add_marker(t, name)
        })
    }

    /// Removes a marker; removing the last one empties the list, as the
    /// original keeps it. An unknown id changes nothing.
    pub fn delete_marker(&mut self, id: MarkerId) {
        let _ = self.edit(LABEL_DELETE_MARKER, |project| {
            project.delete_marker(id);
            Ok(())
        });
    }

    /// Sets the in point to the nearest frame — an out point at or before
    /// it is cleared — or clears it with `None` (original `setInPoint`). A
    /// non-finite or grid-overflowing time is refused (the point keeps its
    /// old value) instead of silently clearing it.
    pub fn set_in_point(&mut self, t: Option<f64>) -> Result<(), EditorError> {
        let Some(t) = t else {
            let _ = self.edit(LABEL_CLEAR_IN, |project| {
                project.set_in_point(None);
                Ok(())
            });
            return Ok(());
        };
        if !self.valid_time(t) {
            return Err(EditorError::Unsupported(format!(
                "in point is not a usable frame time ({t})"
            )));
        }
        let _ = self.edit(LABEL_SET_IN, |project| {
            let t = project.snap_frame(t);
            project.set_in_point(Some(t));
            if project.out_point.is_some_and(|out| out <= t) {
                project.set_out_point(None);
            }
            Ok(())
        });
        Ok(())
    }

    /// Clears both the in and the out point as one undo step (original
    /// `EditorModel.clearRange`, one `mutate`); nothing changes, and no step
    /// is recorded, when neither is set.
    pub fn clear_in_out(&mut self) {
        let _ = self.edit(LABEL_CLEAR_IN_OUT, |project| {
            project.set_in_point(None);
            project.set_out_point(None);
            Ok(())
        });
    }

    /// Sets the out point to the nearest frame — an in point at or after
    /// it is cleared — or clears it with `None` (original `setOutPoint`). A
    /// non-finite or grid-overflowing time is refused (the point keeps its
    /// old value) instead of silently clearing it.
    pub fn set_out_point(&mut self, t: Option<f64>) -> Result<(), EditorError> {
        let Some(t) = t else {
            let _ = self.edit(LABEL_CLEAR_OUT, |project| {
                project.set_out_point(None);
                Ok(())
            });
            return Ok(());
        };
        if !self.valid_time(t) {
            return Err(EditorError::Unsupported(format!(
                "out point is not a usable frame time ({t})"
            )));
        }
        let _ = self.edit(LABEL_SET_OUT, |project| {
            let t = project.snap_frame(t);
            project.set_out_point(Some(t));
            if project.in_point.is_some_and(|inn| inn >= t) {
                project.set_in_point(None);
            }
            Ok(())
        });
        Ok(())
    }

    /// Sets and/or clears the in and out points as **one undo step**
    /// (original `Project.setInOut` / the MCP `set_in_out` single mutation):
    /// `None` clears the point. Both times must be usable frame times; when
    /// both are given the out point must be after the in point (otherwise
    /// the call is refused and nothing changes). Crossing an existing point
    /// with a single edge clears the other, as the separate setters do.
    pub fn set_in_out(
        &mut self,
        in_point: Option<f64>,
        out_point: Option<f64>,
    ) -> Result<(), EditorError> {
        for (value, what) in [(in_point, "in point"), (out_point, "out point")] {
            if let Some(t) = value
                && !self.valid_time(t)
            {
                return Err(EditorError::Unsupported(format!(
                    "{what} is not a usable frame time ({t})"
                )));
            }
        }
        let in_snap = in_point.map(|t| self.project.snap_frame(t));
        let out_snap = out_point.map(|t| self.project.snap_frame(t));
        if let (Some(start), Some(end)) = (in_snap, out_snap)
            && end <= start
        {
            return Err(EditorError::Unsupported(format!(
                "out point {end} must be after the in point {start}"
            )));
        }
        if in_snap.is_none() && out_snap.is_none() {
            self.clear_in_out();
            return Ok(());
        }
        self.edit(LABEL_SET_IN_OUT, |project| {
            if let Some(t) = in_snap {
                project.set_in_point(Some(t));
                if project.out_point.is_some_and(|out| out <= t) {
                    project.set_out_point(None);
                }
            }
            if let Some(t) = out_snap {
                project.set_out_point(Some(t));
                if project.in_point.is_some_and(|inn| inn >= t) {
                    project.set_in_point(None);
                }
            }
            Ok(())
        })
    }

    /// Replaces the whole project document as **one undo step** labelled
    /// `label` (the original Magic apply path's single `model.mutate`).
    /// The candidate is validated by serialising it first (non-finite or
    /// out-of-range numbers are refused and nothing changes); an identical
    /// document records no step. The revision moves, so preview caches and
    /// views rebuild.
    pub fn apply_project(
        &mut self,
        project: Project,
        label: impl Into<String>,
    ) -> Result<(), EditorError> {
        project.to_json().map_err(EditorError::Edit)?;
        let label = label.into();
        let label = if label.trim().is_empty() {
            "Apply Project".to_string()
        } else {
            label
        };
        self.edit(&label, |current| {
            *current = project;
            Ok(())
        })
    }

    /// Turns one of a track's switches on or off. `Hidden` is for video
    /// tracks and `Solo` for audio tracks, as in the original's headers;
    /// the wrong kind is `Unsupported`. Nothing changes on an unknown track
    /// (`Edit(TrackNotFound)`).
    pub fn set_track_switch(
        &mut self,
        track: TrackId,
        switch: TrackSwitch,
        on: bool,
    ) -> Result<(), EditorError> {
        let label = match (switch, on) {
            (TrackSwitch::Hidden, true) => "Hide Track",
            (TrackSwitch::Hidden, false) => "Show Track",
            (TrackSwitch::Muted, true) => "Mute Track",
            (TrackSwitch::Muted, false) => "Unmute Track",
            (TrackSwitch::Solo, true) => "Solo Track",
            (TrackSwitch::Solo, false) => "Unsolo Track",
            (TrackSwitch::Locked, true) => "Lock Track",
            (TrackSwitch::Locked, false) => "Unlock Track",
        };
        let needs = match switch {
            TrackSwitch::Hidden => Some(TrackKind::Video),
            TrackSwitch::Solo => Some(TrackKind::Audio),
            TrackSwitch::Muted | TrackSwitch::Locked => None,
        };
        if let Some(needs) = needs
            && let Some(found) = self.project.track(track)
            && found.kind != needs
        {
            return Err(EditorError::Unsupported(format!(
                "{switch:?} applies to {needs} tracks only; track {track} is a {} track",
                found.kind
            )));
        }
        self.edit_project(label, |project| match switch {
            TrackSwitch::Hidden => project.set_hidden(track, on),
            TrackSwitch::Muted => project.set_muted(track, on),
            TrackSwitch::Solo => project.set_solo(track, on),
            TrackSwitch::Locked => project.set_locked(track, on),
        })
    }

    /// Sets one clip's gain in dB (an audio clip's level line).
    pub fn set_clip_gain(&mut self, clip: ClipId, db: f64) -> Result<(), EditorError> {
        let db = finite(db, "gain")?;
        self.ensure_editable(clip)?;
        self.edit_project(LABEL_GAIN, |project| project.set_clip_gain(clip, db))
    }

    /// A clip that is about to be changed by hand must exist and sit on a
    /// track that is not locked (original `Project.isLocked`: a locked
    /// track's clips can't be trimmed or changed from the inspector either).
    /// The project crate's own `trim_head`/`trim_tail`/`set_clip_gain` do
    /// not check the lock — its `delete`/`split` do — so the rule is kept
    /// here for them.
    fn ensure_editable(&self, clip: ClipId) -> Result<(), EditorError> {
        let clip = self
            .project
            .clip(clip)
            .ok_or(EditorError::Edit(EditError::ClipNotFound(clip)))?;
        if self.project.is_locked(clip.track_id) {
            return Err(EditorError::Edit(EditError::TrackLocked {
                track_id: clip.track_id,
            }));
        }
        Ok(())
    }

    /// A clip and everything linked to it must be editable: a linked partner
    /// on a locked track refuses the edit before anything is changed.
    fn ensure_editable_group(&self, clip: ClipId) -> Result<(), EditorError> {
        self.ensure_editable(clip)?;
        let Some(link) = self.project.clip(clip).and_then(|c| c.link_id) else {
            return Ok(());
        };
        for other in self
            .project
            .clips
            .iter()
            .filter(|other| other.link_id == Some(link))
        {
            self.ensure_editable(other.id)?;
        }
        Ok(())
    }

    // ---- Moving, trims, detach, freeze, duplicate, text, reverse

    /// Slides the clips and what's linked to them in time by `delta`
    /// seconds, without changing tracks or snapping (original drag move with
    /// defaults). One undo step labelled `Move`; `0.0` applied changes
    /// nothing and records no step.
    pub fn move_clips(&mut self, clips: &[ClipId], delta: f64) -> Result<(), EditorError> {
        let _ = self.move_clips_with(clips, delta, MoveOptions::default())?;
        Ok(())
    }

    /// [`Editor::move_clips`] with track changes and optional snapping
    /// (original `TimelineCanvas.updateMove`). Returns the delta actually
    /// applied after clamping at zero and snapping.
    ///
    /// Differences from the original drag (the shell supplies these): the
    /// shell snaps the pointer time to the frame grid and passes the frame
    /// delta; `snap_tolerance` snaps moved edges to stationary clip edges,
    /// markers and the in/out points (the playhead is not a snap target
    /// here, since the command context is not passed down). Output-time
    /// bounds above the document's maximum time are refused rather than
    /// written.
    pub fn move_clips_with(
        &mut self,
        clips: &[ClipId],
        delta: f64,
        options: MoveOptions,
    ) -> Result<f64, EditorError> {
        let delta = self.finite_time(delta, "move distance")?;
        if let Some(tolerance) = options.snap_tolerance
            && (!tolerance.is_finite() || tolerance < 0.0)
        {
            return Err(EditorError::Unsupported(format!(
                "snap tolerance must be a non-negative number ({tolerance})"
            )));
        }
        self.edit_project(LABEL_MOVE, |project| {
            project.move_clips(clips, delta, options)
        })
    }

    /// The stretch `[a, b]` Ripple Trim removes on `tracks`: the nearest
    /// edit from the playhead on the unlocked clips under it, on the
    /// selected clips' tracks (and their linked partners') when any clip
    /// under the playhead is selected, otherwise on every track
    /// (original `EditorModel.rippleTrimRange`).
    pub fn ripple_trim_range(
        &self,
        playhead: f64,
        selection: &[ClipId],
        head: bool,
    ) -> Option<(f64, f64, Vec<TrackId>)> {
        let project = &self.project;
        let t = playhead;
        let under: Vec<_> = project
            .clips
            .iter()
            .filter(|clip| clip.start < t && clip.end() > t && !project.is_locked(clip.track_id))
            .collect();
        let selected: Vec<_> = under
            .iter()
            .copied()
            .filter(|clip| selection.contains(&clip.id))
            .collect();
        let tracks: HashSet<TrackId> = if selected.is_empty() {
            project
                .video_tracks
                .iter()
                .chain(&project.audio_tracks)
                .map(|track| track.id)
                .collect()
        } else {
            let ids: Vec<ClipId> = selected.iter().map(|clip| clip.id).collect();
            let mut linked = ids.clone();
            let links: HashSet<ClipId> = project
                .clips
                .iter()
                .filter(|clip| ids.contains(&clip.id))
                .filter_map(|clip| clip.link_id)
                .collect();
            if !links.is_empty() {
                for clip in &project.clips {
                    if clip.link_id.is_some_and(|l| links.contains(&l))
                        && !linked.contains(&clip.id)
                    {
                        linked.push(clip.id);
                    }
                }
            }
            project
                .clips
                .iter()
                .filter(|clip| linked.contains(&clip.id))
                .map(|clip| clip.track_id)
                .collect()
        };
        let edges: Vec<_> = under
            .iter()
            .copied()
            .filter(|clip| tracks.contains(&clip.track_id))
            .collect();
        if edges.is_empty() {
            return None;
        }
        let (a, b) = if head {
            let a = edges
                .iter()
                .map(|clip| clip.start)
                .fold(f64::NEG_INFINITY, f64::max);
            (a, t)
        } else {
            let b = edges
                .iter()
                .map(|clip| clip.end())
                .fold(f64::INFINITY, f64::min);
            (t, b)
        };
        if b <= a || b - a < 0.5 / project.fps {
            return None;
        }
        let unlocked_tracks: Vec<TrackId> = tracks
            .into_iter()
            .filter(|track| !project.is_locked(*track))
            .collect();
        Some((a, b, unlocked_tracks))
    }

    /// Ripple Trim to the playhead (Q/W): takes out the stretch from the
    /// nearest edit to the playhead on the involved tracks and closes the
    /// gap, as one undo step labelled `Ripple Trim`. For a head trim (Q)
    /// returns the playhead's new position (`a`, snapped and clamped), as
    /// the original seeks there; `None` otherwise or when there is nothing
    /// to trim (no step recorded).
    pub fn ripple_trim(
        &mut self,
        playhead: f64,
        selection: &[ClipId],
        head: bool,
    ) -> Result<Option<f64>, EditorError> {
        let playhead = self.finite_time(playhead, "ripple trim time")?;
        let Some((a, b, tracks)) = self.ripple_trim_range(playhead, selection, head) else {
            return Ok(None);
        };
        self.edit_project(LABEL_RIPPLE_TRIM, |project| {
            project.ripple_remove(a, b, &tracks);
            Ok(())
        })?;
        if head {
            Ok(Some(self.snap_time(a).max(0.0)))
        } else {
            Ok(None)
        }
    }

    /// Sticky trim: trims the same edge of the clips by `delta` seconds
    /// while the clips keep their start (a head trim reveals or hides
    /// content under a fixed start) and neighbours touching their moving
    /// ends ride along (original `TimelineCanvas.updateStickyTrim`). One
    /// undo step labelled `Sticky Trim`; returns the delta applied after
    /// clamping and stopping at blockers.
    pub fn sticky_trim(
        &mut self,
        clips: &[ClipId],
        edge: Edge,
        delta: f64,
    ) -> Result<f64, EditorError> {
        let delta = self.finite_time(delta, "trim distance")?;
        if clips.is_empty() {
            return Ok(0.0);
        }
        for clip in clips {
            self.ensure_editable(*clip)?;
        }
        // The edge's clip and its linked partners trim together unless the
        // caller already passed the group.
        let mut group: Vec<ClipId> = Vec::new();
        for clip in clips {
            if !group.contains(clip) {
                group.push(*clip);
            }
        }
        let links: HashSet<ClipId> = group
            .iter()
            .filter_map(|id| self.project.clip(*id).and_then(|c| c.link_id))
            .collect();
        if !links.is_empty() {
            for clip in &self.project.clips {
                if clip.link_id.is_some_and(|l| links.contains(&l))
                    && !group.contains(&clip.id)
                    && !self.project.is_locked(clip.track_id)
                {
                    group.push(clip.id);
                }
            }
        }
        let group = group.as_slice();
        self.edit_project(LABEL_STICKY_TRIM, |project| {
            project.sticky_trim_group(group, edge == Edge::Head, delta)
        })
    }

    /// Detach Audio (⇧⌘L): breaks the link between the clips and their
    /// partners (original `EditorModel.detachAudio`). One undo step.
    pub fn detach_audio(&mut self, clips: &[ClipId]) -> Result<(), EditorError> {
        self.edit_project(LABEL_DETACH_AUDIO, |project| {
            project.unlink(clips);
            Ok(())
        })
    }

    /// Freeze Frame (⌥F): splits the video clip (and its links) at the
    /// playhead, inserts a freeze frame holding that frame for `hold`
    /// seconds and shifts what follows along (original
    /// `EditorModel.freezeFrame`). One undo step; returns the new clip.
    pub fn freeze_frame(
        &mut self,
        clip: ClipId,
        at: f64,
        hold: f64,
    ) -> Result<ClipId, EditorError> {
        let at = self.finite_time(at, "freeze time")?;
        let hold = finite(hold, "freeze hold")?;
        self.ensure_editable(clip)?;
        self.edit_project(LABEL_FREEZE_FRAME, |project| {
            project.freeze_frame(clip, at, hold)
        })
    }

    /// Duplicate (⇧⌘D): copies the selection (and links) right after it,
    /// keeping the copies linked to each other (original
    /// `EditorModel.duplicateSelection`). One undo step; returns the copies.
    pub fn duplicate(&mut self, clips: &[ClipId]) -> Result<Vec<ClipId>, EditorError> {
        self.edit_project(LABEL_DUPLICATE, |project| project.duplicate_clips(clips))
    }

    /// Add Text (⌃T): adds a five-second title at the playhead, on the first
    /// free video spot or a new video track (original
    /// `EditorModel.addAtPlayhead(.text)`). One undo step; returns the clip.
    pub fn add_text(&mut self, at: f64) -> Result<ClipId, EditorError> {
        let at = self.finite_time(at, "text time")?;
        self.edit_project(LABEL_ADD_TEXT, |project| project.add_text_clip(at))
    }

    /// Adds a five-second solid at the playhead the way Add Text does.
    pub fn add_solid(&mut self, at: f64) -> Result<ClipId, EditorError> {
        let at = self.finite_time(at, "solid time")?;
        self.edit_project(LABEL_ADD_SOLID, |project| project.add_solid_clip(at))
    }

    /// Reverse (⌥R): plays the selected clip (and its linked partners)
    /// backwards, or forwards again (original `EditorModel.reverseSelection`).
    /// One undo step; returns the clips in the group.
    pub fn reverse(&mut self, clips: &[ClipId]) -> Result<Vec<ClipId>, EditorError> {
        self.edit_project(LABEL_REVERSE, |project| project.reverse_clips(clips))
    }

    // ---- Grades, properties, transitions, speed, fades, equalizer

    /// Sets or clears a clip's colour grade (one undo step). Every grade
    /// number must be finite; a NaN is refused before anything changes.
    pub fn set_grade(
        &mut self,
        clip: ClipId,
        grade: Option<ColorGrade>,
    ) -> Result<(), EditorError> {
        if let Some(g) = &grade {
            validate_grade(g)?;
        }
        self.ensure_editable(clip)?;
        self.edit_project(LABEL_SET_GRADE, |project| project.set_grade(clip, grade))
    }

    /// Clears a clip's grade group: colour grade, hue/saturation and levels.
    pub fn clear_grade(&mut self, clip: ClipId) -> Result<(), EditorError> {
        self.ensure_editable(clip)?;
        self.edit_project(LABEL_CLEAR_GRADE, |project| project.clear_grade(clip))
    }

    /// The unlocked video/image clips in `clips` that take a colour grade
    /// (original `EditorModel.gradableSelection`).
    fn gradable_clips(&self, clips: &[ClipId]) -> Vec<ClipId> {
        self.project
            .clips
            .iter()
            .filter(|clip| {
                clips.contains(&clip.id)
                    && matches!(clip.kind, ClipKind::Video | ClipKind::Image)
                    && !self.project.is_locked(clip.track_id)
            })
            .map(|clip| clip.id)
            .collect()
    }

    /// Copy Grade (⇧⌘C): copies the single gradable selected clip's grade
    /// group onto the editor's clipboard (not an undo step). Returns whether
    /// something was copied (`canCopyGrade`: exactly one gradable clip).
    pub fn copy_grade(&mut self, clips: &[ClipId]) -> bool {
        let gradable = self.gradable_clips(clips);
        if gradable.len() != 1 {
            return false;
        }
        match self.project.grade_copy_of(gradable[0]) {
            Ok(copy) => {
                self.copied_grade = Some(copy);
                true
            }
            Err(_) => false,
        }
    }

    /// The grade last copied, if any.
    pub fn copied_grade(&self) -> Option<&GradeCopy> {
        self.copied_grade.as_ref()
    }

    /// Whether Paste Grade can run on `clips` (original `canPasteGrade`).
    pub fn can_paste_grade(&self, clips: &[ClipId]) -> bool {
        self.copied_grade.is_some() && !self.gradable_clips(clips).is_empty()
    }

    /// Paste Grade (⇧⌘V): gives every unlocked video/image clip in `clips`
    /// the copied grade group (original `EditorModel.pasteGrade`). One undo
    /// step; returns how many clips changed.
    pub fn paste_grade(&mut self, clips: &[ClipId]) -> Result<usize, EditorError> {
        let Some(copy) = self.copied_grade.clone() else {
            return Ok(0);
        };
        self.edit_project(LABEL_PASTE_GRADE, |project| {
            project.paste_grade(clips, &copy)
        })
    }

    /// Copy Properties (⌥⌘C): copies the selection's picture and sound
    /// clips when the selection is one linked group (original
    /// `EditorModel.copyProperties`). Returns whether something was copied.
    pub fn copy_properties(&mut self, clips: &[ClipId]) -> bool {
        match self.project.copied_properties(clips) {
            Some(copied) => {
                self.copied_properties = Some(copied);
                true
            }
            None => false,
        }
    }

    /// The properties last copied, if any.
    pub fn copied_properties(&self) -> Option<&CopiedProperties> {
        self.copied_properties.as_ref()
    }

    /// Whether Paste Properties can run on `clips` (original
    /// `canPasteProperties`).
    pub fn can_paste_properties(&self, clips: &[ClipId]) -> bool {
        self.copied_properties.is_some()
            && self
                .project
                .clips
                .iter()
                .any(|clip| clips.contains(&clip.id) && !self.project.is_locked(clip.track_id))
    }

    /// Paste Properties (⌥⌘V): copies transform, colour, effects, fades and
    /// volume onto every unlocked clip in `clips` (original
    /// `EditorModel.pasteProperties`). One undo step; returns how many
    /// clips changed.
    pub fn paste_properties(&mut self, clips: &[ClipId]) -> Result<usize, EditorError> {
        let Some(copied) = self.copied_properties.clone() else {
            return Ok(0);
        };
        self.edit_project(LABEL_PASTE_PROPERTIES, |project| {
            project.paste_properties(clips, &copied)
        })
    }

    /// Add Dissolve (⌘D): puts a transition (a dissolve unless the cut
    /// already has one) on the selected cut nearest the playhead (original
    /// `EditorModel.addTransitionAtPlayhead`). One undo step; returns the
    /// clip whose incoming transition changed.
    pub fn add_dissolve(
        &mut self,
        playhead: f64,
        selection: &[ClipId],
    ) -> Result<Option<ClipId>, EditorError> {
        let playhead = self.finite_time(playhead, "dissolve playhead")?;
        let Some(target) = self.project.dissolve_target(playhead, selection) else {
            return Ok(None);
        };
        let transition = self
            .project
            .clip(target)
            .and_then(|clip| clip.transition_in.clone())
            .unwrap_or_default();
        self.edit_project(LABEL_ADD_DISSOLVE, |project| {
            project.set_transition(target, Some(transition))
        })?;
        Ok(Some(target))
    }

    /// Sets (or with `None` removes) the transition into a clip from the
    /// clip before it (original `EditorModel.setTransition`), making room
    /// for it where the footage is short. One undo step.
    pub fn set_transition(
        &mut self,
        clip: ClipId,
        transition: Option<Transition>,
    ) -> Result<(), EditorError> {
        if let Some(t) = &transition
            && (!t.duration.is_finite() || t.duration < 0.0)
        {
            return Err(EditorError::Unsupported(format!(
                "transition duration must be a non-negative number ({})",
                t.duration
            )));
        }
        self.ensure_editable(clip)?;
        let label = if transition.is_some() {
            LABEL_SET_TRANSITION
        } else {
            LABEL_REMOVE_TRANSITION
        };
        self.edit_project(label, |project| project.set_transition(clip, transition))
    }

    /// Removes the transition into a clip (alias for `set_transition(None)`).
    pub fn remove_transition(&mut self, clip: ClipId) -> Result<(), EditorError> {
        self.set_transition(clip, None)
    }

    /// Sets the playback speed of the clips (and their linked partners),
    /// keeping each one's footage so its length follows (original
    /// `EditorModel.setSpeed`). One undo step.
    pub fn set_speed(
        &mut self,
        clips: &[ClipId],
        speed: f64,
        sticky: bool,
    ) -> Result<(), EditorError> {
        let speed = finite(speed, "speed")?;
        self.edit_project(LABEL_SPEED, |project| {
            project.set_speed(clips, speed, sticky)
        })
    }

    /// Sets the speed ramp drawn in the inspector on the clips (original
    /// `EditorModel.setRamp`): `points` are where the ramps start and end as
    /// fractions of each clip's footage. One undo step.
    #[allow(clippy::too_many_arguments)]
    pub fn set_ramp(
        &mut self,
        clips: &[ClipId],
        speed: f64,
        points: (f64, f64, f64, f64),
        start: f64,
        end: f64,
        sticky: bool,
    ) -> Result<(), EditorError> {
        let speed = finite(speed, "speed")?;
        let start = finite(start, "ramp start speed")?;
        let end = finite(end, "ramp end speed")?;
        for point in [points.0, points.1, points.2, points.3] {
            let _ = finite(point, "ramp point")?;
        }
        self.edit_project(LABEL_RAMP, |project| {
            project.set_ramp(clips, speed, points, start, end, sticky)
        })
    }

    /// Sets a clip's fades, clamped inside the clip. A curve passed as
    /// `Some` replaces that fade's curve; `None` keeps the one it had. One
    /// undo step.
    pub fn set_fade(
        &mut self,
        clip: ClipId,
        fade_in: f64,
        fade_out: f64,
        in_curve: Option<FadeCurve>,
        out_curve: Option<FadeCurve>,
    ) -> Result<(), EditorError> {
        let fade_in = finite(fade_in, "fade in")?;
        let fade_out = finite(fade_out, "fade out")?;
        self.ensure_editable(clip)?;
        self.edit_project(LABEL_FADES, |project| {
            project.set_fades(clip, fade_in, fade_out, in_curve, out_curve)
        })
    }

    /// Sets or clears a clip's equalizer (original `Clip.eq`). A non-finite
    /// band gain is refused rather than clamped. One undo step.
    pub fn set_eq(&mut self, clip: ClipId, eq: Option<Equalizer>) -> Result<(), EditorError> {
        if let Some(eq) = &eq
            && !eq.is_finite()
        {
            return Err(EditorError::Unsupported(
                "equalizer gains must be finite numbers".to_owned(),
            ));
        }
        self.ensure_editable(clip)?;
        self.edit_project(LABEL_EQ, |project| project.set_clip_eq(clip, eq))
    }

    // ---- Levels, gaps, tracks, captions, sequence and export settings

    /// A clip's measured envelope and peak levels in dB from its cached
    /// waveform (original `AudioLevels.envelopeDB` / `peakDB`); `None`
    /// without a waveform or for silence.
    ///
    /// The cached waveform covers exactly the clip's source span starting at
    /// its own first sample (`Visuals`' `Span`), so peak indices are
    /// relative to the clip: every cached peak belongs to it. Indexing by
    /// absolute source time (`source_start * peaks_per_second`) would read
    /// past the end for any clip that starts deep in its source.
    pub fn audio_levels(&self, clip: ClipId) -> Option<(f64, f64)> {
        let clip = self.project.clip(clip)?;
        let wave = self.clip_visuals(clip.id).waveform?;
        let len = wave.max.len().min(wave.min.len());
        if len == 0 {
            return None;
        }
        let peak_at = |i: usize| -> f64 {
            let m = wave.max.get(i).copied().unwrap_or(0.0).abs();
            let n = wave.min.get(i).copied().unwrap_or(0.0).abs();
            f64::from(m.max(n))
        };
        let mut sum = 0.0_f64;
        let mut n = 0usize;
        let mut peak = 0.0_f64;
        for i in 0..len {
            let v = peak_at(i);
            if v > peak {
                peak = v;
            }
            if v > 0.003 {
                sum += v * v;
                n += 1;
            }
        }
        if n == 0 || peak <= 0.0 {
            return None;
        }
        Some((10.0 * (sum / n as f64).log10(), 20.0 * peak.log10()))
    }

    /// Even Out Audio Levels (original `EditorModel.evenOutLevels`): sets
    /// the selected audio clips (or every audio clip with none selected) to
    /// the same typical level, measured from the cached waveforms; clips
    /// without a waveform are left alone. One undo step when anything moved.
    pub fn even_out_levels(
        &mut self,
        selection: &[ClipId],
        match_output: bool,
    ) -> Result<(), EditorError> {
        let chosen: Vec<ClipId> = self
            .project
            .clips
            .iter()
            .filter(|c| selection.contains(&c.id) && c.kind == ClipKind::Audio)
            .map(|c| c.id)
            .collect();
        let candidates: Vec<ClipId> = self
            .project
            .clips
            .iter()
            .filter(|c| {
                c.kind == ClipKind::Audio
                    && (chosen.is_empty() || chosen.contains(&c.id))
                    && !self.project.is_locked(c.track_id)
            })
            .map(|c| c.id)
            .collect();
        let mut measured = Vec::new();
        for id in candidates {
            if let Some((env, peak)) = self.audio_levels(id) {
                measured.push((id, env, peak));
            }
        }
        if measured.is_empty() {
            return Ok(());
        }
        let gains = self.project.level_gains(&measured, match_output);
        if gains.is_empty() {
            return Ok(());
        }
        self.edit_project(LABEL_EVEN_OUT, |project| {
            project.set_audio_levels(&gains);
            Ok(())
        })
    }

    /// Close All Gaps (original `EditorModel.closeAllGaps`): closes gaps on
    /// the given tracks, or the selected clips' tracks, or every track when
    /// nothing is selected. One undo step.
    pub fn close_all_gaps(
        &mut self,
        selection: &[ClipId],
        tracks: Option<&[TrackId]>,
    ) -> Result<(), EditorError> {
        let chosen: Vec<TrackId> = match tracks {
            Some(tracks) => tracks.to_vec(),
            None => {
                let selected: Vec<TrackId> = self
                    .project
                    .clips
                    .iter()
                    .filter(|c| selection.contains(&c.id))
                    .map(|c| c.track_id)
                    .collect();
                if selected.is_empty() {
                    self.project
                        .video_tracks
                        .iter()
                        .chain(&self.project.audio_tracks)
                        .map(|t| t.id)
                        .collect()
                } else {
                    selected
                }
            }
        };
        self.edit_project(LABEL_CLOSE_GAPS, |project| {
            for track in &chosen {
                project.close_all_gaps(*track);
            }
            Ok(())
        })
    }

    /// Deletes the gap around a time on a track (original
    /// `EditorModel.deleteGap`). One undo step when it moved anything.
    pub fn delete_gap(&mut self, track: TrackId, at: f64) -> Result<bool, EditorError> {
        let at = self.finite_time(at, "gap time")?;
        self.edit_project(
            LABEL_DELETE_GAP,
            |project| Ok(project.delete_gap(track, at)),
        )
    }

    /// Adds a track of `kind` (original `EditorModel.addTrack`). One undo step.
    pub fn add_track(&mut self, kind: TrackKind) -> Result<TrackId, EditorError> {
        self.edit_project(LABEL_ADD_TRACK, |project| Ok(project.add_track(kind)))
    }

    /// Removes a track and its clips; the last track of a kind stays
    /// (original `EditorModel.removeTrack`). One undo step.
    pub fn remove_track(&mut self, track: TrackId) -> Result<(), EditorError> {
        self.edit_project(LABEL_REMOVE_TRACK, |project| {
            if project.remove_track(track) {
                Ok(())
            } else {
                Err(EditError::TrackNotFound(track))
            }
        })
    }

    /// Renames a track (original `Track.rename`). One undo step.
    pub fn rename_track(&mut self, track: TrackId, name: &str) -> Result<(), EditorError> {
        self.edit_project(LABEL_RENAME_TRACK, |project| {
            project.rename_track(track, name)
        })
    }

    /// Sets a track's gain in dB. One undo step.
    pub fn set_track_gain(&mut self, track: TrackId, db: f64) -> Result<(), EditorError> {
        let db = finite(db, "track gain")?;
        self.edit_project(LABEL_TRACK_GAIN, |project| {
            project.set_track_gain(track, db)
        })
    }

    /// Turns one audio track down while another has sound (original
    /// `EditorModel.duck`). One undo step.
    pub fn set_duck(
        &mut self,
        track: TrackId,
        voice: Option<TrackId>,
        amount: Option<f64>,
    ) -> Result<(), EditorError> {
        if let Some(amount) = amount {
            finite(amount, "duck amount")?;
        }
        self.edit_project(LABEL_DUCK, |project| project.set_duck(track, voice, amount))
    }

    /// The unlocked caption targets for an *add*, following the original
    /// `addCaptions`: with nothing (or everything) picked and a non-empty
    /// default talking set, those talking clips; otherwise the sound of the
    /// picked clips (which is empty for an empty selection — Add Captions
    /// then has nothing to add rather than marking every clip).
    fn caption_targets_for_add(&self, selection: &[ClipId]) -> Vec<ClipId> {
        let project = &self.project;
        let everything =
            selection.is_empty() || project.clips.iter().all(|c| selection.contains(&c.id));
        let talking = project.default_caption_targets();
        let raw = if everything && !talking.is_empty() {
            talking
        } else {
            project.caption_targets(selection)
        };
        raw.into_iter()
            .filter(|id| {
                project
                    .clip(*id)
                    .is_some_and(|c| !project.is_locked(c.track_id))
            })
            .collect()
    }

    /// Whether every caption target of the selection already has captions
    /// (original `EditorModel.allCaptioned`).
    pub fn all_captioned(&self, selection: &[ClipId]) -> bool {
        let targets = self.project.caption_targets(selection);
        !targets.is_empty()
            && !self
                .project
                .clips
                .iter()
                .any(|c| targets.contains(&c.id) && c.captioned != Some(true))
    }

    /// Whether the Captions menu item is enabled: the selection has sound to
    /// caption (original `canCaption`, minus the transcript service check).
    pub fn can_caption(&self, selection: &[ClipId]) -> bool {
        !self.project.caption_targets(selection).is_empty()
    }

    /// Clip › Add Captions / Remove Captions (original
    /// `EditorModel.captionsFromMenu`): removes the captions when every
    /// picked clip already has them, otherwise adds them to the targets.
    /// Returns how many clips changed. One undo step when anything changed.
    pub fn toggle_captions(&mut self, selection: &[ClipId]) -> Result<usize, EditorError> {
        if !selection.is_empty() && self.all_captioned(selection) {
            // Removing uses the selection's own sound targets (original
            // `removeCaptions`: `project.captionTargets(ids ?? selection)`),
            // not the default talking set.
            let targets = self.project.caption_targets(selection);
            if targets.is_empty() {
                return Ok(0);
            }
            let count = targets.len();
            self.edit_project(LABEL_REMOVE_CAPTIONS, |project| {
                project.remove_captions(&targets);
                Ok(())
            })?;
            return Ok(count);
        }
        let targets = self.caption_targets_for_add(selection);
        if targets.is_empty() {
            return Ok(0);
        }
        self.edit_project(LABEL_CAPTIONS, |project| Ok(project.add_captions(&targets)))
    }

    /// Removes the caption track, every clip's captions and every fix
    /// (original `EditorModel.removeCaptionTrack`). One undo step.
    pub fn remove_caption_track(&mut self) -> Result<(), EditorError> {
        self.edit_project(LABEL_CAPTIONS_TRACK, |project| {
            project.remove_caption_track();
            Ok(())
        })
    }

    /// Sets what a caption says (original `Project.setCaptionText`). One
    /// undo step.
    pub fn set_caption_text(
        &mut self,
        block: &editroom_project::CaptionBlock,
        text: &str,
    ) -> Result<(), EditorError> {
        self.edit_project(LABEL_CAPTION_TEXT, |project| {
            project.set_caption_text(block, text);
            Ok(())
        })
    }

    /// Sets the sequence size and locks the sequence settings (original
    /// `EditorModel.setSequence`). One undo step.
    pub fn set_sequence(&mut self, width: u32, height: u32) -> Result<(), EditorError> {
        self.edit_project(LABEL_SEQUENCE, |project| {
            project.set_sequence(width, height)
        })
    }

    /// The video asset Match Sequence to Clip would use (original
    /// `EditorModel.matchableAsset`): the first selected video clip's asset
    /// with a real frame size.
    pub fn matchable_asset(&self, selection: &[ClipId]) -> Option<AssetId> {
        self.project
            .clips
            .iter()
            .filter(|c| selection.contains(&c.id) && c.kind == ClipKind::Video)
            .find_map(|c| {
                let asset = c.asset_id.and_then(|id| self.project.asset(id))?;
                (asset.width > 0 && asset.height > 0).then_some(asset.id)
            })
    }

    /// Whether the sequence already has this asset's frame size and rate
    /// (original `EditorModel.sequenceMatches`).
    pub fn sequence_matches(&self, asset: AssetId) -> bool {
        let Some(asset) = self.project.asset(asset) else {
            return false;
        };
        asset.width == i64::from(self.project.width)
            && asset.height == i64::from(self.project.height)
            && standard_fps(asset.fps) == self.project.fps
    }

    /// Match Sequence to Clip (original `EditorModel.matchSequence`): sets
    /// the sequence's frame size and rate to the video's. One undo step.
    pub fn match_sequence(&mut self, asset: AssetId) -> Result<(), EditorError> {
        let found = self
            .project
            .asset(asset)
            .cloned()
            .ok_or(EditorError::Edit(EditError::AssetNotFound(asset)))?;
        if found.kind != editroom_project::MediaKind::Video || found.width <= 0 || found.height <= 0
        {
            return Err(EditorError::Unsupported(format!(
                "asset {asset} is not a video with a usable frame size"
            )));
        }
        let width = u32::try_from(found.width).map_err(|_| {
            EditorError::Unsupported("the asset's width is out of range".to_owned())
        })?;
        let height = u32::try_from(found.height).map_err(|_| {
            EditorError::Unsupported("the asset's height is out of range".to_owned())
        })?;
        let fps = standard_fps(found.fps);
        self.edit_project(LABEL_MATCH_SEQUENCE, |project| {
            project.set_sequence(width, height)?;
            project.set_fps(fps)
        })
    }

    /// Sets the sequence frame rate and locks the settings (original
    /// `EditorModel.setFPS`). One undo step.
    pub fn set_fps(&mut self, fps: f64) -> Result<(), EditorError> {
        let fps = finite(fps, "frame rate")?;
        self.edit_project(LABEL_FPS, |project| project.set_fps(fps))
    }

    /// Turns HDR on or off and locks the settings (original `setHDR`: a
    /// no-op when the sequence is already in that range — no undo step and
    /// no settings lock until it actually changes). One undo step.
    pub fn set_hdr(&mut self, on: bool) -> Result<(), EditorError> {
        if (self.project.hdr == Some(true)) == on {
            return Ok(());
        }
        self.edit_project(LABEL_HDR, |project| {
            project.set_hdr(on);
            Ok(())
        })
    }

    /// The export settings the render plan and exporter consume.
    pub fn export_settings(&self) -> &ExportSettings {
        &self.export_settings
    }

    /// Replaces the export settings (not part of the undo stack). Every
    /// number is checked first (finite loudness/ceiling/reframe/crop, a
    /// positive custom size and height); an invalid set is refused whole.
    pub fn set_export_settings(&mut self, settings: ExportSettings) -> Result<(), EditorError> {
        validate_export_settings(&settings)?;
        self.export_settings = settings;
        Ok(())
    }

    /// Sets the export loudness target in LUFS, or clears it (original
    /// `ExportSettings.loudness`). Refuses a non-finite target.
    pub fn set_loudness_target(&mut self, target: Option<f64>) -> Result<(), EditorError> {
        if let Some(t) = target {
            if !t.is_finite() {
                return Err(EditorError::Unsupported(format!(
                    "loudness target is not a number ({t})"
                )));
            }
            self.export_settings.loudness = Some(t);
        } else {
            self.export_settings.loudness = None;
        }
        Ok(())
    }

    /// Sets the export true-peak ceiling in dBTP, or `None` for the
    /// format's own ceiling (WAV −1.1, video −1.5).
    pub fn set_true_peak(&mut self, db: Option<f64>) -> Result<(), EditorError> {
        if let Some(db) = db
            && !db.is_finite()
        {
            return Err(EditorError::Unsupported(format!(
                "true-peak ceiling is not a number ({db})"
            )));
        }
        self.export_settings.true_peak_db = db;
        Ok(())
    }

    /// Sets the export output shape and the reframe crop centre (0...1
    /// across and down), clamped into the frame (original
    /// `ExportSettings.shape` / `reframe`). Non-finite coordinates are
    /// refused.
    pub fn set_reframe(
        &mut self,
        shape: ExportShape,
        reframe: (f64, f64),
    ) -> Result<(), EditorError> {
        if !reframe.0.is_finite() || !reframe.1.is_finite() {
            return Err(EditorError::Unsupported(format!(
                "reframe centre must be finite numbers ({}, {})",
                reframe.0, reframe.1
            )));
        }
        self.export_settings.shape = shape;
        self.export_settings.reframe = (reframe.0.clamp(0.0, 1.0), reframe.1.clamp(0.0, 1.0));
        Ok(())
    }

    /// Sets an explicit normalized crop rectangle for arbitrary reframes, or
    /// clears it. The rectangle must be finite, positive and inside 0...1.
    pub fn set_export_crop(&mut self, crop: Option<NormalizedCrop>) -> Result<(), EditorError> {
        if let Some(crop) = crop {
            validate_crop(crop)?;
        }
        self.export_settings.crop = crop;
        Ok(())
    }

    /// Compiles the project into the render IR with the current export
    /// settings.
    pub fn render_plan(&self) -> RenderPlan {
        RenderPlan::compile(&self.project, &self.export_settings)
    }

    /// Compiles the project into the render IR with the given settings.
    pub fn render_plan_with(&self, settings: &ExportSettings) -> RenderPlan {
        RenderPlan::compile(&self.project, settings)
    }

    /// Clears every marker as one undo step (original `clearMarkers`).
    pub fn clear_markers(&mut self) {
        if self.project.markers().is_empty() {
            return;
        }
        let _ = self.edit(LABEL_CLEAR_MARKERS, |project| {
            project.markers = None;
            Ok(())
        });
    }

    /// A time snapped to the frame grid (original `Project.snapFrame`),
    /// guarded against a missing frame rate.
    fn snap_time(&self, t: f64) -> f64 {
        if self.project.fps > 0.0 && self.project.fps.is_finite() {
            (t * self.project.fps).round() / self.project.fps
        } else {
            t
        }
    }

    // ---- The session duties every edit goes through

    /// Runs one user action on the document. When the action returns and the
    /// document differs from before, the state from before is one undo step
    /// with `label` and the document is dirty; when it returns an error the
    /// document is put back untouched (the project crate may have changed
    /// part of it before failing).
    fn edit<T>(
        &mut self,
        label: &str,
        action: impl FnOnce(&mut Project) -> Result<T, EditorError>,
    ) -> Result<T, EditorError> {
        let before = self.project.clone();
        match action(&mut self.project) {
            Ok(value) => {
                self.changed_since(before, label);
                Ok(value)
            }
            Err(error) => {
                self.project = before;
                Err(error)
            }
        }
    }

    /// The same, for an action that fails with the project crate's error.
    fn edit_project<T>(
        &mut self,
        label: &str,
        action: impl FnOnce(&mut Project) -> Result<T, EditError>,
    ) -> Result<T, EditorError> {
        self.edit(label, |project| action(project).map_err(EditorError::Edit))
    }

    /// Records `before` as an undo step if the document moved from it.
    fn changed_since(&mut self, before: Project, label: &str) -> bool {
        if self.project == before {
            return false;
        }
        self.history.push(&before, label);
        self.dirty = true;
        self.revision += 1;
        true
    }

    /// An undo or redo put another document in place: same bookkeeping.
    fn document_replaced(&mut self) {
        self.dirty = true;
        self.revision += 1;
    }

    /// Whether a time can sit on this project's frame grid without
    /// overflowing to infinity when multiplied by fps.
    fn valid_time(&self, value: f64) -> bool {
        value.is_finite() && (value * self.project.fps).is_finite()
    }

    /// A time from outside that must be usable as a frame-grid time: it has
    /// to be finite and stay finite when snapped (`value * fps`). A huge
    /// finite number that overflowed to infinity would otherwise be saved as
    /// `null` and make the project unreadable.
    fn finite_time(&self, value: f64, what: &str) -> Result<f64, EditorError> {
        if !value.is_finite() {
            return Err(EditorError::Unsupported(format!(
                "{what} is not a number ({value})"
            )));
        }
        if !(value * self.project.fps).is_finite() {
            return Err(EditorError::Unsupported(format!(
                "{what} is too large for the frame grid ({value})"
            )));
        }
        Ok(value)
    }
}

/// Validates a colour grade's numbers: every field must be finite (NaN or
/// infinity would make the project unsaveable).
fn validate_grade(grade: &ColorGrade) -> Result<(), EditorError> {
    let values = [
        ("lookIntensity", grade.look_intensity),
        ("exposure", grade.exposure),
        ("contrast", grade.contrast),
        ("saturation", grade.saturation),
        ("temperature", grade.temperature),
        ("tint", grade.tint),
        ("shadows.x", grade.shadows.x),
        ("shadows.y", grade.shadows.y),
        ("midtones.x", grade.midtones.x),
        ("midtones.y", grade.midtones.y),
        ("highlights.x", grade.highlights.x),
        ("highlights.y", grade.highlights.y),
        ("shadowsLevel", grade.shadows_level),
        ("midtonesLevel", grade.midtones_level),
        ("highlightsLevel", grade.highlights_level),
    ];
    for (name, value) in values {
        if !value.is_finite() {
            return Err(EditorError::Unsupported(format!(
                "grade {name} is not a number ({value})"
            )));
        }
    }
    Ok(())
}

/// Validates a normalized crop rectangle: finite, positive and inside the
/// frame.
fn validate_crop(crop: NormalizedCrop) -> Result<(), EditorError> {
    let finite = [crop.x, crop.y, crop.width, crop.height];
    if finite.iter().any(|v| !v.is_finite()) {
        return Err(EditorError::Unsupported(format!(
            "crop must be finite numbers ({}, {}, {}, {})",
            crop.x, crop.y, crop.width, crop.height
        )));
    }
    if crop.width <= 0.0 || crop.height <= 0.0 {
        return Err(EditorError::Unsupported(format!(
            "crop size must be positive ({}, {})",
            crop.width, crop.height
        )));
    }
    if crop.x < -1e-9
        || crop.y < -1e-9
        || crop.x + crop.width > 1.0 + 1e-9
        || crop.y + crop.height > 1.0 + 1e-9
    {
        return Err(EditorError::Unsupported(format!(
            "crop must sit inside the frame (x={}, y={}, w={}, h={})",
            crop.x, crop.y, crop.width, crop.height
        )));
    }
    Ok(())
}

/// Validates export settings before they replace the editor's.
fn validate_export_settings(settings: &ExportSettings) -> Result<(), EditorError> {
    if let Some(loudness) = settings.loudness
        && !loudness.is_finite()
    {
        return Err(EditorError::Unsupported(format!(
            "loudness target is not a number ({loudness})"
        )));
    }
    if let Some(peak) = settings.true_peak_db
        && !peak.is_finite()
    {
        return Err(EditorError::Unsupported(format!(
            "true-peak ceiling is not a number ({peak})"
        )));
    }
    if !settings.reframe.0.is_finite() || !settings.reframe.1.is_finite() {
        return Err(EditorError::Unsupported(format!(
            "reframe centre must be finite numbers ({}, {})",
            settings.reframe.0, settings.reframe.1
        )));
    }
    if let Some(crop) = settings.crop {
        validate_crop(crop)?;
    }
    if let Some((w, h)) = settings.custom_size
        && (w == 0 || h == 0)
    {
        return Err(EditorError::Unsupported(format!(
            "output size must be positive ({w}x{h})"
        )));
    }
    if settings.height == Some(0) {
        return Err(EditorError::Unsupported(
            "output height must be positive".to_owned(),
        ));
    }
    Ok(())
}

/// A time or level from outside: not a number is refused, never stored
/// (a NaN in the document would make saving fail).
fn finite(value: f64, what: &str) -> Result<f64, EditorError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(EditorError::Unsupported(format!(
            "{what} is not a number ({value})"
        )))
    }
}

impl Drop for Editor {
    /// Stops the export (cancelling one still running) and the worker pool.
    /// Waits for the threads until the shutdown budget runs out; a worker
    /// mid-decode finishes on its own (see `jobs.rs`).
    fn drop(&mut self) {
        if let Some(job) = self.export.take() {
            job.shutdown(Instant::now() + SHUTDOWN_BUDGET);
        }
        // Each gets its own budget: a slow export shutdown must not eat the
        // time the visual workers get to finish.
        self.visuals.shutdown(Instant::now() + SHUTDOWN_BUDGET);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_project::{Clip, ClipKind, MediaAsset, MediaKind};

    fn audio_project(source_starts: &[f64]) -> (Editor, Vec<ClipId>) {
        let mut editor = Editor::empty();
        let a1 = editor.project.audio_tracks[0].id;
        let mut ids = Vec::new();
        for &source_start in source_starts {
            let asset_id = AssetId::new_v4();
            editor.project.assets.push(MediaAsset {
                id: asset_id,
                path: format!("/media/{asset_id}.wav"),
                relative_path: None,
                playable_path: None,
                name: "sound".into(),
                kind: MediaKind::Audio,
                duration: 20.0,
                width: 0,
                height: 0,
                fps: 0.0,
                has_audio: true,
                bookmark: None,
                other: Default::default(),
            });
            let clip = Clip {
                id: ClipId::new_v4(),
                track_id: a1,
                kind: ClipKind::Audio,
                asset_id: Some(asset_id),
                start: 0.0,
                duration: 2.0,
                source_start,
                ..Clip::default()
            };
            ids.push(clip.id);
            editor.project.clips.push(clip);
        }
        (editor, ids)
    }

    fn constant_wave(len: usize, peak: f32) -> crate::Waveform {
        crate::Waveform {
            peaks_per_second: 10,
            min: vec![-peak; len],
            max: vec![peak; len],
            rms: vec![peak; len],
        }
    }

    #[test]
    fn audio_levels_read_the_cached_waveform_relative_to_the_clip() {
        // A clip starting 5 s into its source: the cached waveform holds only
        // the clip's own source span. Indexing by absolute source time
        // (5 s * 10 pps = 50) would fall past the 20-sample waveform.
        let (mut editor, ids) = audio_project(&[5.0]);
        let clip = ids[0];
        editor
            .visuals
            .put_waveform_for_test(&editor.project, clip, constant_wave(20, 0.1));
        let (envelope, peak) = editor
            .audio_levels(clip)
            .expect("levels from the clip's relative waveform");
        assert!((envelope - (-20.0)).abs() < 1e-5, "{envelope}");
        assert!((peak - (-20.0)).abs() < 1e-5, "{peak}");

        // Silence gives None, not a NaN.
        let (mut editor, ids) = audio_project(&[5.0]);
        let clip = ids[0];
        editor
            .visuals
            .put_waveform_for_test(&editor.project, clip, constant_wave(20, 0.0));
        assert_eq!(editor.audio_levels(clip), None);
    }

    #[test]
    fn even_out_levels_measures_clips_with_deep_source_starts() {
        let (mut editor, ids) = audio_project(&[5.0, 7.0]);
        let (loud, quiet) = (ids[0], ids[1]);
        // 0.1 = -20 dB, 0.05 = -26.02 dB; both waveforms are only their
        // clip's own span although the clips start deep in their sources.
        editor
            .visuals
            .put_waveform_for_test(&editor.project, loud, constant_wave(20, 0.1));
        editor
            .visuals
            .put_waveform_for_test(&editor.project, quiet, constant_wave(20, 0.05));
        let steps = editor.history().labels().count();
        editor.even_out_levels(&[], false).expect("even out levels");
        assert_eq!(editor.history().labels().count(), steps + 1);
        assert_eq!(editor.history().labels().last(), Some("Even Out Levels"));
        let loud_gain = editor.project.clip(loud).expect("loud").gain_db;
        let quiet_gain = editor.project.clip(quiet).expect("quiet").gain_db;
        assert!(loud_gain.abs() < 0.11, "loud gain {loud_gain}");
        assert!(
            (quiet_gain - 6.0).abs() < 0.11,
            "quiet gain {quiet_gain} should bring -26 dB up to -20 dB"
        );
        assert!(editor.undo());
        assert_eq!(editor.project.clip(quiet).expect("quiet").gain_db, 0.0);
    }

    #[test]
    fn caption_targets_follow_the_originals_three_way_rule() {
        // video with linked sound + standalone music, and a second project
        // with only music (no talking clips).
        fn build(with_video_sound: bool) -> (Editor, Vec<ClipId>, Option<ClipId>, ClipId) {
            let mut editor = Editor::empty();
            let v1 = editor.project.video_tracks[0].id;
            let a1 = editor.project.audio_tracks[0].id;
            let a2 = editor.project.audio_tracks[1].id;
            let video_asset = AssetId::new_v4();
            let audio_asset = AssetId::new_v4();
            editor.project.assets.push(MediaAsset {
                id: video_asset,
                path: "/m/v.mp4".into(),
                relative_path: None,
                playable_path: None,
                name: "v".into(),
                kind: MediaKind::Video,
                duration: 10.0,
                width: 1920,
                height: 1080,
                fps: 30.0,
                has_audio: true,
                bookmark: None,
                other: Default::default(),
            });
            editor.project.assets.push(MediaAsset {
                id: audio_asset,
                path: "/m/m.wav".into(),
                relative_path: None,
                playable_path: None,
                name: "m".into(),
                kind: MediaKind::Audio,
                duration: 10.0,
                width: 0,
                height: 0,
                fps: 0.0,
                has_audio: true,
                bookmark: None,
                other: Default::default(),
            });
            let link = ClipId::new_v4();
            let mut ids = Vec::new();
            let sound_id = if with_video_sound {
                let sound = Clip {
                    id: ClipId::new_v4(),
                    track_id: a1,
                    kind: ClipKind::Audio,
                    asset_id: Some(video_asset),
                    start: 0.0,
                    duration: 4.0,
                    link_id: Some(link),
                    ..Clip::default()
                };
                let sound_id = sound.id;
                let video = Clip {
                    id: ClipId::new_v4(),
                    track_id: v1,
                    kind: ClipKind::Video,
                    asset_id: Some(video_asset),
                    start: 0.0,
                    duration: 4.0,
                    link_id: Some(link),
                    ..Clip::default()
                };
                ids.push(video.id);
                ids.push(sound_id);
                editor.project.clips.push(video);
                editor.project.clips.push(sound);
                Some(sound_id)
            } else {
                None
            };
            let music = Clip {
                id: ClipId::new_v4(),
                track_id: a2,
                kind: ClipKind::Audio,
                asset_id: Some(audio_asset),
                start: 0.0,
                duration: 4.0,
                ..Clip::default()
            };
            let music_id = music.id;
            ids.push(music_id);
            editor.project.clips.push(music);
            (editor, ids, sound_id, music_id)
        }

        // Empty selection: only the default talking clips (the video's
        // sound) get captions; the standalone music stays untouched.
        let (mut editor, ids, sound, music) = build(true);
        let sound = sound.expect("video sound");
        let all = ids.clone();
        let count = editor
            .toggle_captions(&[])
            .expect("add from empty selection");
        assert_eq!(count, 1, "only the default talking clip is marked");
        assert_eq!(
            editor.project().clip(sound).expect("sound").captioned,
            Some(true)
        );
        assert_eq!(editor.project().clip(music).expect("music").captioned, None);
        assert!(editor.project().captions.is_some());

        // All clips selected (sound + music): adding uses the talking set;
        // once the music is captioned too, toggling removes the selection's
        // own targets (sound + music), not just the default talking set.
        editor
            .toggle_captions(&all)
            .expect("add (already captioned)");
        assert_eq!(editor.project().clip(music).expect("music").captioned, None);
        let count = editor
            .toggle_captions(&[music])
            .expect("caption the music clip");
        assert_eq!(count, 1);
        assert_eq!(
            editor.project().clip(music).expect("music").captioned,
            Some(true)
        );
        assert!(
            editor.all_captioned(&all),
            "everything selected is captioned"
        );
        let count = editor.toggle_captions(&all).expect("remove on all");
        assert_eq!(count, 2, "selection targets are the sound and the music");
        assert_eq!(editor.project().clip(sound).expect("sound").captioned, None);
        assert_eq!(editor.project().clip(music).expect("music").captioned, None);
        assert!(editor.project().captions.is_none());

        // Only music in the project (no default talking clips): an empty
        // selection has nothing to add (captionTargets(empty) is empty).
        let (mut editor, _, _, _) = build(false);
        let steps = editor.history().labels().count();
        assert_eq!(editor.toggle_captions(&[]).expect("empty add"), 0);
        assert_eq!(editor.history().labels().count(), steps, "no step recorded");
        assert!(editor.project().captions.is_none());
        // Everything selected and no talking clips: captionTargets(all)
        // includes the music, so all-select captions it and toggling again
        // removes it.
        let all: Vec<ClipId> = editor.project().clips.iter().map(|c| c.id).collect();
        assert_eq!(editor.toggle_captions(&all).expect("add all music"), 1);
        assert!(editor.all_captioned(&all));
        assert_eq!(editor.toggle_captions(&all).expect("remove all music"), 1);
        assert!(editor.project().captions.is_none());
    }
}

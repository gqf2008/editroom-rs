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

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use editroom_project::{
    AssetId, BlendMode, CaptionStyle, ClipBlend, ClipId, ClipKind, ClipTransform, ColorGrade,
    CopiedProperties, EditError, Equalizer, ExportSettings, ExportShape, FadeCurve, GradeCopy,
    History, Marker, MarkerTint, MediaAsset, MoveOptions, NormalizedCrop, Project, RenderPlan,
    TextStyle, TrackId, TrackKind, Transition,
};

use editroom_project::effects::{AxisMove, ZoomMode, ZoomMove};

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
const LABEL_RENAME_MARKER: &str = "Rename Marker";
const LABEL_SET_MARKER_TINT: &str = "Set Marker Tint";
const LABEL_MOVE_MARKER: &str = "Move Marker";
const LABEL_SET_IN: &str = "Set In";
const LABEL_CLEAR_IN: &str = "Clear In";
const LABEL_SET_OUT: &str = "Set Out";
const LABEL_CLEAR_OUT: &str = "Clear Out";
const LABEL_CLEAR_IN_OUT: &str = "Clear In and Out";
const LABEL_SET_IN_OUT: &str = "Set In and Out";
const LABEL_GAIN: &str = "Set Gain";
const LABEL_RELINK: &str = "Relink";
const LABEL_REMOVE_MEDIA: &str = "Delete Media";
const LABEL_REMOVE_FOLDER: &str = "Delete Folder";
const LABEL_RELOAD_MEDIA: &str = "Reload from Disk";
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
const LABEL_CAPTION_STYLE: &str = "Set Caption Style";
const LABEL_CAPTION_RESET: &str = "Reset Caption Style";
/// One live session for caption style and text edits: consecutive changes
/// coalesce into one undo step until `end_live_edit` (slider released, text
/// field closed) or another edit (original `setCaptionStyle(live:)` /
/// `typeCaptionText` sharing `EditorModel.live`).
const CAPTION_LIVE_KEY: &str = "caption";
const LABEL_CAPTIONS_HIDDEN: &str = "Hide Captions";
const LABEL_CAPTIONS_SHOWN: &str = "Show Captions";
const LABEL_SEQUENCE: &str = "Set Sequence";
const LABEL_MATCH_SEQUENCE: &str = "Match Sequence";
const LABEL_FPS: &str = "Set Frame Rate";
const LABEL_HDR: &str = "Set Dynamic Range";
const LABEL_CLEAR_MARKERS: &str = "Clear All Markers";
const LABEL_SET_TEXT: &str = "Set Text Style";
const LABEL_SET_TRANSFORM: &str = "Set Transform";
const LABEL_RESET_TRANSFORM: &str = "Reset Transform";
const LABEL_TOGGLE_ZOOM: &str = "Toggle Zoom";
const LABEL_TOGGLE_AXIS_MOVE: &str = "Toggle Position Animation";
const LABEL_SET_OPACITY: &str = "Set Opacity";
const LABEL_SET_BLEND: &str = "Set Blend";
const LABEL_REMOVE_BLEND: &str = "Remove Blend";
const LABEL_CUT_TO_BEAT: &str = "Cut to Beat";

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
    /// Cached source-colour probe results for the preview: reused across
    /// compositor rebuilds that keep the same revision, ffmpeg binary and
    /// media layers (a caption-overlay-only rebuild), invalidated by any
    /// revision or source-set change (issue 44).
    pub(crate) preview_probe: Option<crate::preview::PreviewProbeCache>,
    /// The open live edit (marker drag / name typing): the snapshot taken
    /// before it, its label and its key. Consecutive live edits with the same
    /// key update the document without recording a step; the step is only
    /// pushed when the session ends — at [`Editor::end_live_edit`], before
    /// any other edit, or at `undo`/`redo` — and only when the document
    /// differs from the snapshot (original `EditorModel.live`/`commitLive`).
    live: Option<LiveEdit>,
    /// Files in linked folders that could not be read when a folder was
    /// scanned: not tried again by `sync_folders` until the editor is closed
    /// (original `EditorModel.unreadable`, EditorModel.swift:115,1657).
    pub(crate) unreadable: HashSet<String>,
    /// The size and modification time of each library item's file as it was
    /// last probed, so re-importing a file that changed on disk probes it
    /// again (original `MediaStore`'s file stamps / `reopenReturned`).
    pub(crate) stamps: HashMap<AssetId, crate::folders::FileStamp>,
}

/// What one [`Editor::reload_assets`] did.
#[derive(Debug, Default)]
pub struct ReloadOutcome {
    /// How many library items were probed again and updated.
    pub reloaded: usize,
    /// The items that could not be probed (kept exactly as they were), with
    /// why.
    pub failed: Vec<(AssetId, EditorError)>,
}

/// One open live edit (original `liveSnapshot` plus this crate's undo label
/// and coalescing key).
struct LiveEdit {
    snapshot: Project,
    label: &'static str,
    key: String,
    /// The dirty flag before the session began: a live session that returns
    /// to its snapshot puts the flag back instead of leaving a false `•`.
    dirty_before: bool,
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
            preview_probe: None,
            live: None,
            unreadable: HashSet::new(),
            stamps: HashMap::new(),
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

    // Imports (files and folders) live in `folders.rs` beside the folder
    // scan and sync; `Editor::import` there does the original `importFiles`.

    /// Applies already-probed library items from a background import thread:
    /// an asset whose path is already in the library is not added twice.
    /// One undo step when anything was added; thumbnails are queued.
    pub fn import_probed(
        &mut self,
        assets: Vec<MediaAsset>,
        failed: Vec<(PathBuf, EditorError)>,
    ) -> ImportOutcome {
        self.commit_live();
        let before = self.project.clone();
        let mut outcome = ImportOutcome {
            added: Vec::new(),
            failed,
            ..Default::default()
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
        // The bookmark follows the item to its new file (original
        // `relink`: `found.bookmark = Bookmark.make(fresh.path)`).
        let bookmark = editroom_media::bookmark::make(&path_text);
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
            item.bookmark = bookmark;
            Ok(())
        })?;
        self.visuals.invalidate_asset(asset);
        self.refresh_stamps(&[asset]);
        Ok(())
    }

    /// Opens library items' files again as they are on disk now (original
    /// `EditorModel.reloadMedia(_:)`, `EditorModel.swift:3361–3390`): probes
    /// each existing file and refreshes `playablePath`, `duration`, `width`,
    /// `height`, `fps` and `hasAudio`; clips keep their places and trims,
    /// except a clip past the end of a file that got shorter is cut to fit
    /// (or dropped when it starts past the end). One undo step when anything
    /// changed (the original applied the metadata directly and only the
    /// clip fitting through `mutate`; this editor keeps every document
    /// change undoable).
    ///
    /// Items whose file is missing are skipped (the original's
    /// `fileExists` guard); a file that fails to probe is left unchanged and
    /// reported in [`ReloadOutcome::failed`]. Cached posters, filmstrips and
    /// waveforms of the reloaded items are dropped.
    pub fn reload_assets(&mut self, assets: &[AssetId]) -> ReloadOutcome {
        let mut outcome = ReloadOutcome::default();
        let (fresh, failed) = crate::folders::probe_reload(&self.project, assets);
        outcome.failed = failed;
        if fresh.is_empty() {
            return outcome;
        }
        let ids: Vec<AssetId> = fresh.iter().map(|(id, _)| *id).collect();
        let result = self.edit(LABEL_RELOAD_MEDIA, |project| {
            Ok(crate::folders::apply_reload(project, &fresh))
        });
        match result {
            Ok(applied) => {
                for id in &applied {
                    self.visuals.invalidate_asset(*id);
                }
                self.refresh_stamps(&ids);
                outcome.reloaded = fresh.len();
            }
            Err(error) => {
                // `edit` only fails when the closure does; there is none to
                // fail here, but keep the outcome honest if that changes.
                if let Some(id) = ids.first() {
                    outcome.failed.push((
                        *id,
                        EditorError::Unsupported(format!("reload failed: {error}")),
                    ));
                }
            }
        }
        outcome
    }

    /// Takes library items out of the project (the files stay where they
    /// are), with any clips that use them: a video and its linked sound both
    /// go. Files in a linked folder are left out of the folder from now on
    /// (`hiddenMedia`), and a linked folder with nothing left is let go
    /// (original `EditorModel.removeAssets(_:)`, `EditorModel.swift:2009`).
    /// One undo step; returns how many library items were removed.
    pub fn remove_assets(&mut self, assets: &[AssetId]) -> Result<usize, EditorError> {
        if assets.is_empty() {
            return Ok(0);
        }
        let removed = self.edit_project(LABEL_REMOVE_MEDIA, |project| {
            Ok(project.remove_assets(assets, &[]))
        })?;
        for id in &removed {
            self.visuals.invalidate_asset(*id);
        }
        Ok(removed.len())
    }

    /// Takes a folder in the Media panel out of the project, with everything
    /// in it and the clips that use those items (original
    /// `EditorModel.removeFolder(_:)`). One undo step; returns how many
    /// library items were removed.
    pub fn remove_folder(&mut self, folder: &str) -> Result<usize, EditorError> {
        let removed = self.edit_project(LABEL_REMOVE_FOLDER, |project| {
            Ok(project.remove_folder(folder))
        })?;
        for id in &removed {
            self.visuals.invalidate_asset(*id);
        }
        Ok(removed.len())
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
        self.commit_live();
        if self.history.undo(&mut self.project).is_none() {
            return false;
        }
        self.document_replaced();
        true
    }

    /// Redoes the step last undone; `false` when there is none.
    pub fn redo(&mut self) -> bool {
        self.commit_live();
        if self.history.redo(&mut self.project).is_none() {
            return false;
        }
        self.document_replaced();
        true
    }

    /// Whether Undo can change the document: a recorded step, or an open live
    /// edit that differs from its snapshot (original `EditorModel.canUndo`
    /// counts the pending `liveSnapshot`).
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
            || self
                .live
                .as_ref()
                .is_some_and(|live| live.snapshot != self.project)
    }

    /// Whether Redo can change the document (the redo stack; an open live
    /// edit leaves it untouched until it commits).
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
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

    /// Renames a marker (original `renameMarker`, which runs through `live`):
    /// consecutive calls for the same marker share one undo step for the
    /// whole editing session, until [`Editor::end_live_edit`] (the panel
    /// closes or the field blurs) or another edit; a session that returns
    /// the name to where it started records no step and keeps the document
    /// clean. An unknown id changes nothing and records no step.
    pub fn rename_marker(&mut self, id: MarkerId, name: impl Into<String>) {
        let name = name.into();
        let key = format!("marker-name:{id}");
        let _ = self.edit_live(LABEL_RENAME_MARKER, &key, |project| {
            if let Some(marker) = marker_mut(project, id) {
                marker.name = name;
            }
            Ok(())
        });
    }

    /// Sets a marker's tint (original `updateMarker`) as one undo step. An
    /// unknown id changes nothing and records no step.
    pub fn set_marker_tint(&mut self, id: MarkerId, tint: MarkerTint) {
        let _ = self.edit(LABEL_SET_MARKER_TINT, |project| {
            if let Some(marker) = marker_mut(project, id) {
                marker.tint = tint;
            }
            Ok(())
        });
    }

    /// Moves a marker to the nearest frame (original `updateMarkerLive`): a
    /// drag's sequence of calls shares one undo step until
    /// [`Editor::end_live_edit`] (the drag is released) or another edit; a
    /// drag that ends back on its starting frame records no step and keeps
    /// the document clean. An unknown id changes nothing; a non-finite or
    /// grid-overflowing time is refused like [`Editor::add_marker`].
    pub fn move_marker(&mut self, id: MarkerId, t: f64) -> Result<(), EditorError> {
        let t = self.finite_time(t, "marker time")?;
        let snapped = self.snap_time(t);
        let key = format!("marker-move:{id}");
        let _ = self.edit_live(LABEL_MOVE_MARKER, &key, |project| {
            if let Some(marker) = marker_mut(project, id) {
                marker.time = snapped;
            }
            Ok(())
        });
        Ok(())
    }

    /// Ends the open live edit (marker drag released, name field closed or
    /// blurred): records its undo step when the document differs from the
    /// snapshot taken before it (original `commitLive`); a session that
    /// ended where it started records nothing. A no-op when no live edit is
    /// open.
    pub fn end_live_edit(&mut self) {
        self.commit_live();
    }

    /// Throws away the open live edit without recording an undo step
    /// (original `EditorModel.discardLive`): the project returns to the
    /// snapshot taken before the live session and the dirty flag to its
    /// previous state; the revision moves so preview caches rebuild. A
    /// no-op when no live edit is open.
    pub fn discard_live_edit(&mut self) {
        let Some(live) = self.live.take() else {
            return;
        };
        if self.project == live.snapshot {
            self.dirty = live.dirty_before;
            return;
        }
        self.project = live.snapshot;
        self.dirty = live.dirty_before;
        self.revision += 1;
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

    // ---- Text style, transform, opacity, blend, cut to beat

    /// Replaces what a title says and how it looks (the original inspector's
    /// `textSection` edits, committed as one `mutate`). `clip` must be a text
    /// clip on an unlocked track; every number of `style` must be finite and
    /// in range ([`TEXT_SIZE_RANGE`], the position as a fraction of the
    /// frame in [`TEXT_POSITION_RANGE`], letter spacing in
    /// [`TEXT_TRACKING_RANGE`], colours 0…1, outline width 0…200, shadow
    /// opacity 0…1 / blur and distance 0…400 / angle ±3600), otherwise the
    /// call is `Unsupported` and nothing changes. One undo step; an
    /// identical style records no step.
    pub fn set_text_style(&mut self, clip: ClipId, style: TextStyle) -> Result<(), EditorError> {
        validate_text_style(&style)?;
        self.ensure_clip_kind(clip, ClipKind::Text)?;
        self.edit(LABEL_SET_TEXT, |project| {
            let index = project
                .clips
                .iter()
                .position(|c| c.id == clip)
                .ok_or(EditorError::Edit(EditError::ClipNotFound(clip)))?;
            project.clips[index].text = style;
            Ok(())
        })
    }

    /// Changes only what a title says (the original `TitleTextBox`), keeping
    /// its look. One undo step; an identical string records no step.
    pub fn set_text_string(
        &mut self,
        clip: ClipId,
        string: impl Into<String>,
    ) -> Result<(), EditorError> {
        self.ensure_clip_kind(clip, ClipKind::Text)?;
        let string = string.into();
        self.edit(LABEL_SET_TEXT, |project| {
            let index = project
                .clips
                .iter()
                .position(|c| c.id == clip)
                .ok_or(EditorError::Edit(EditError::ClipNotFound(clip)))?;
            project.clips[index].text.string = string;
            Ok(())
        })
    }

    /// Sets or clears a clip's scale, position and (as `other` keys)
    /// rotation and their animations (original `ClipTransform`; the
    /// inspector's `transformSection`). `clip` must be a video, image or
    /// solid on an unlocked track; `None` — or an identity transform
    /// without a rotation — clears it. Every number must be finite: scale in
    /// [`ClipTransform::SCALE_RANGE`], offsets within
    /// ±[`TRANSFORM_OFFSET_LIMIT`], rotation (degrees, `other["rotation"]`)
    /// within ±[`TRANSFORM_ROTATION_LIMIT`] and the zoom / X / Y moves'
    /// points finite; otherwise `Unsupported` and nothing changes. One undo
    /// step (labelled Reset when cleared).
    pub fn set_transform(
        &mut self,
        clip: ClipId,
        transform: Option<ClipTransform>,
    ) -> Result<(), EditorError> {
        let transform = transform.filter(|tf| !(tf.is_identity() && !has_rotation(tf)));
        if let Some(tf) = &transform {
            validate_transform(tf)?;
        }
        self.ensure_transformable(clip)?;
        let label = if transform.is_some() {
            LABEL_SET_TRANSFORM
        } else {
            LABEL_RESET_TRANSFORM
        };
        self.edit(label, |project| {
            let index = project
                .clips
                .iter()
                .position(|c| c.id == clip)
                .ok_or(EditorError::Edit(EditError::ClipNotFound(clip)))?;
            project.clips[index].transform = transform;
            Ok(())
        })
    }

    /// Sets a clip's scale the way the inspector's Scale slider does
    /// (`transformSection`: the value is rounded to a tenth of a percent and
    /// the offsets are kept inside the frame). One undo step.
    pub fn set_transform_scale(&mut self, clip: ClipId, scale: f64) -> Result<(), EditorError> {
        let scale = finite(scale, "scale")?;
        if !(ClipTransform::SCALE_RANGE.0..=ClipTransform::SCALE_RANGE.1).contains(&scale) {
            return Err(EditorError::Unsupported(format!(
                "scale must be between {} and {} ({scale})",
                ClipTransform::SCALE_RANGE.0,
                ClipTransform::SCALE_RANGE.1
            )));
        }
        let mut transform = self.existing_transform(clip)?;
        transform.scale = (scale * 1000.0).round() / 1000.0;
        transform.clamp_offsets();
        self.set_transform(clip, Some(transform))
    }

    /// Sets a clip's position as a fraction of the frame (0.5, 0.5 is the
    /// centre), like the inspector's X and Y rows (a clip that fills the
    /// frame is kept inside it). One undo step.
    pub fn set_transform_offset(
        &mut self,
        clip: ClipId,
        x: f64,
        y: f64,
    ) -> Result<(), EditorError> {
        let x = finite(x, "x")?;
        let y = finite(y, "y")?;
        let mut transform = self.existing_transform(clip)?;
        transform.x = transform.clamped_axis(x);
        transform.y = transform.clamped_axis(y);
        self.set_transform(clip, Some(transform))
    }

    /// Sets a clip's rotation in degrees, clockwise (the `rotation` key the
    /// renderer reads on a transform). One undo step.
    pub fn set_transform_rotation(
        &mut self,
        clip: ClipId,
        degrees: f64,
    ) -> Result<(), EditorError> {
        let degrees = finite(degrees, "rotation")?;
        let mut transform = self.existing_transform(clip)?;
        if degrees.abs() < 1e-9 {
            transform.other.remove("rotation");
        } else {
            // The map's value type is the project's JSON value; `into` builds
            // it from the number without this crate naming serde_json.
            transform
                .other
                .insert("rotation".to_owned(), degrees.into());
        }
        self.set_transform(clip, Some(transform))
    }

    /// The zoom button on Scale (original `EditorModel.toggleZoom`): turns
    /// the zoom animation on for every transformable clip in `clips` (a
    /// clip at 100 % is zoomed to 200 %, each move fitted to its own
    /// length), or off when they all have one — one undo step either way.
    /// Nothing transformable records no step.
    pub fn toggle_zoom(&mut self, clips: &[ClipId]) -> Result<(), EditorError> {
        let targets = self.transform_targets(clips);
        if targets.is_empty() {
            return Ok(());
        }
        let all_on = targets.iter().all(|clip| {
            clip.transform
                .as_ref()
                .and_then(|t| t.zoom.as_ref())
                .is_some()
        });
        let ids: Vec<ClipId> = targets.iter().map(|clip| clip.id).collect();
        self.edit(LABEL_TOGGLE_ZOOM, |project| {
            for id in ids {
                let index = project
                    .clips
                    .iter()
                    .position(|c| c.id == id)
                    .ok_or(EditorError::Edit(EditError::ClipNotFound(id)))?;
                let length = project.clips[index].duration;
                let tf = project.clips[index].transform.get_or_insert_default();
                if all_on {
                    tf.zoom = None;
                } else if tf.zoom.is_none() {
                    if tf.scale <= 1.01 {
                        tf.scale = 2.0;
                    }
                    tf.zoom = Some(ZoomMove::starter(ZoomMode::ZoomIn, length));
                }
                drop_identity(&mut project.clips[index].transform);
            }
            Ok(())
        })
    }

    /// X's or Y's animation button (original `EditorModel.toggleAxisMove`):
    /// turns the animated move on for every transformable clip in `clips`
    /// (a centred clip is nudged a quarter of the way so the ramp shows;
    /// each move is fitted to its own length), or off when they all have
    /// one — one undo step. `axis` picks X or Y.
    pub fn toggle_axis_move(
        &mut self,
        clips: &[ClipId],
        axis: TransformAxis,
    ) -> Result<(), EditorError> {
        let targets = self.transform_targets(clips);
        if targets.is_empty() {
            return Ok(());
        }
        let all_on = targets.iter().all(|clip| {
            clip.transform
                .as_ref()
                .and_then(|t| match axis {
                    TransformAxis::X => t.x_move.as_ref(),
                    TransformAxis::Y => t.y_move.as_ref(),
                })
                .is_some()
        });
        let ids: Vec<ClipId> = targets.iter().map(|clip| clip.id).collect();
        self.edit(LABEL_TOGGLE_AXIS_MOVE, |project| {
            for id in ids {
                let index = project
                    .clips
                    .iter()
                    .position(|c| c.id == id)
                    .ok_or(EditorError::Edit(EditError::ClipNotFound(id)))?;
                let length = project.clips[index].duration;
                let tf = project.clips[index].transform.get_or_insert_default();
                let on = match axis {
                    TransformAxis::X => tf.x_move.is_some(),
                    TransformAxis::Y => tf.y_move.is_some(),
                };
                if all_on {
                    match axis {
                        TransformAxis::X => tf.x_move = None,
                        TransformAxis::Y => tf.y_move = None,
                    }
                } else if !on {
                    // A centred clip gets a modest starter offset so the
                    // ramp shows; a positioned clip moves from 0 to where
                    // it is.
                    let reach = tf.axis_reach();
                    let current = match axis {
                        TransformAxis::X => tf.x,
                        TransformAxis::Y => tf.y,
                    };
                    if current.abs() < 1e-4 && reach > 1e-4 {
                        let nudge = 0.25_f64.min(reach * 0.5);
                        let nudge = if tf.fills() { -nudge } else { nudge };
                        match axis {
                            TransformAxis::X => tf.x = nudge,
                            TransformAxis::Y => tf.y = nudge,
                        }
                    }
                    let starter = AxisMove::starter(ZoomMode::ZoomIn, 0.0, length);
                    match axis {
                        TransformAxis::X => tf.x_move = Some(starter),
                        TransformAxis::Y => tf.y_move = Some(starter),
                    }
                }
                drop_identity(&mut project.clips[index].transform);
            }
            Ok(())
        })
    }

    /// Sets a clip's opacity in percent (the Blend section's Opacity row).
    /// A clip without a blend gets one at Normal mode (a plain transparency
    /// until a mode is chosen); `percent` must be finite and 0…100. One
    /// undo step.
    pub fn set_opacity(&mut self, clip: ClipId, percent: f64) -> Result<(), EditorError> {
        let percent = finite(percent, "opacity")?;
        if !(0.0..=100.0).contains(&percent) {
            return Err(EditorError::Unsupported(format!(
                "opacity must be between 0 and 100 ({percent})"
            )));
        }
        let mut blend = self
            .project
            .clip(clip)
            .ok_or(EditorError::Edit(EditError::ClipNotFound(clip)))?
            .blend
            .clone()
            .unwrap_or(ClipBlend {
                on: true,
                mode: BlendMode::Normal,
                opacity: 100.0,
                other: Default::default(),
            });
        blend.opacity = (percent * 10.0).round() / 10.0;
        self.apply_blend(clip, Some(blend), LABEL_SET_OPACITY)
    }

    /// Sets or clears a clip's blend (original `ClipBlend`: on/off, mode
    /// and opacity); `None` removes the blend (fully opaque, Normal). The
    /// clip must be transformable and its opacity finite and 0…100
    /// (otherwise `Unsupported`, nothing changes). One undo step.
    pub fn set_blend(&mut self, clip: ClipId, blend: Option<ClipBlend>) -> Result<(), EditorError> {
        if let Some(b) = &blend
            && (!b.opacity.is_finite() || !(0.0..=100.0).contains(&b.opacity))
        {
            return Err(EditorError::Unsupported(format!(
                "opacity must be between 0 and 100 ({})",
                b.opacity
            )));
        }
        let label = if blend.is_some() {
            LABEL_SET_BLEND
        } else {
            LABEL_REMOVE_BLEND
        };
        self.apply_blend(clip, blend, label)
    }

    /// Writes a clip's blend as one undo step with `label` (the shared body
    /// of [`Editor::set_blend`], [`Editor::set_blend_mode`] and
    /// [`Editor::set_opacity`], after they validated their input).
    fn apply_blend(
        &mut self,
        clip: ClipId,
        blend: Option<ClipBlend>,
        label: &str,
    ) -> Result<(), EditorError> {
        self.ensure_transformable(clip)?;
        self.edit(label, |project| {
            let index = project
                .clips
                .iter()
                .position(|c| c.id == clip)
                .ok_or(EditorError::Edit(EditError::ClipNotFound(clip)))?;
            project.clips[index].blend = blend;
            Ok(())
        })
    }

    /// Sets a clip's blend mode, keeping its opacity and on/off (a clip
    /// without a blend gets one at 100 %). One undo step.
    pub fn set_blend_mode(&mut self, clip: ClipId, mode: BlendMode) -> Result<(), EditorError> {
        let Some(clip) = self.project.clip(clip) else {
            return Err(EditorError::Edit(EditError::ClipNotFound(clip)));
        };
        let mut blend = clip.blend.clone().unwrap_or_default();
        blend.mode = mode;
        self.set_blend(clip.id, Some(blend))
    }

    /// Cuts every clip in `clips` (and what is linked to it) at each of the
    /// `beats` (timeline seconds) strictly inside it — Cut to Beat. The
    /// beats come from the audio crate's detector, which the shell runs on
    /// a worker; a non-finite beat is refused before anything changes. Clips
    /// on locked tracks and clips playing through a speed ramp are passed
    /// over, as are beats within half a frame of an edge. One undo step for
    /// the whole command; returns how many pieces were made (0 records no
    /// step).
    pub fn cut_to_beats(&mut self, clips: &[ClipId], beats: &[f64]) -> Result<usize, EditorError> {
        for beat in beats {
            let _ = self.finite_time(*beat, "beat time")?;
        }
        // The clips, what is linked to them, less anything on a locked track.
        let group = crate::interaction::selectable_group(&self.timeline_snapshot(), clips);
        if group.is_empty() {
            return Ok(0);
        }
        let mut sorted = beats.to_vec();
        sorted.sort_by(f64::total_cmp);
        self.edit(LABEL_CUT_TO_BEAT, |project| {
            // The pieces still uncut at the right of each beat; the new
            // right-hand pieces join them for the next beat.
            let mut pieces: Vec<ClipId> = group.clone();
            let mut created = 0usize;
            for beat in sorted {
                let mut split_links: Vec<ClipId> = Vec::new();
                let mut fresh = Vec::new();
                let under: Vec<ClipId> = pieces
                    .iter()
                    .copied()
                    .filter(|id| {
                        project
                            .clip(*id)
                            .is_some_and(|clip| clip.start < beat && clip.end() > beat)
                    })
                    .collect();
                for id in under {
                    // A linked pair is cut once (Project::split takes the
                    // partner along); a ramped clip in the group is left alone.
                    let Some(clip) = project.clip(id) else {
                        continue;
                    };
                    let link = clip.link_id;
                    let in_group = |other: &editroom_project::Clip| {
                        other.id == id || link.is_some() && other.link_id == link
                    };
                    // A linked pair is cut once (Project::split takes the
                    // partner along), so a ramped or locked partner keeps
                    // the whole group whole.
                    let blocked = project.clips.iter().any(|other| {
                        in_group(other) && (other.is_ramped() || project.is_locked(other.track_id))
                    });
                    if blocked || link.is_some_and(|l| split_links.contains(&l)) {
                        continue;
                    }
                    if let Some(link) = link {
                        split_links.push(link);
                    }
                    fresh.extend(project.split(id, beat)?);
                }
                created += fresh.len();
                pieces.extend(fresh);
            }
            Ok(created)
        })
    }

    /// Whether Cut to Beat has something to cut: a selected clip that plays
    /// sound (an audio clip, or a video with its own sound) on an unlocked
    /// track and not through a speed ramp. The original has no such
    /// command; the Clip menu disables items without a target this way.
    pub fn can_cut_to_beats(&self, selection: &[ClipId]) -> bool {
        selection.iter().any(|id| {
            self.project.clip(*id).is_some_and(|clip| {
                clip_plays_sound(clip, &self.project.clips)
                    && !self.project.is_locked(clip.track_id)
            })
        })
    }

    /// A clip that takes a text style must be a text clip on an unlocked track.
    fn ensure_clip_kind(&self, clip: ClipId, kind: ClipKind) -> Result<(), EditorError> {
        let found = self
            .project
            .clip(clip)
            .ok_or(EditorError::Edit(EditError::ClipNotFound(clip)))?;
        if found.kind != kind {
            return Err(EditorError::Unsupported(format!(
                "{clip} is a {:?} clip; only text clips take a text style",
                found.kind
            )));
        }
        self.ensure_editable(clip)
    }

    /// A clip that takes a transform or blend must be transformable (video,
    /// image or solid) and on an unlocked track.
    fn ensure_transformable(&self, clip: ClipId) -> Result<(), EditorError> {
        let found = self
            .project
            .clip(clip)
            .ok_or(EditorError::Edit(EditError::ClipNotFound(clip)))?;
        if !found.is_transformable() {
            return Err(EditorError::Unsupported(
                if found.kind == ClipKind::Text {
                    "titles are placed with their text style, not a transform"
                } else {
                    "sound has no picture to transform"
                }
                .to_owned(),
            ));
        }
        self.ensure_editable(clip)
    }

    /// The clip's current transform, or the identity (the caller then
    /// changes one field of it).
    fn existing_transform(&self, clip: ClipId) -> Result<ClipTransform, EditorError> {
        self.ensure_transformable(clip)?;
        Ok(self
            .project
            .clip(clip)
            .and_then(|c| c.transform.clone())
            .unwrap_or_default())
    }

    /// The unlocked, transformable clips among `clips`.
    fn transform_targets(&self, clips: &[ClipId]) -> Vec<&editroom_project::Clip> {
        self.project
            .clips
            .iter()
            .filter(|clip| {
                clips.contains(&clip.id)
                    && clip.is_transformable()
                    && !self.project.is_locked(clip.track_id)
            })
            .collect()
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

    /// Takes captions off one clip and the linked sound clips that have
    /// them (original `EditorModel.removeCaptions(from: [b.clipID])`: the
    /// linked group's caption targets lose their captions; the caption track
    /// goes when no captioned clip is left). One undo step; returns how many
    /// clips actually lost captions (0 records no step).
    pub fn remove_captions_from_clip(&mut self, clip: ClipId) -> Result<usize, EditorError> {
        let targets: Vec<ClipId> = self
            .project
            .caption_targets(&[clip])
            .into_iter()
            .filter(|id| {
                self.project
                    .clip(*id)
                    .is_some_and(|c| c.captioned == Some(true))
            })
            .collect();
        if targets.is_empty() {
            return Ok(0);
        }
        let count = targets.len();
        self.edit_project(LABEL_REMOVE_CAPTIONS, |project| {
            project.remove_captions(&targets);
            Ok(())
        })?;
        Ok(count)
    }

    /// Removes the caption track, every clip's captions and every fix
    /// (original `EditorModel.removeCaptionTrack`). One undo step.
    pub fn remove_caption_track(&mut self) -> Result<(), EditorError> {
        self.edit_project(LABEL_CAPTIONS_TRACK, |project| {
            project.remove_caption_track();
            Ok(())
        })
    }

    /// Sets what a caption says (original `Project.setCaptionText` through
    /// `EditorModel.typeCaptionText`). Consecutive caption edits share one
    /// undo step (live session, keyed like the style edits) until
    /// [`Editor::end_live_edit`] or another edit; a session that returns the
    /// document to where it started records no step.
    pub fn set_caption_text(
        &mut self,
        block: &editroom_project::CaptionBlock,
        text: &str,
    ) -> Result<(), EditorError> {
        self.edit_live(LABEL_CAPTION_TEXT, CAPTION_LIVE_KEY, |project| {
            project.set_caption_text(block, text);
            Ok(())
        })
    }

    /// Replaces the caption track's whole style (the original inspector's
    /// `setCaptionStyle`; the caller sends the full style). Every number
    /// must be finite and inside the ranges the inspector's controls produce
    /// ([`validate_caption_style`]); an invalid style is refused with
    /// nothing changed. `Err` when the project has no caption track.
    /// Consecutive caption style/text changes share one undo step (live
    /// session) until [`Editor::end_live_edit`] or another edit; an
    /// identical style records nothing.
    pub fn set_caption_style(&mut self, style: CaptionStyle) -> Result<(), EditorError> {
        validate_caption_style(&style)?;
        self.edit_live(LABEL_CAPTION_STYLE, CAPTION_LIVE_KEY, |project| {
            let track = project.captions.as_mut().ok_or_else(|| {
                EditorError::Unsupported(
                    "there is no caption track to style (add captions first)".to_owned(),
                )
            })?;
            track.style = style;
            Ok(())
        })
    }

    /// Puts the caption look back as captions first had it (the original
    /// inspector Style › Reset: `plainStyle`, a default `CaptionStyle` that
    /// keeps the track's shadow, x and y — those have their own Reset
    /// controls). One undo step; no step when the style is already that
    /// plain style (or when there is no caption track, which is refused like
    /// [`Editor::set_caption_style`]). For a full reset to
    /// `CaptionStyle::default()` use [`Editor::set_caption_style`].
    pub fn reset_caption_style(&mut self) -> Result<(), EditorError> {
        self.edit(LABEL_CAPTION_RESET, |project| {
            let track = project.captions.as_mut().ok_or_else(|| {
                EditorError::Unsupported(
                    "there is no caption track to reset (add captions first)".to_owned(),
                )
            })?;
            let plain = {
                let current = &track.style;
                CaptionStyle {
                    shadow: current.shadow.clone(),
                    x: current.x,
                    y: current.y,
                    ..CaptionStyle::default()
                }
            };
            track.style = plain;
            Ok(())
        })
    }

    /// Shows or hides the caption track (original
    /// `EditorModel.setCaptionsHidden`). `Err` when there is no caption
    /// track. One undo step; an unchanged flag records no step.
    pub fn set_captions_hidden(&mut self, hidden: bool) -> Result<(), EditorError> {
        let label = if hidden {
            LABEL_CAPTIONS_HIDDEN
        } else {
            LABEL_CAPTIONS_SHOWN
        };
        self.edit(label, |project| {
            let track = project.captions.as_mut().ok_or_else(|| {
                EditorError::Unsupported("there is no caption track to hide".to_owned())
            })?;
            track.hidden = hidden;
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
        self.commit_live();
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
    pub(crate) fn changed_since(&mut self, before: Project, label: &str) -> bool {
        if self.project == before {
            return false;
        }
        self.history.push(&before, label);
        self.dirty = true;
        self.revision += 1;
        true
    }

    /// Pushes the open live edit's snapshot as one undo step when the
    /// document differs from it (original `EditorModel.commitLive`). A live
    /// session that returned to its starting value records nothing; the
    /// dirty flag was already put back by [`Editor::edit_live`].
    pub(crate) fn commit_live(&mut self) {
        let Some(live) = self.live.take() else {
            return;
        };
        if live.snapshot != self.project {
            self.history.push(&live.snapshot, live.label);
        }
    }

    /// Runs one live edit (original `EditorModel.live`): changes sharing
    /// `key` coalesce into one deferred undo step; the snapshot is taken
    /// before the session's first change and only pushed at commit when the
    /// document differs from it. Returning to the snapshot inside the
    /// session clears the dirty flag again instead of leaving an empty step.
    fn edit_live<T>(
        &mut self,
        label: &'static str,
        key: &str,
        action: impl FnOnce(&mut Project) -> Result<T, EditorError>,
    ) -> Result<T, EditorError> {
        // A live session for another target is committed first: one pending
        // snapshot at a time, as in the original.
        if self.live.as_ref().is_some_and(|live| live.key != key) {
            self.commit_live();
        }
        let before = self.project.clone();
        match action(&mut self.project) {
            Ok(value) => {
                if self.project != before {
                    if self.live.is_none() {
                        let dirty_before = self.dirty;
                        self.live = Some(LiveEdit {
                            snapshot: before,
                            label,
                            key: key.to_owned(),
                            dirty_before,
                        });
                    }
                    if let Some(live) = &self.live {
                        self.dirty = live.dirty_before || self.project != live.snapshot;
                    }
                    self.revision += 1;
                }
                Ok(value)
            }
            Err(error) => {
                self.project = before;
                Err(error)
            }
        }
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

/// The marker with this id, for the in-place updates (`rename_marker`,
/// `set_marker_tint`, `move_marker`).
fn marker_mut(project: &mut Project, id: MarkerId) -> Option<&mut Marker> {
    project.markers.as_mut()?.iter_mut().find(|m| m.id == id)
}

/// Validates a caption style: every number finite and inside the ranges
/// the original inspector's controls produce (size in
/// `CaptionStyle::SIZE_RANGE`, y/position 0.1..=0.95, x 0..=1, colours
/// 0..=1, tracking in `CaptionStyle::TRACKING_RANGE`, shadow like a title's),
/// and a font name without control characters.
fn validate_caption_style(style: &CaptionStyle) -> Result<(), EditorError> {
    let values = [
        ("caption size", style.size),
        ("caption y", style.y),
        ("caption textColor.r", style.text_color.r),
        ("caption textColor.g", style.text_color.g),
        ("caption textColor.b", style.text_color.b),
        ("caption textColor.a", style.text_color.a),
        ("caption highlightColor.r", style.highlight_color.r),
        ("caption highlightColor.g", style.highlight_color.g),
        ("caption highlightColor.b", style.highlight_color.b),
        ("caption highlightColor.a", style.highlight_color.a),
        ("caption outlineColor.r", style.outline_color.r),
        ("caption outlineColor.g", style.outline_color.g),
        ("caption outlineColor.b", style.outline_color.b),
        ("caption outlineColor.a", style.outline_color.a),
    ];
    for (name, value) in values {
        if !value.is_finite() {
            return Err(EditorError::Unsupported(format!(
                "{name} is not a number ({value})"
            )));
        }
    }
    if !(CaptionStyle::SIZE_RANGE.0..=CaptionStyle::SIZE_RANGE.1).contains(&style.size) {
        return Err(EditorError::Unsupported(format!(
            "caption size must be between {} and {} ({})",
            CaptionStyle::SIZE_RANGE.0,
            CaptionStyle::SIZE_RANGE.1,
            style.size
        )));
    }
    if !(0.1..=0.95).contains(&style.y) {
        return Err(EditorError::Unsupported(format!(
            "caption y must be between 0.1 and 0.95 ({})",
            style.y
        )));
    }
    for (name, value) in [
        ("caption textColor", style.text_color),
        ("caption highlightColor", style.highlight_color),
        ("caption outlineColor", style.outline_color),
    ] {
        for (channel, component) in [value.r, value.g, value.b, value.a].into_iter().enumerate() {
            if !(0.0..=1.0).contains(&component) {
                return Err(EditorError::Unsupported(format!(
                    "{name} component {channel} must be between 0 and 1 ({component})"
                )));
            }
        }
    }
    if let Some(tracking) = style.tracking
        && !(CaptionStyle::TRACKING_RANGE.0..=CaptionStyle::TRACKING_RANGE.1).contains(&tracking)
    {
        return Err(EditorError::Unsupported(format!(
            "caption tracking must be between {} and {} ({tracking})",
            CaptionStyle::TRACKING_RANGE.0,
            CaptionStyle::TRACKING_RANGE.1
        )));
    }
    if let Some(x) = style.x
        && !(0.0..=1.0).contains(&x)
    {
        return Err(EditorError::Unsupported(format!(
            "caption x must be between 0 and 1 ({x})"
        )));
    }
    if let Some(font) = &style.font_name
        && font.chars().any(char::is_control)
    {
        return Err(EditorError::Unsupported(
            "caption font name must not contain control characters".to_owned(),
        ));
    }
    if let Some(shadow) = &style.shadow {
        let numbers = [
            ("caption shadow opacity", shadow.opacity),
            ("caption shadow blur", shadow.blur),
            ("caption shadow distance", shadow.distance),
            ("caption shadow color.r", shadow.color.r),
            ("caption shadow color.g", shadow.color.g),
            ("caption shadow color.b", shadow.color.b),
            ("caption shadow color.a", shadow.color.a),
        ];
        for (name, value) in numbers {
            if !value.is_finite() {
                return Err(EditorError::Unsupported(format!(
                    "{name} is not a number ({value})"
                )));
            }
        }
        if !(0.0..=1.0).contains(&shadow.opacity) {
            return Err(EditorError::Unsupported(format!(
                "caption shadow opacity must be between 0 and 1 ({})",
                shadow.opacity
            )));
        }
        for (name, value) in [
            ("caption shadow blur", shadow.blur),
            ("caption shadow distance", shadow.distance),
        ] {
            if !(0.0..=400.0).contains(&value) {
                return Err(EditorError::Unsupported(format!(
                    "{name} must be between 0 and 400 ({value})"
                )));
            }
        }
        if let Some(angle) = shadow.angle
            && (!angle.is_finite() || angle.abs() > TRANSFORM_ROTATION_LIMIT)
        {
            return Err(EditorError::Unsupported(format!(
                "caption shadow angle must be within ±{TRANSFORM_ROTATION_LIMIT} degrees ({angle})"
            )));
        }
        for (name, component) in [
            ("r", shadow.color.r),
            ("g", shadow.color.g),
            ("b", shadow.color.b),
            ("a", shadow.color.a),
        ] {
            if !(0.0..=1.0).contains(&component) {
                return Err(EditorError::Unsupported(format!(
                    "caption shadow colour {name} must be between 0 and 1 ({component})"
                )));
            }
        }
    }
    Ok(())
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

/// Whether the clip or its linked partner plays sound (what Cut to Beat
/// analyses): an audio clip, or a clip linked to one.
fn clip_plays_sound(clip: &editroom_project::Clip, clips: &[editroom_project::Clip]) -> bool {
    !clip.is_ramped()
        && (clip.kind == ClipKind::Audio
            || clip.link_id.is_some_and(|link| {
                clips.iter().any(|other| {
                    other.link_id == Some(link)
                        && other.kind == ClipKind::Audio
                        && !other.is_ramped()
                })
            }))
}

/// Whether a transform carries a rotation (the `rotation` key the renderer
/// reads), which `ClipTransform::is_identity` does not look at.
fn has_rotation(transform: &ClipTransform) -> bool {
    transform
        .other
        .get("rotation")
        .and_then(|value| value.as_f64())
        .is_some_and(|degrees| degrees.abs() >= 1e-9)
}

/// An identity transform (no rotation either) is stored as `None`, as the
/// original does after a toggle removes the last animated move.
fn drop_identity(transform: &mut Option<ClipTransform>) {
    if transform
        .as_ref()
        .is_some_and(|tf| tf.is_identity() && !has_rotation(tf))
    {
        *transform = None;
    }
}

/// Which axis an animated position move travels (original
/// `EditorModel.TransformAxis`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransformAxis {
    /// The clip's horizontal offset (`xMove`).
    X,
    /// The clip's vertical offset (`yMove`).
    Y,
}

/// Point sizes a title may have (the original inspector's Size row runs
/// 12…600; a typed value outside is kept, so the editor accepts 1…4096).
pub const TEXT_SIZE_RANGE: (f64, f64) = (1.0, 4096.0);
/// A title's position as a fraction of the frame (0.5 is centred); a title
/// may sit up to one frame outside it.
pub const TEXT_POSITION_RANGE: (f64, f64) = (-1.0, 2.0);
/// Letter spacing as a percentage of the type size (the inspector's
/// Tracking row runs −50…100).
pub const TEXT_TRACKING_RANGE: (f64, f64) = (-500.0, 500.0);
/// How far a clip's centre may sit from the frame's centre, as a fraction of
/// the frame: the reach of a clip at the largest scale
/// (`ClipTransform::axis_reach` at scale 10 is 5.5 when the clip does not
/// fill the frame; 5 covers every scale's fill reach with room).
pub const TRANSFORM_OFFSET_LIMIT: f64 = 5.5;
/// Rotation in degrees a transform may carry either way (ten full turns).
pub const TRANSFORM_ROTATION_LIMIT: f64 = 3600.0;

/// Validates a text style's numbers: finite and in range (a NaN would make
/// the project unsaveable; the renderer would not know what to draw).
fn validate_text_style(style: &TextStyle) -> Result<(), EditorError> {
    let values = [
        ("text size", style.size),
        ("text x", style.x),
        ("text y", style.y),
        ("text color.r", style.color.r),
        ("text color.g", style.color.g),
        ("text color.b", style.color.b),
        ("text color.a", style.color.a),
    ];
    for (name, value) in values {
        if !value.is_finite() {
            return Err(EditorError::Unsupported(format!(
                "{name} is not a number ({value})"
            )));
        }
    }
    if !(TEXT_SIZE_RANGE.0..=TEXT_SIZE_RANGE.1).contains(&style.size) {
        return Err(EditorError::Unsupported(format!(
            "text size must be between {} and {} ({})",
            TEXT_SIZE_RANGE.0, TEXT_SIZE_RANGE.1, style.size
        )));
    }
    for (name, value) in [("text x", style.x), ("text y", style.y)] {
        if !(TEXT_POSITION_RANGE.0..=TEXT_POSITION_RANGE.1).contains(&value) {
            return Err(EditorError::Unsupported(format!(
                "{name} must be a fraction of the frame between {} and {} ({value})",
                TEXT_POSITION_RANGE.0, TEXT_POSITION_RANGE.1
            )));
        }
    }
    for (name, value) in [
        ("text color.r", style.color.r),
        ("text color.g", style.color.g),
        ("text color.b", style.color.b),
        ("text color.a", style.color.a),
    ] {
        if !(0.0..=1.0).contains(&value) {
            return Err(EditorError::Unsupported(format!(
                "{name} must be between 0 and 1 ({value})"
            )));
        }
    }
    if let Some(tracking) = style.tracking
        && !(TEXT_TRACKING_RANGE.0..=TEXT_TRACKING_RANGE.1).contains(&tracking)
    {
        return Err(EditorError::Unsupported(format!(
            "letter spacing must be between {} and {} ({tracking})",
            TEXT_TRACKING_RANGE.0, TEXT_TRACKING_RANGE.1
        )));
    }
    if let Some(outline) = &style.outline {
        let numbers = [
            ("outline width", outline.width),
            ("outline color.r", outline.color.r),
            ("outline color.g", outline.color.g),
            ("outline color.b", outline.color.b),
            ("outline color.a", outline.color.a),
        ];
        for (name, value) in numbers {
            if !value.is_finite() {
                return Err(EditorError::Unsupported(format!(
                    "{name} is not a number ({value})"
                )));
            }
        }
        if !(0.0..=200.0).contains(&outline.width) {
            return Err(EditorError::Unsupported(format!(
                "outline width must be between 0 and 200 ({})",
                outline.width
            )));
        }
        if let Some(bad) = [
            outline.color.r,
            outline.color.g,
            outline.color.b,
            outline.color.a,
        ]
        .into_iter()
        .find(|v| !(0.0..=1.0).contains(v))
        {
            return Err(EditorError::Unsupported(format!(
                "outline colour components must be between 0 and 1 ({bad})"
            )));
        }
    }
    if let Some(shadow) = &style.shadow {
        let numbers = [
            ("shadow opacity", shadow.opacity),
            ("shadow blur", shadow.blur),
            ("shadow distance", shadow.distance),
            ("shadow color.r", shadow.color.r),
            ("shadow color.g", shadow.color.g),
            ("shadow color.b", shadow.color.b),
            ("shadow color.a", shadow.color.a),
        ];
        for (name, value) in numbers {
            if !value.is_finite() {
                return Err(EditorError::Unsupported(format!(
                    "{name} is not a number ({value})"
                )));
            }
        }
        if !(0.0..=1.0).contains(&shadow.opacity) {
            return Err(EditorError::Unsupported(format!(
                "shadow opacity must be between 0 and 1 ({})",
                shadow.opacity
            )));
        }
        for (name, value) in [
            ("shadow blur", shadow.blur),
            ("shadow distance", shadow.distance),
        ] {
            if !(0.0..=400.0).contains(&value) {
                return Err(EditorError::Unsupported(format!(
                    "{name} must be between 0 and 400 ({value})"
                )));
            }
        }
        if let Some(angle) = shadow.angle
            && (!angle.is_finite() || angle.abs() > TRANSFORM_ROTATION_LIMIT)
        {
            return Err(EditorError::Unsupported(format!(
                "shadow angle must be within ±{TRANSFORM_ROTATION_LIMIT} degrees ({angle})"
            )));
        }
        if let Some(bad) = [
            shadow.color.r,
            shadow.color.g,
            shadow.color.b,
            shadow.color.a,
        ]
        .into_iter()
        .find(|v| !(0.0..=1.0).contains(v))
        {
            return Err(EditorError::Unsupported(format!(
                "shadow colour components must be between 0 and 1 ({bad})"
            )));
        }
    }
    Ok(())
}

/// Validates a transform: every number finite, scale in range, offsets
/// within the limit, rotation within ±[`TRANSFORM_ROTATION_LIMIT`] and the
/// animated moves' points finite.
fn validate_transform(transform: &ClipTransform) -> Result<(), EditorError> {
    let values = [
        ("scale", transform.scale),
        ("transform x", transform.x),
        ("transform y", transform.y),
    ];
    for (name, value) in values {
        if !value.is_finite() {
            return Err(EditorError::Unsupported(format!(
                "{name} is not a number ({value})"
            )));
        }
    }
    if !(ClipTransform::SCALE_RANGE.0..=ClipTransform::SCALE_RANGE.1).contains(&transform.scale) {
        return Err(EditorError::Unsupported(format!(
            "scale must be between {} and {} ({})",
            ClipTransform::SCALE_RANGE.0,
            ClipTransform::SCALE_RANGE.1,
            transform.scale
        )));
    }
    for (name, value) in [("transform x", transform.x), ("transform y", transform.y)] {
        if value.abs() > TRANSFORM_OFFSET_LIMIT {
            return Err(EditorError::Unsupported(format!(
                "{name} must be within ±{TRANSFORM_OFFSET_LIMIT} ({value})"
            )));
        }
    }
    if let Some(rotation) = transform
        .other
        .get("rotation")
        .and_then(|value| value.as_f64())
        && (!rotation.is_finite() || rotation.abs() > TRANSFORM_ROTATION_LIMIT)
    {
        return Err(EditorError::Unsupported(format!(
            "rotation must be within ±{TRANSFORM_ROTATION_LIMIT} degrees ({rotation})"
        )));
    }
    if let Some(opacity) = transform
        .other
        .get("opacity")
        .and_then(|value| value.as_f64())
        && (!opacity.is_finite() || !(0.0..=1.0).contains(&opacity))
    {
        return Err(EditorError::Unsupported(format!(
            "transform opacity must be between 0 and 1 ({opacity})"
        )));
    }
    if let Some(zoom) = &transform.zoom {
        for (name, value) in [
            ("zoom start scale", zoom.start_scale()),
            ("zoom p1", zoom.p1),
            ("zoom p2", zoom.p2),
            ("zoom p3", zoom.p3),
            ("zoom p4", zoom.p4),
        ] {
            if !value.is_finite() {
                return Err(EditorError::Unsupported(format!(
                    "{name} is not a number ({value})"
                )));
            }
        }
    }
    for (name, movement) in [("X move", &transform.x_move), ("Y move", &transform.y_move)] {
        if let Some(movement) = movement {
            for (point, value) in [
                ("from", movement.from),
                ("p1", movement.p1),
                ("p2", movement.p2),
                ("p3", movement.p3),
                ("p4", movement.p4),
            ] {
                if !value.is_finite() {
                    return Err(EditorError::Unsupported(format!(
                        "{name} {point} is not a number ({value})"
                    )));
                }
            }
        }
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

    fn caption_fixture() -> (Editor, AssetId, ClipId, editroom_project::CaptionBlock) {
        use editroom_project::captions::{CaptionLayout, CaptionTrack, TranscriptWord};
        let mut editor = Editor::empty();
        let a1 = editor.project.audio_tracks[0].id;
        let asset_id = AssetId::new_v4();
        editor.project.assets.push(MediaAsset {
            id: asset_id,
            path: "/m/voice.wav".into(),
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
        let clip_id = ClipId::new_v4();
        editor.project.clips.push(Clip {
            id: clip_id,
            track_id: a1,
            kind: ClipKind::Audio,
            asset_id: Some(asset_id),
            start: 0.0,
            duration: 4.0,
            captioned: Some(true),
            ..Clip::default()
        });
        editor.project.captions = Some(CaptionTrack::default());
        let words = vec![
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
            TranscriptWord {
                start: 1.6,
                end: 2.0,
                text: "again".into(),
            },
        ];
        let blocks = CaptionLayout::blocks(editor.project(), &|id| {
            if id == asset_id {
                Some(words.clone())
            } else {
                None
            }
        });
        assert!(blocks.len() >= 2, "pause splits runs: {blocks:?}");
        (editor, asset_id, clip_id, blocks[0].clone())
    }

    #[test]
    fn caption_style_visibility_reset_and_text_are_undo_steps() {
        use editroom_project::captions::CaptionLayout;
        use editroom_project::{Rgba, TextShadow};
        let (mut editor, asset_id, clip_id, first) = caption_fixture();
        assert_eq!(first.clip_id, clip_id);
        assert_eq!(first.text(), "hello world");
        assert!(first.id().starts_with(&clip_id.to_string().to_uppercase()));

        // Editing a caption's text is one undo step (after end_live_edit) and
        // a fix is stored; the layout reads it back.
        let before = editor.history().labels().count();
        editor
            .set_caption_text(&first, "hi there")
            .expect("edit text");
        assert_eq!(
            editor.history().labels().count(),
            before,
            "a live caption edit records no step until it ends"
        );
        editor.end_live_edit();
        assert_eq!(editor.history().labels().count(), before + 1);
        assert_eq!(editor.history().labels().last(), Some(LABEL_CAPTION_TEXT));
        let fixes = editor
            .project()
            .caption_fixes
            .as_ref()
            .and_then(|m| m.get(&asset_id))
            .expect("fixes stored");
        assert_eq!(fixes.len(), 2);
        let edited = CaptionLayout::blocks(editor.project(), &|id| {
            if id == asset_id {
                Some(vec![
                    editroom_project::captions::TranscriptWord {
                        start: 0.0,
                        end: 0.4,
                        text: "hello".into(),
                    },
                    editroom_project::captions::TranscriptWord {
                        start: 0.45,
                        end: 0.9,
                        text: "world".into(),
                    },
                    editroom_project::captions::TranscriptWord {
                        start: 1.6,
                        end: 2.0,
                        text: "again".into(),
                    },
                ])
            } else {
                None
            }
        });
        assert_eq!(edited[0].text(), "hi there");
        assert!(editor.undo());
        assert!(editor.project().caption_fixes.is_none());
        assert_eq!(editor.history().labels().count(), before);

        // Style edits: valid style is one step after end_live_edit; the same
        // style again records nothing; invalid values are refused without
        // touching the document.
        let style = CaptionStyle {
            size: 80.0,
            y: 0.6,
            text_color: Rgba {
                r: 1.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
            x: Some(0.3),
            shadow: Some(TextShadow {
                on: true,
                distance: 12.0,
                ..TextShadow::default()
            }),
            ..CaptionStyle::default()
        };
        editor.set_caption_style(style.clone()).expect("set style");
        editor.end_live_edit();
        assert_eq!(editor.history().labels().count(), before + 1);
        assert_eq!(editor.history().labels().last(), Some(LABEL_CAPTION_STYLE));
        assert_eq!(editor.project().captions.as_ref().unwrap().style, style);
        editor.set_caption_style(style.clone()).expect("same style");
        editor.end_live_edit();
        assert_eq!(
            editor.history().labels().count(),
            before + 1,
            "an identical style records no step"
        );
        let mut bad = style.clone();
        bad.size = f64::NAN;
        assert!(editor.set_caption_style(bad).is_err());
        let mut too_big = style.clone();
        too_big.size = 9999.0;
        assert!(editor.set_caption_style(too_big).is_err());
        let mut bad_colour = style.clone();
        bad_colour.outline_color.g = 1.5;
        assert!(editor.set_caption_style(bad_colour).is_err());
        assert_eq!(
            editor.project().captions.as_ref().unwrap().style,
            style,
            "rejected styles change nothing"
        );
        assert_eq!(editor.history().labels().count(), before + 1);

        // Reset is the original Style › Reset: the plain look comes back
        // while the shadow, x and y are kept; one undo step.
        editor.reset_caption_style().expect("reset");
        let reset = &editor.project().captions.as_ref().unwrap().style;
        assert_eq!(reset.size, 64.0);
        assert!(reset.highlight && reset.outline);
        assert_eq!(reset.text_color, Rgba::WHITE);
        assert_eq!(reset.align, None);
        assert_eq!(reset.shadow, style.shadow, "shadow kept by the style reset");
        assert_eq!(reset.x, style.x, "x kept by the style reset");
        assert_eq!(reset.y, style.y, "y kept by the style reset");
        assert_eq!(editor.history().labels().count(), before + 2);
        assert_eq!(editor.history().labels().last(), Some(LABEL_CAPTION_RESET));
        assert!(editor.undo());
        assert_eq!(editor.project().captions.as_ref().unwrap().style, style);

        // A full reset through set_caption_style(CaptionStyle::default()).
        editor
            .set_caption_style(CaptionStyle::default())
            .expect("full reset");
        editor.end_live_edit();
        assert_eq!(
            editor.project().captions.as_ref().unwrap().style,
            CaptionStyle::default()
        );
        assert!(editor.undo());
        assert_eq!(editor.project().captions.as_ref().unwrap().style, style);

        // Hiding and showing are one step each and round-trip on undo.
        editor.set_captions_hidden(true).expect("hide");
        assert!(editor.project().captions.as_ref().unwrap().hidden);
        assert_eq!(
            editor.history().labels().last(),
            Some(LABEL_CAPTIONS_HIDDEN)
        );
        assert!(editor.undo());
        assert!(!editor.project().captions.as_ref().unwrap().hidden);
        editor.set_captions_hidden(false).expect("unchanged");
        assert_eq!(
            editor.history().labels().count(),
            before + 1,
            "an unchanged flag records no step"
        );
    }

    #[test]
    fn remove_captions_from_clip_takes_the_clips_captions_off_in_one_step() {
        let (mut editor, _asset, clip, _block) = caption_fixture();
        let before = editor.history().labels().count();
        assert_eq!(editor.remove_captions_from_clip(clip).expect("remove"), 1);
        assert!(editor.project().captions.is_none());
        assert_eq!(editor.project().clip(clip).unwrap().captioned, None);
        assert_eq!(
            editor.history().labels().last(),
            Some(LABEL_REMOVE_CAPTIONS)
        );
        assert_eq!(editor.history().labels().count(), before + 1);
        assert!(editor.undo());
        assert!(editor.project().captions.is_some());
        assert_eq!(editor.project().clip(clip).unwrap().captioned, Some(true));
        // A clip that has no captions (or is not in the project) is a
        // no-op (no undo step, no track change).
        let other = ClipId::new_v4();
        assert_eq!(editor.remove_captions_from_clip(other).expect("no-op"), 0);
        let plain = ClipId::new_v4();
        let track = editor.project.audio_tracks[0].id;
        editor.project.clips.push(Clip {
            id: plain,
            track_id: track,
            kind: ClipKind::Audio,
            start: 5.0,
            duration: 1.0,
            ..Clip::default()
        });
        assert_eq!(editor.remove_captions_from_clip(plain).expect("no-op"), 0);
        assert_eq!(editor.history().labels().count(), before);
        assert_eq!(editor.project().clip(plain).unwrap().captioned, None);
    }

    #[test]
    fn caption_style_and_text_share_a_live_session_until_end_live_edit() {
        let (mut editor, _asset, _clip, block) = caption_fixture();
        let before = editor.history().labels().count();
        let first = editor.project().captions.as_ref().unwrap().style.clone();

        // Several style and text changes coalesce into one undo step.
        editor
            .set_caption_style(CaptionStyle {
                size: 80.0,
                ..first.clone()
            })
            .expect("size 80");
        editor
            .set_caption_style(CaptionStyle {
                size: 90.0,
                ..first.clone()
            })
            .expect("size 90");
        editor.set_caption_text(&block, "hi").expect("text hi");
        editor
            .set_caption_text(&block, "hi there")
            .expect("text hi there");
        assert_eq!(
            editor.history().labels().count(),
            before,
            "live caption edits are pending"
        );
        assert!(editor.can_undo(), "a pending live edit can be undone");
        editor.end_live_edit();
        assert_eq!(editor.history().labels().count(), before + 1);
        assert_eq!(editor.project().captions.as_ref().unwrap().style.size, 90.0);
        let fixed = editor
            .project()
            .caption_fixes
            .as_ref()
            .expect("text fix stored");
        assert!(
            fixed.values().any(|fixes| {
                let texts: Vec<&str> = fixes.iter().map(|f| f.text.as_str()).collect();
                texts == ["hi", "there"]
            }),
            "the text fix was stored: {fixed:?}"
        );
        // Undo takes the whole live session back in one step.
        assert!(editor.undo());
        assert_eq!(editor.project().captions.as_ref().unwrap().style, first);
        assert!(editor.project().caption_fixes.is_none());
        assert_eq!(editor.history().labels().count(), before);

        // Returning to the starting document inside the session records no
        // step (and leaves the clean flag as it was).
        let clean = !editor.is_dirty();
        editor
            .set_caption_style(CaptionStyle {
                size: 75.0,
                ..first.clone()
            })
            .expect("size 75");
        editor.set_caption_style(first.clone()).expect("back");
        editor.end_live_edit();
        assert_eq!(
            editor.history().labels().count(),
            before,
            "a live session back at its snapshot records no step"
        );
        assert_eq!(editor.is_dirty(), !clean);

        // Another (non-live) edit commits the open caption session first.
        editor
            .set_caption_style(CaptionStyle {
                size: 77.0,
                ..first.clone()
            })
            .expect("size 77");
        editor.add_marker(1.0, "m").expect("marker");
        assert_eq!(editor.history().labels().count(), before + 2);
        let labels: Vec<&str> = editor.history().labels().collect();
        assert_eq!(labels[labels.len() - 2], LABEL_CAPTION_STYLE);
        assert_eq!(labels[labels.len() - 1], LABEL_ADD_MARKER);
    }

    #[test]
    fn caption_edits_need_a_caption_track() {
        let mut editor = Editor::empty();
        let steps = editor.history().labels().count();
        assert!(
            editor
                .set_caption_style(editroom_project::CaptionStyle::default())
                .is_err()
        );
        assert!(editor.reset_caption_style().is_err());
        assert!(editor.set_captions_hidden(true).is_err());
        assert_eq!(editor.history().labels().count(), steps);
        assert!(editor.project().captions.is_none());
    }
}

#[cfg(test)]
mod style_tests {
    use super::*;
    use editroom_project::{
        BlendMode, Clip, ClipKind, MediaAsset, MediaKind, TextOutline, TextShadow,
    };

    fn asset() -> MediaAsset {
        MediaAsset {
            id: AssetId::new_v4(),
            path: "/media/clip.mp4".into(),
            relative_path: None,
            playable_path: None,
            name: "clip".into(),
            kind: MediaKind::Video,
            duration: 20.0,
            width: 1920,
            height: 1080,
            fps: 30.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        }
    }

    /// A video clip with its own linked sound on V1 / A1, 0…4 s.
    fn linked_pair(editor: &mut Editor) -> (ClipId, ClipId) {
        let asset = asset();
        let asset_id = asset.id;
        editor.project.assets.push(asset);
        let link = ClipId::new_v4();
        let video = Clip {
            id: ClipId::new_v4(),
            track_id: editor.project.video_tracks[0].id,
            kind: ClipKind::Video,
            asset_id: Some(asset_id),
            start: 0.0,
            duration: 4.0,
            link_id: Some(link),
            ..Clip::default()
        };
        let audio = Clip {
            id: ClipId::new_v4(),
            track_id: editor.project.audio_tracks[0].id,
            kind: ClipKind::Audio,
            asset_id: Some(asset_id),
            start: 0.0,
            duration: 4.0,
            link_id: Some(link),
            ..Clip::default()
        };
        let ids = (video.id, audio.id);
        editor.project.clips.push(video);
        editor.project.clips.push(audio);
        ids
    }

    fn steps(editor: &Editor) -> usize {
        editor.history().labels().count()
    }

    #[test]
    fn text_style_replaces_the_style_in_one_step_and_refuses_bad_numbers() {
        let mut editor = Editor::empty();
        let clip = editor.add_text(0.0).expect("text");
        let setup = steps(&editor);
        let before = editor.project().clip(clip).expect("clip").text.clone();
        let mut style = before.clone();
        style.string = "Hello".into();
        style.bold = false;
        style.size = 72.0;
        style.tracking = Some(5.0);
        style.outline = Some(TextOutline::default());
        editor.set_text_style(clip, style.clone()).expect("set");
        assert_eq!(editor.project().clip(clip).unwrap().text, style);
        assert_eq!(steps(&editor), setup + 1, "one undo step");
        assert_eq!(editor.history().labels().last(), Some(LABEL_SET_TEXT));
        assert!(editor.undo());
        assert_eq!(editor.project().clip(clip).unwrap().text, before);
        assert!(editor.redo());
        assert_eq!(editor.project().clip(clip).unwrap().text, style);

        // The same style again records no step.
        let revision = editor.revision();
        editor.set_text_style(clip, style.clone()).expect("same");
        assert_eq!(editor.revision(), revision);
        assert_eq!(steps(&editor), setup + 1);

        // Each bad number is refused before anything changes.
        for bad in [
            TextStyle {
                size: f64::NAN,
                ..style.clone()
            },
            TextStyle {
                size: 0.0,
                ..style.clone()
            },
            TextStyle {
                x: f64::INFINITY,
                ..style.clone()
            },
            TextStyle {
                color: editroom_project::Rgba {
                    a: 1.5,
                    ..editroom_project::Rgba::WHITE
                },
                ..style.clone()
            },
            TextStyle {
                tracking: Some(-900.0),
                ..style.clone()
            },
            TextStyle {
                outline: Some(TextOutline {
                    width: -1.0,
                    ..TextOutline::default()
                }),
                ..style.clone()
            },
            TextStyle {
                shadow: Some(TextShadow {
                    blur: f64::NAN,
                    ..TextShadow::default()
                }),
                ..style.clone()
            },
        ] {
            let error = editor
                .set_text_style(clip, bad.clone())
                .expect_err("refused");
            assert!(matches!(error, EditorError::Unsupported(_)), "{error}");
            assert_eq!(editor.project().clip(clip).unwrap().text, style);
        }
        assert_eq!(steps(&editor), setup + 1, "refused edits record nothing");

        // Only a text clip takes a text style; a locked track refuses too.
        let solid = editor.add_solid(6.0).expect("solid");
        let setup = steps(&editor);
        assert!(editor.set_text_string(solid, "x").is_err());
        assert_eq!(steps(&editor), setup, "a refused edit records nothing");
        let track = editor.project().clip(clip).unwrap().track_id;
        editor
            .set_track_switch(track, TrackSwitch::Locked, true)
            .expect("lock");
        assert!(matches!(
            editor.set_text_string(clip, "locked"),
            Err(EditorError::Edit(EditError::TrackLocked { .. }))
        ));
        editor
            .set_track_switch(track, TrackSwitch::Locked, false)
            .expect("unlock");
        editor.set_text_string(clip, "Hello again").expect("string");
        assert_eq!(
            editor.project().clip(clip).unwrap().text.string,
            "Hello again"
        );
        assert_eq!(
            steps(&editor),
            setup + 3,
            "lock, unlock and the string each one step"
        );
        editor.undo();
        assert_eq!(editor.project().clip(clip).unwrap().text.string, "Hello");
        // The look survived the string edit.
        assert!(!editor.project().clip(clip).unwrap().text.bold);
    }

    #[test]
    fn transform_opacity_and_blend_setters_edit_in_one_step_and_validate() {
        let mut editor = Editor::empty();
        let (video, audio) = linked_pair(&mut editor);
        let text = editor.add_text(0.0).expect("text");
        let setup = steps(&editor);

        editor.set_transform_scale(video, 1.5).expect("scale");
        let tf = editor
            .project()
            .clip(video)
            .unwrap()
            .transform
            .clone()
            .unwrap();
        assert!((tf.scale - 1.5).abs() < 1e-9);
        editor
            .set_transform_offset(video, 0.2, -0.1)
            .expect("offset");
        let tf = editor
            .project()
            .clip(video)
            .unwrap()
            .transform
            .clone()
            .unwrap();
        assert!((tf.x - 0.2).abs() < 1e-9 && (tf.y + 0.1).abs() < 1e-9);
        // A clip filling the frame keeps its centre inside it.
        editor
            .set_transform_offset(video, 9.0, 9.0)
            .expect("clamped");
        let tf = editor
            .project()
            .clip(video)
            .unwrap()
            .transform
            .clone()
            .unwrap();
        assert!((tf.x - 0.25).abs() < 1e-9 && (tf.y - 0.25).abs() < 1e-9);
        editor
            .set_transform_rotation(video, 15.0)
            .expect("rotation");
        let tf = editor
            .project()
            .clip(video)
            .unwrap()
            .transform
            .clone()
            .unwrap();
        assert_eq!(
            tf.other.get("rotation").and_then(|v| v.as_f64()),
            Some(15.0)
        );
        editor.set_opacity(video, 50.0).expect("opacity");
        let blend = editor.project().clip(video).unwrap().blend.clone().unwrap();
        assert_eq!(blend.mode, BlendMode::Normal);
        assert!((blend.opacity - 50.0).abs() < 1e-9 && blend.on);
        editor
            .set_blend_mode(video, BlendMode::Screen)
            .expect("mode");
        let blend = editor.project().clip(video).unwrap().blend.clone().unwrap();
        assert_eq!(blend.mode, BlendMode::Screen);
        assert!((blend.opacity - 50.0).abs() < 1e-9, "the opacity is kept");
        let labels: Vec<&str> = editor.history().labels().skip(setup).collect();
        assert_eq!(
            labels,
            [
                LABEL_SET_TRANSFORM,
                LABEL_SET_TRANSFORM,
                LABEL_SET_TRANSFORM,
                LABEL_SET_TRANSFORM,
                LABEL_SET_OPACITY,
                LABEL_SET_BLEND,
            ]
        );
        editor.set_blend(video, None).expect("remove");
        assert!(editor.project().clip(video).unwrap().blend.is_none());
        for _ in 0..7 {
            assert!(editor.undo(), "each edit undoes on its own");
        }
        assert_eq!(steps(&editor), setup, "only the setup steps remain");
        assert!(editor.project().clip(video).unwrap().transform.is_none());

        // Bad numbers are refused without changing the document.
        let revision = editor.revision();
        for error in [
            editor.set_transform_scale(video, 0.0).unwrap_err(),
            editor.set_transform_scale(video, f64::NAN).unwrap_err(),
            editor
                .set_transform_rotation(video, f64::INFINITY)
                .unwrap_err(),
            editor.set_transform_rotation(video, 10_000.0).unwrap_err(),
            editor.set_opacity(video, 101.0).unwrap_err(),
            editor.set_transform_offset(video, 99.0, 0.0).unwrap_err(),
        ] {
            assert!(matches!(error, EditorError::Unsupported(_)), "{error}");
        }
        assert_eq!(editor.revision(), revision);
        // A title takes no transform; sound takes neither.
        assert!(editor.set_transform_scale(text, 2.0).is_err());
        assert!(editor.set_opacity(audio, 50.0).is_err());
        assert!(editor.set_text_string(video, "no").is_err());
        // An identity transform is stored as none, labelled Reset.
        editor.set_transform_scale(video, 1.25).expect("scale");
        assert!(editor.project().clip(video).unwrap().transform.is_some());
        editor.set_transform(video, None).expect("reset");
        assert!(editor.project().clip(video).unwrap().transform.is_none());
        assert_eq!(
            editor.history().labels().last(),
            Some(LABEL_RESET_TRANSFORM)
        );
        // A rotation alone keeps the transform.
        editor
            .set_transform_rotation(video, 90.0)
            .expect("rotation");
        let tf = editor
            .project()
            .clip(video)
            .unwrap()
            .transform
            .clone()
            .unwrap();
        assert!(tf.is_identity());
        editor
            .set_transform_rotation(video, 0.0)
            .expect("rotation back");
        assert!(editor.project().clip(video).unwrap().transform.is_none());
    }

    #[test]
    fn zoom_and_axis_move_toggle_like_the_original() {
        let mut editor = Editor::empty();
        let (video, _) = linked_pair(&mut editor);
        let setup = steps(&editor);
        // On: a clip at 100 % zooms to 200 %, with the starter fitted to it.
        editor.toggle_zoom(&[video]).expect("zoom on");
        let tf = editor
            .project()
            .clip(video)
            .unwrap()
            .transform
            .clone()
            .unwrap();
        assert!((tf.scale - 2.0).abs() < 1e-9);
        let zoom = tf.zoom.clone().expect("zoom move");
        assert_eq!(zoom.mode, ZoomMode::ZoomIn);
        assert_eq!(zoom.p4, 4.0);
        // Off again: the move goes, the scale stays (as the original's).
        editor.toggle_zoom(&[video]).expect("zoom off");
        let tf = editor
            .project()
            .clip(video)
            .unwrap()
            .transform
            .clone()
            .unwrap();
        assert!(tf.zoom.is_none());
        assert!((tf.scale - 2.0).abs() < 1e-9);
        // X's animation: a centred clip filling the frame is nudged the
        // other way (−0.25) so the ramp shows.
        editor
            .toggle_axis_move(&[video], TransformAxis::X)
            .expect("x on");
        let tf = editor
            .project()
            .clip(video)
            .unwrap()
            .transform
            .clone()
            .unwrap();
        assert!((tf.x + 0.25).abs() < 1e-9, "x {}", tf.x);
        assert!(tf.x_move.is_some() && tf.y_move.is_none());
        editor
            .toggle_axis_move(&[video], TransformAxis::Y)
            .expect("y on");
        let tf = editor
            .project()
            .clip(video)
            .unwrap()
            .transform
            .clone()
            .unwrap();
        assert!((tf.y + 0.25).abs() < 1e-9, "y {}", tf.y);
        // Off: both moves go and, with the offsets still set, the transform stays.
        editor
            .toggle_axis_move(&[video], TransformAxis::X)
            .expect("x off");
        editor
            .toggle_axis_move(&[video], TransformAxis::Y)
            .expect("y off");
        let tf = editor
            .project()
            .clip(video)
            .unwrap()
            .transform
            .clone()
            .unwrap();
        assert!(tf.x_move.is_none() && tf.y_move.is_none());
        assert_eq!(steps(&editor), setup + 6);
        // An identity transform after a toggle is stored as none.
        let solid = editor.add_solid(0.0).expect("solid");
        editor
            .toggle_axis_move(&[solid], TransformAxis::X)
            .expect("on");
        let tf = editor
            .project()
            .clip(solid)
            .unwrap()
            .transform
            .clone()
            .unwrap();
        assert!(
            (tf.x - 0.25).abs() < 1e-9,
            "a clip not filling the frame nudges right"
        );
        editor
            .toggle_axis_move(&[solid], TransformAxis::X)
            .expect("off");
        // The nudge stays (the original keeps the offset); centring the clip
        // again leaves an identity transform, stored as none.
        let tf = editor
            .project()
            .clip(solid)
            .unwrap()
            .transform
            .clone()
            .unwrap();
        assert!(tf.x_move.is_none() && (tf.x - 0.25).abs() < 1e-9);
        editor
            .set_transform_offset(solid, 0.0, 0.0)
            .expect("centre");
        assert!(editor.project().clip(solid).unwrap().transform.is_none());
        // Nothing transformable (a title) records no step.
        let text = editor.add_text(0.0).expect("text");
        let count = steps(&editor);
        editor.toggle_zoom(&[text]).expect("no-op");
        assert_eq!(steps(&editor), count);
    }

    #[test]
    fn cut_to_beats_splits_at_each_beat_inside_in_one_step() {
        let mut editor = Editor::empty();
        let (video, audio) = linked_pair(&mut editor);
        assert!(editor.can_cut_to_beats(&[audio]));
        assert!(
            editor.can_cut_to_beats(&[video]),
            "the video's own sound counts"
        );
        assert!(!editor.can_cut_to_beats(&[]));
        let solid = editor.add_solid(6.0).expect("solid");
        assert!(
            !editor.can_cut_to_beats(&[solid]),
            "a silent clip has no beat"
        );
        let revision = editor.revision();
        let setup = steps(&editor);
        // Beats outside the clip (and a duplicate) cut nothing and record nothing.
        assert_eq!(editor.cut_to_beats(&[audio], &[5.0, -1.0, 4.0]).unwrap(), 0);
        assert_eq!(editor.revision(), revision);
        // A NaN beat is refused before anything changes.
        assert!(editor.cut_to_beats(&[audio], &[f64::NAN]).is_err());
        assert_eq!(editor.revision(), revision);

        // Three beats inside: the audio clip (selected) and its linked video
        // are both cut, once per beat.
        let count = editor
            .cut_to_beats(&[audio], &[1.5, 0.5, 1.0])
            .expect("cut");
        assert_eq!(count, 6, "two clips cut at three beats");
        let clips: Vec<&Clip> = editor
            .project()
            .clips
            .iter()
            .filter(|c| c.kind == ClipKind::Audio)
            .collect();
        assert_eq!(clips.len(), 4);
        let starts: Vec<f64> = {
            let mut v = clips.iter().map(|c| c.start).collect::<Vec<_>>();
            v.sort_by(f64::total_cmp);
            v
        };
        assert_eq!(starts, [0.0, 0.5, 1.0, 1.5]);
        let second = clips
            .iter()
            .find(|c| (c.start - 0.5).abs() < 1e-9)
            .expect("piece at 0.5");
        assert!((second.source_start - 0.5).abs() < 1e-9);
        assert_eq!(
            steps(&editor),
            setup + 1,
            "one undo step for the whole command"
        );
        assert_eq!(editor.history().labels().last(), Some(LABEL_CUT_TO_BEAT));
        assert!(editor.undo());
        assert_eq!(editor.project().clips.len(), 3, "video + audio + solid");
        assert!(editor.redo());
        assert_eq!(editor.project().clips.len(), 9);

        // A locked track keeps its clips whole.
        editor.undo();
        let track = editor.project().clip(audio).unwrap().track_id;
        editor
            .set_track_switch(track, TrackSwitch::Locked, true)
            .expect("lock");
        assert!(!editor.can_cut_to_beats(&[audio]));
        assert_eq!(editor.cut_to_beats(&[audio], &[1.0]).unwrap(), 0);
    }
    #[test]
    fn live_marker_edits_commit_only_real_changes_and_revert_dirty() {
        let mut project = Project::new(1920, 1080, 30.0);
        let marker = project.add_marker(2.0, "Cue").expect("marker");
        let mut editor = Editor::with_project(project);
        assert!(!editor.is_dirty());
        let steps = editor.history().labels().count();
        let name = |editor: &Editor| editor.project().markers()[0].name.clone();
        let time = |editor: &Editor| editor.project().markers()[0].time;

        // Rename away and back inside one session: no step, not dirty.
        editor.rename_marker(marker.id, "Temp");
        assert!(editor.is_dirty(), "a live change shows as unsaved");
        assert!(editor.can_undo(), "the pending live change is undoable");
        editor.rename_marker(marker.id, "Cue");
        assert!(!editor.is_dirty(), "back at the starting name: clean again");
        assert!(!editor.can_undo(), "nothing to undo");
        editor.end_live_edit();
        assert_eq!(editor.history().labels().count(), steps);
        assert!(!editor.is_dirty());
        assert_eq!(name(&editor), "Cue");

        // Drag out past the threshold and back to the starting frame.
        editor.move_marker(marker.id, 4.0).expect("move");
        assert!(editor.is_dirty());
        assert!(editor.can_undo());
        editor.move_marker(marker.id, 2.0).expect("back");
        assert!(!editor.is_dirty(), "back at the starting frame: clean");
        assert!(!editor.can_undo(), "nothing to undo after a clean drag");
        editor.end_live_edit();
        assert_eq!(editor.history().labels().count(), steps);
        assert_eq!(time(&editor), 2.0);

        // A real live change commits one step; undo then goes back one step.
        editor.move_marker(marker.id, 3.0).expect("move");
        editor.move_marker(marker.id, 3.5).expect("move");
        editor.end_live_edit();
        assert_eq!(editor.history().labels().count(), steps + 1);
        assert_eq!(editor.history().labels().last(), Some("Move Marker"));
        assert!(editor.is_dirty());
        assert!(editor.undo());
        assert_eq!(time(&editor), 2.0);
        assert!(editor.redo());
        assert_eq!(time(&editor), 3.5);
        editor.end_live_edit();

        // A live session returned to its start leaves the previous real edit
        // as the first undo target (no empty step).
        editor.rename_marker(marker.id, "One");
        editor.end_live_edit();
        let after_one = editor.history().labels().count();
        editor.rename_marker(marker.id, "Two");
        editor.rename_marker(marker.id, "One");
        editor.end_live_edit();
        assert_eq!(editor.history().labels().count(), after_one);
        assert!(editor.undo());
        assert_eq!(name(&editor), "Cue", "undo undoes the real rename");
        assert!(editor.redo());
        assert_eq!(name(&editor), "One");

        // A previous unsaved edit keeps the document dirty even when a later
        // live session returns to its start.
        assert!(editor.is_dirty());
        editor.move_marker(marker.id, 5.0).expect("move");
        editor.move_marker(marker.id, 3.5).expect("back");
        assert!(editor.is_dirty(), "the earlier rename is still unsaved");
        editor.end_live_edit();
        assert_eq!(editor.history().labels().count(), after_one);

        // A non-live edit commits a pending live session first.
        editor.rename_marker(marker.id, "Final");
        editor.set_marker_tint(marker.id, MarkerTint::Green);
        assert_eq!(editor.history().labels().count(), after_one + 2);
        assert_eq!(editor.history().labels().last(), Some("Set Marker Tint"));
        assert!(editor.undo());
        assert_eq!(editor.project().markers()[0].tint, MarkerTint::Yellow);
        assert_eq!(name(&editor), "Final");
        assert!(editor.undo());
        assert_eq!(name(&editor), "One");

        // A drag out and back over a real move leaves the real move as the
        // next undo target (no empty step in between).
        editor.move_marker(marker.id, 4.0).expect("move");
        editor.end_live_edit();
        let after_real_move = editor.history().labels().count();
        editor.move_marker(marker.id, 5.0).expect("out");
        editor.move_marker(marker.id, 4.0).expect("back");
        editor.end_live_edit();
        assert_eq!(editor.history().labels().count(), after_real_move);
        assert!(editor.undo());
        assert_eq!(time(&editor), 3.5, "undo undoes the real move");
    }

    #[test]
    fn discarding_a_live_edit_rolls_back_without_an_undo_step() {
        let mut project = Project::new(1920, 1080, 30.0);
        let marker = project.add_marker(2.0, "Cue").expect("marker");
        let mut editor = Editor::with_project(project);
        let time = |editor: &Editor| editor.project().markers()[0].time;
        let name = |editor: &Editor| editor.project().markers()[0].name.clone();
        let steps = editor.history().labels().count();

        // A marker drag caught mid-way: the live move is visible, then
        // discardLive puts the marker back, leaves the document clean and
        // records no undo step; the revision still moves so caches rebuild.
        editor.move_marker(marker.id, 4.0).expect("live move");
        assert_eq!(time(&editor), 4.0);
        assert!(editor.is_dirty());
        assert!(editor.can_undo());
        let revision = editor.revision();
        editor.discard_live_edit();
        assert_eq!(time(&editor), 2.0, "the drag is rolled back");
        assert!(!editor.is_dirty(), "the document is clean again");
        assert!(!editor.can_undo(), "no undo step was recorded");
        assert_eq!(editor.history().labels().count(), steps);
        assert!(editor.revision() > revision, "caches see the rollback");

        // A live rename is discarded the same way.
        editor.rename_marker(marker.id, "Typed");
        assert_eq!(name(&editor), "Typed");
        editor.discard_live_edit();
        assert_eq!(name(&editor), "Cue");
        assert!(!editor.is_dirty());
        assert_eq!(editor.history().labels().count(), steps);

        // A no-op discard (nothing live) leaves everything alone; after a
        // commit, discard cannot undo the committed step.
        editor.discard_live_edit();
        assert_eq!(name(&editor), "Cue");
        assert!(!editor.is_dirty());
        editor.rename_marker(marker.id, "Kept");
        editor.end_live_edit();
        assert_eq!(editor.history().labels().count(), steps + 1);
        editor.discard_live_edit();
        assert_eq!(name(&editor), "Kept", "a committed change stays");
        assert!(editor.is_dirty());
    }
    #[test]
    fn saving_settles_the_open_live_session_before_clearing_dirty() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "editroom-editor-live-save-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("live.room");

        // Live rename Intro → save commits the live step; later returning to
        // the pre-live value Cue differs from the saved Intro, so it is dirty.
        let mut project = Project::new(1920, 1080, 30.0);
        let marker = project.add_marker(2.0, "Cue").expect("marker");
        let mut editor = Editor::with_project(project);
        editor.rename_marker(marker.id, "Intro");
        assert!(editor.is_dirty());
        editor.save(&path).expect("save");
        assert!(!editor.is_dirty());
        assert_eq!(
            editor.history().labels().last(),
            Some("Rename Marker"),
            "saving settles the open live session"
        );
        assert_eq!(editor.project().markers()[0].name, "Intro");
        let saved = Project::load(&path).expect("load");
        assert_eq!(saved.markers()[0].name, "Intro");
        editor.rename_marker(marker.id, "Cue");
        assert!(editor.is_dirty(), "Cue differs from the saved Intro");
        editor.end_live_edit();
        assert!(editor.undo());
        assert_eq!(editor.project().markers()[0].name, "Intro");

        // After a save that settled the live session, Introx → Intro is back
        // at the saved value: not dirty and no step.
        let mut project2 = Project::new(1920, 1080, 30.0);
        let marker2 = project2.add_marker(2.0, "Cue").expect("marker");
        let mut editor2 = Editor::with_project(project2);
        editor2.rename_marker(marker2.id, "Intro");
        editor2.save(&path).expect("save");
        let steps = editor2.history().labels().count();
        editor2.rename_marker(marker2.id, "Introx");
        assert!(editor2.is_dirty(), "Introx differs from the saved Intro");
        editor2.rename_marker(marker2.id, "Intro");
        assert!(!editor2.is_dirty(), "back at the saved value: clean");
        editor2.end_live_edit();
        assert_eq!(editor2.history().labels().count(), steps, "no step");

        // An edit while the write is in flight (revision moved) is not
        // settled or cleared: the live session and dirty flag stay.
        let mut project3 = Project::new(1920, 1080, 30.0);
        let marker3 = project3.add_marker(2.0, "Cue").expect("marker");
        let mut editor3 = Editor::with_project(project3);
        editor3.rename_marker(marker3.id, "Intro");
        let prepared = editor3.prepare_save(&path).expect("prepare");
        let prepared = prepared.write().expect("write");
        editor3.rename_marker(marker3.id, "Later");
        let steps = editor3.history().labels().count();
        editor3.finish_save(prepared);
        assert!(
            editor3.is_dirty(),
            "a concurrent edit keeps the document dirty"
        );
        assert_eq!(editor3.project().markers()[0].name, "Later");
        assert_eq!(editor3.history().labels().count(), steps, "not settled");
        editor3.end_live_edit();
        assert_eq!(editor3.history().labels().count(), steps + 1);
        assert!(editor3.undo());
        assert_eq!(editor3.project().markers()[0].name, "Cue");

        let _ = std::fs::remove_dir_all(&dir);
    }
}

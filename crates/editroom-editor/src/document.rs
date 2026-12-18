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

use std::path::{Path, PathBuf};
use std::time::Instant;

use editroom_project::{
    AssetId, ClipId, EditError, History, Marker, MediaAsset, Project, TrackId, TrackKind,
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
const LABEL_GAIN: &str = "Set Gain";
const LABEL_RELINK: &str = "Relink";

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

    /// Slides the clips and what's linked to them in time by `delta`
    /// seconds (a drag on the timeline). Not available yet: the project
    /// crate has no move — a move has to resolve what the clips land on
    /// (original `Project.resolveOverlaps(keeping:)`) — so this reports
    /// [`EditorError::Unimplemented`] until it does.
    pub fn move_clips(&mut self, clips: &[ClipId], delta: f64) -> Result<(), EditorError> {
        let _ = (clips, self.finite_time(delta, "move distance")?);
        Err(EditorError::Unimplemented(
            "Editor::move_clips: the project crate has no move operation yet",
        ))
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
    /// it is cleared — or clears it with `None` (original `setInPoint`).
    pub fn set_in_point(&mut self, t: Option<f64>) {
        let Some(t) = t.filter(|t| self.valid_time(*t)) else {
            let _ = self.edit(LABEL_CLEAR_IN, |project| {
                project.set_in_point(None);
                Ok(())
            });
            return;
        };
        let _ = self.edit(LABEL_SET_IN, |project| {
            let t = project.snap_frame(t);
            project.set_in_point(Some(t));
            if project.out_point.is_some_and(|out| out <= t) {
                project.set_out_point(None);
            }
            Ok(())
        });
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

    /// Sets the out point to the nearest frame — an in point at or after it
    /// is cleared — or clears it with `None` (original `setOutPoint`).
    pub fn set_out_point(&mut self, t: Option<f64>) {
        let Some(t) = t.filter(|t| self.valid_time(*t)) else {
            let _ = self.edit(LABEL_CLEAR_OUT, |project| {
                project.set_out_point(None);
                Ok(())
            });
            return;
        };
        let _ = self.edit(LABEL_SET_OUT, |project| {
            let t = project.snap_frame(t);
            project.set_out_point(Some(t));
            if project.in_point.is_some_and(|inn| inn >= t) {
                project.set_in_point(None);
            }
            Ok(())
        });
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

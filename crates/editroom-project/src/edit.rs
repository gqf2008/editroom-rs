//! Editing operations on the project document: adding media, splitting,
//! trimming, deleting, markers, in/out points and track switches.
//!
//! Semantics follow the original editor (`Model/EditorModel.swift`) and the
//! operations it calls on `Project` (`Model/Project.swift:851–975`):
//!
//! - `append_asset` builds the clips a library item produces
//!   (`EditorModel.makeClips(_:at:videoTrack:audioTrack:)`,
//!   `EditorModel.swift:2126`): a video asset with sound becomes a video
//!   clip and an audio clip of the same length at the same time, sharing a
//!   new `linkID`.
//! - `split` expands to the clip's linked partner first
//!   (`EditorModel.split(clip:at:)`, `EditorModel.swift:2316`), then splits
//!   each target like `Project.split(ids:at:)` (`Project.swift:914`): the
//!   right piece gets a new id and a zeroed fade-in, the left piece a zeroed
//!   fade-out, and all right pieces of one link share one new `linkID`.
//! - `split_at_playhead` splits every unlocked clip under the playhead, or
//!   just the selected ones and their links (`EditorModel.splitAtPlayhead`,
//!   `EditorModel.swift:2162`).
//! - `delete`/`ripple_delete` first expand the selection to linked clips and
//!   drop clips on locked tracks (`EditorModel.deleteSelection`,
//!   `EditorModel.swift:2110`), then remove
//!   (`Project.remove(ids:ripple:)`, `Project.swift:939`): ripple moves
//!   everything later on the same track left by the removed length.
//!
//! Trimming keeps the original's mechanics (`Clip.trimHead/trimTail`,
//! `Project.swift:236–262`) and the full limits the editor applies
//! (`Project.trimLimits`, `Project.swift:778–796`), turned into errors
//! instead of the UI clamping the drag. A group of clips (a linked video and
//! its sound, or a multi-clip trim) trims by one shared delta and either all
//! move or none does.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::json;
use uuid::Uuid;

use crate::error::EditError;
use crate::model::{Clip, ClipKind, MIN_CLIP, Marker, MediaAsset, MediaKind, TrackKind};
use crate::{AssetId, ClipId, Project, TrackId};

/// Half a frame, the original's split window and marker tolerance.
fn half_frame(fps: f64) -> f64 {
    0.5 / fps
}

impl Project {
    // MARK: Linked clips and locked tracks

    /// Expands clip ids to include everything linked to them
    /// (original `Project.linked`).
    pub(crate) fn linked(&self, ids: &[ClipId]) -> Vec<ClipId> {
        let wanted: HashSet<ClipId> = ids.iter().copied().collect();
        let links: HashSet<Uuid> = self
            .clips
            .iter()
            .filter(|clip| wanted.contains(&clip.id))
            .filter_map(|clip| clip.link_id)
            .collect();
        if links.is_empty() {
            return ids.to_vec();
        }
        self.clips
            .iter()
            .filter(|clip| {
                wanted.contains(&clip.id) || clip.link_id.is_some_and(|l| links.contains(&l))
            })
            .map(|clip| clip.id)
            .collect()
    }

    /// Drops clips on locked tracks (original `Project.unlocked`).
    pub(crate) fn unlocked(&self, ids: &[ClipId]) -> Vec<ClipId> {
        let wanted: HashSet<ClipId> = ids.iter().copied().collect();
        let locked: HashSet<TrackId> = self
            .video_tracks
            .iter()
            .chain(&self.audio_tracks)
            .filter(|track| track.locked)
            .map(|track| track.id)
            .collect();
        if locked.is_empty() {
            return ids.to_vec();
        }
        self.clips
            .iter()
            .filter(|clip| wanted.contains(&clip.id) && !locked.contains(&clip.track_id))
            .map(|clip| clip.id)
            .collect()
    }

    /// Errors unless the track exists, is of `kind`, and is unlocked.
    fn ensure_track(&self, track_id: TrackId, kind: TrackKind) -> Result<(), EditError> {
        match self.track(track_id) {
            None => Err(EditError::TrackNotFound(track_id)),
            Some(track) if track.kind != kind => Err(EditError::WrongTrackKind {
                track_id,
                expected: kind,
            }),
            Some(track) if track.locked => Err(EditError::TrackLocked { track_id }),
            Some(_) => Ok(()),
        }
    }

    fn index_of(&self, clip_id: ClipId) -> Option<usize> {
        self.clips.iter().position(|clip| clip.id == clip_id)
    }

    /// The clip length a library item produces (original
    /// `EditorModel.payloadDuration`): media length snapped down to a whole
    /// frame, at least one frame; stills play 5 seconds.
    fn payload_duration(&self, asset: &MediaAsset) -> f64 {
        if asset.kind == MediaKind::Image {
            return 5.0;
        }
        f64::max(
            1.0 / self.fps,
            (asset.duration * self.fps + 1e-6).floor() / self.fps,
        )
    }

    // MARK: Adding clips

    /// Appends a library item after the last clip on its track: a video
    /// asset with sound also gets an audio clip at the same time on the
    /// given audio track, sharing a new `link_id`; an audio-only asset goes
    /// to the audio track; a still goes to the video track for 5 seconds.
    /// Returns the ids of the clips created.
    pub fn append_asset(
        &mut self,
        asset_id: AssetId,
        video_track_id: TrackId,
        audio_track_id: TrackId,
    ) -> Result<Vec<ClipId>, EditError> {
        let asset = self
            .asset(asset_id)
            .cloned()
            .ok_or(EditError::AssetNotFound(asset_id))?;
        let duration = self.payload_duration(&asset);

        let (kind, track_id, link) = match asset.kind {
            MediaKind::Audio => {
                self.ensure_track(audio_track_id, TrackKind::Audio)?;
                (ClipKind::Audio, audio_track_id, None)
            }
            MediaKind::Image => {
                self.ensure_track(video_track_id, TrackKind::Video)?;
                (ClipKind::Image, video_track_id, None)
            }
            MediaKind::Video if asset.has_audio => {
                self.ensure_track(video_track_id, TrackKind::Video)?;
                self.ensure_track(audio_track_id, TrackKind::Audio)?;
                (ClipKind::Video, video_track_id, Some(Uuid::new_v4()))
            }
            MediaKind::Video => {
                self.ensure_track(video_track_id, TrackKind::Video)?;
                (ClipKind::Video, video_track_id, None)
            }
        };
        let start = self.end_of_track(track_id);
        let mut created = Vec::with_capacity(2);
        let video_clip = new_clip(track_id, kind, Some(asset.id), start, duration, link);
        created.push(video_clip.id);
        self.clips.push(video_clip);
        if let Some(link) = link {
            // The sound of the same media, at the same time, on the audio
            // track (original `makeClips`, video-with-audio branch).
            let audio_clip = new_clip(
                audio_track_id,
                ClipKind::Audio,
                Some(asset.id),
                start,
                duration,
                Some(link),
            );
            created.push(audio_clip.id);
            self.clips.push(audio_clip);
        }
        Ok(created)
    }

    // MARK: Splitting

    /// Splits the clip (and its linked partner) at time `t`, returning the
    /// ids of the new right-hand pieces (original
    /// `EditorModel.split(clip:at:)` + `Project.split(ids:at:)`). A time
    /// within half a frame of either end splits nothing, like the original;
    /// that is an empty result, not an error.
    pub fn split(&mut self, clip_id: ClipId, t: f64) -> Result<Vec<ClipId>, EditError> {
        if self.index_of(clip_id).is_none() {
            return Err(EditError::ClipNotFound(clip_id));
        }
        let targets = self.linked(&[clip_id]);
        if targets
            .iter()
            .any(|id| self.clips.iter().any(|c| c.id == *id && c.is_ramped()))
        {
            return Err(EditError::SpeedRampUnsupported { clip_id });
        }
        Ok(self.split_ids(&targets, t))
    }

    /// Splits every unlocked clip crossing `t` — all of them when nothing
    /// selected is under the playhead, otherwise the selected ones and their
    /// links (original `EditorModel.splitAtPlayhead`: an empty intersection
    /// falls back to every clip under the playhead). Clips playing through a
    /// speed ramp are left alone this phase.
    pub fn split_at_playhead(
        &mut self,
        t: f64,
        selection: &[ClipId],
    ) -> Result<Vec<ClipId>, EditError> {
        let under: Vec<ClipId> = self
            .clips
            .iter()
            .filter(|clip| clip.start < t && clip.end() > t)
            .map(|clip| clip.id)
            .collect();
        let selected: HashSet<ClipId> = selection.iter().copied().collect();
        let picked: Vec<ClipId> = under
            .iter()
            .filter(|id| selected.contains(id))
            .copied()
            .collect();
        let chosen = if picked.is_empty() { under } else { picked };
        let targets: Vec<ClipId> = self
            .unlocked(&self.linked(&chosen))
            .into_iter()
            .filter(|id| !self.clips.iter().any(|c| c.id == *id && c.is_ramped()))
            .collect();
        Ok(self.split_ids(&targets, t))
    }

    /// The shared splitter (original `Project.split(ids:at:)`,
    /// `Project.swift:914–937`).
    fn split_ids(&mut self, ids: &[ClipId], t: f64) -> Vec<ClipId> {
        let min_dur = half_frame(self.fps);
        let mut created = Vec::new();
        // All right-hand pieces of clips sharing a link share one new link
        // (the left pieces keep the old one).
        let mut link_map: HashMap<Uuid, Uuid> = HashMap::new();
        for id in ids {
            let Some(index) = self.index_of(*id) else {
                continue;
            };
            let original = self.clips[index].clone();
            if !(t > original.start + min_dur && t < original.end() - min_dur) {
                continue;
            }
            let mut right = original.clone();
            right.id = Uuid::new_v4();
            right.fade_in = 0.0;
            right.trim_head_to(t);
            if let Some(link) = original.link_id {
                let mapped = *link_map.entry(link).or_insert_with(Uuid::new_v4);
                right.link_id = Some(mapped);
            }
            let left = &mut self.clips[index];
            left.fade_out = 0.0;
            left.trim_tail_to(t);
            created.push(right.id);
            self.clips.push(right);
        }
        created
    }

    // MARK: Trimming

    /// How close to a limit a trim may land and still count as inside it; a
    /// few ulps of slack keeps frame-grid arithmetic from rejecting a trim
    /// the UI computed at the boundary.
    const TRIM_EPS: f64 = 1e-9;

    /// The minimum clip length at this project's frame rate
    /// (original `max(Project.minClip, 1 / fps)`).
    fn min_clip_duration(&self) -> f64 {
        MIN_CLIP.max(1.0 / self.fps)
    }

    /// Checks one trim against the full `Project.trimLimits` bounds
    /// (`Project.swift:778–796`): the source's start or end, the minimum
    /// length at this frame rate, and the neighbouring clips on the same
    /// track. Clips in `excluding` — the other clips moving with this one —
    /// and clips sharing this clip's link group don't block it. A head trim
    /// also never goes before time zero (the original's default `prevEnd`),
    /// which also keeps image and freeze clips from starting negative.
    fn check_trim(
        &self,
        clip: &Clip,
        head: bool,
        to: f64,
        excluding: &HashSet<ClipId>,
    ) -> Result<(), EditError> {
        let clip_id = clip.id;
        if clip.is_ramped() {
            return Err(EditError::SpeedRampUnsupported { clip_id });
        }
        let min_dur = self.min_clip_duration();
        let eps = Self::TRIM_EPS;
        let linked = clip.link_id;
        let neighbours = || {
            self.clips.iter().filter(move |other| {
                other.track_id == clip.track_id
                    && other.id != clip.id
                    && !excluding.contains(&other.id)
                    && !(linked.is_some() && other.link_id == linked)
            })
        };
        if head {
            if clip.plays_source() {
                let span = clip.timeline_span(0.0, clip.source_start);
                if to - clip.start < -span - eps {
                    return Err(EditError::TrimBeyondSource {
                        clip_id,
                        to,
                        source_limit: 0.0,
                    });
                }
            }
            if clip.end() - to < min_dur - eps {
                return Err(EditError::TrimTooShort {
                    clip_id,
                    to,
                    min_duration: min_dur,
                });
            }
            let prev_end = neighbours()
                .filter(|other| other.end() <= clip.start + 1e-6)
                .map(Clip::end)
                .fold(0.0_f64, f64::max);
            if to < prev_end - eps {
                return Err(EditError::TrimOverlap {
                    clip_id,
                    to,
                    limit: prev_end,
                });
            }
        } else {
            if clip.plays_source()
                && let Some(limit) = clip
                    .asset_id
                    .and_then(|asset_id| self.asset(asset_id))
                    .map(|asset| asset.duration)
            {
                let span = clip.timeline_span(clip.source_start, limit);
                if to - clip.start > span + eps {
                    return Err(EditError::TrimBeyondSource {
                        clip_id,
                        to,
                        source_limit: limit,
                    });
                }
            }
            if to - clip.start < min_dur - eps {
                return Err(EditError::TrimTooShort {
                    clip_id,
                    to,
                    min_duration: min_dur,
                });
            }
            let next_start = neighbours()
                .filter(|other| other.start >= clip.end() - 1e-6)
                .map(|other| other.start)
                .fold(f64::INFINITY, f64::min);
            if to > next_start + eps {
                return Err(EditError::TrimOverlap {
                    clip_id,
                    to,
                    limit: next_start,
                });
            }
        }
        Ok(())
    }

    /// Trims the clip's head to `t` (original `Clip.trimHead(to:)` with the
    /// bounds from `Project.trimLimits`): the source in point follows, fades
    /// clamp, nothing else moves. The clip may not run past its source's
    /// start, before zero, into a neighbour on its track, or shorter than
    /// `max(MIN_CLIP, 1/fps)`.
    pub fn trim_head(&mut self, clip_id: ClipId, to: f64) -> Result<(), EditError> {
        let index = self
            .index_of(clip_id)
            .ok_or(EditError::ClipNotFound(clip_id))?;
        let clip = &self.clips[index];
        self.check_trim(clip, true, to, &HashSet::new())?;
        self.clips[index].trim_head_to(to);
        Ok(())
    }

    /// Trims the clip's tail to `t`: the source out point follows, fades
    /// clamp, nothing else moves. The clip may not run past its source's
    /// duration, into a neighbour on its track, or shorter than
    /// `max(MIN_CLIP, 1/fps)`.
    pub fn trim_tail(&mut self, clip_id: ClipId, to: f64) -> Result<(), EditError> {
        let index = self
            .index_of(clip_id)
            .ok_or(EditError::ClipNotFound(clip_id))?;
        let clip = &self.clips[index];
        self.check_trim(clip, false, to, &HashSet::new())?;
        self.clips[index].trim_tail_to(to);
        Ok(())
    }

    /// Trims the heads of `clip_ids` together by one shared delta. The first
    /// clip is the reference: its head moves to `to`, and every other clip's
    /// head moves by the same amount. All clips share the intersected
    /// `trimLimits` (each clip ignores the others moving with it and its own
    /// link group), so either every clip is trimmed or none is.
    pub fn trim_group_head(&mut self, clip_ids: &[ClipId], to: f64) -> Result<(), EditError> {
        self.trim_group(clip_ids, true, to)
    }

    /// Trims the tails of `clip_ids` together; see [`Project::trim_group_head`].
    pub fn trim_group_tail(&mut self, clip_ids: &[ClipId], to: f64) -> Result<(), EditError> {
        self.trim_group(clip_ids, false, to)
    }

    fn trim_group(&mut self, clip_ids: &[ClipId], head: bool, to: f64) -> Result<(), EditError> {
        if clip_ids.is_empty() {
            return Ok(());
        }
        let mut ids: Vec<ClipId> = Vec::with_capacity(clip_ids.len());
        for id in clip_ids {
            if !ids.contains(id) {
                ids.push(*id);
            }
        }
        let mut indices = Vec::with_capacity(ids.len());
        for id in &ids {
            indices.push(self.index_of(*id).ok_or(EditError::ClipNotFound(*id))?);
        }
        let anchor = &self.clips[indices[0]];
        let anchor_edge = if head { anchor.start } else { anchor.end() };
        let delta = to - anchor_edge;
        let excluding: HashSet<ClipId> = ids.iter().copied().collect();
        // Validate every moving clip before touching any of them, so a
        // failed trim leaves the document exactly as it was.
        let mut targets = Vec::with_capacity(indices.len());
        for index in indices {
            let clip = &self.clips[index];
            let edge = if head { clip.start } else { clip.end() };
            let target = edge + delta;
            self.check_trim(clip, head, target, &excluding)?;
            targets.push((index, target));
        }
        for (index, target) in targets {
            if head {
                self.clips[index].trim_head_to(target);
            } else {
                self.clips[index].trim_tail_to(target);
            }
        }
        Ok(())
    }

    // MARK: Deleting

    /// Lifts the clips (and their linked partners, except on locked tracks)
    /// out of the timeline; everything else stays put
    /// (original `deleteSelection` with `ripple: false`).
    pub fn delete(&mut self, ids: &[ClipId]) -> Result<(), EditError> {
        let targets = self.unlocked(&self.linked(ids));
        self.remove_ids(&targets, false);
        Ok(())
    }

    /// Deletes the clips (and their linked partners, except on locked
    /// tracks) and slides everything later on the same track left by the
    /// removed length, closing the gap (original `deleteSelection` with
    /// `ripple: true`).
    pub fn ripple_delete(&mut self, ids: &[ClipId]) -> Result<(), EditError> {
        let targets = self.unlocked(&self.linked(ids));
        self.remove_ids(&targets, true);
        Ok(())
    }

    /// The shared remover (original `Project.remove(ids:ripple:)`,
    /// `Project.swift:939–952`).
    fn remove_ids(&mut self, ids: &[ClipId], ripple: bool) {
        let wanted: HashSet<ClipId> = ids.iter().copied().collect();
        let mut removed: Vec<Clip> = self
            .clips
            .iter()
            .filter(|clip| wanted.contains(&clip.id))
            .cloned()
            .collect();
        // Latest first, so ripples of several clips don't overshoot.
        removed.sort_by(|a, b| {
            b.start
                .partial_cmp(&a.start)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        self.clips.retain(|clip| !wanted.contains(&clip.id));
        if ripple {
            for gone in &removed {
                for clip in &mut self.clips {
                    if clip.track_id == gone.track_id && clip.start >= gone.end() - 1e-6 {
                        clip.start = f64::max(0.0, clip.start - gone.duration);
                    }
                }
            }
        }
    }

    // MARK: In/out points and markers

    /// Sets or clears the in point.
    pub fn set_in_point(&mut self, t: Option<f64>) {
        self.in_point = t;
    }

    /// Sets or clears the out point.
    pub fn set_out_point(&mut self, t: Option<f64>) {
        self.out_point = t;
    }

    /// Adds a marker at the nearest frame, unless one already sits within
    /// half a frame of it (original `EditorModel.addMarker`).
    pub fn add_marker(&mut self, t: f64, name: impl Into<String>) -> Result<Marker, EditError> {
        let time = self.snap_frame(t);
        let frame = half_frame(self.fps);
        if self.markers().iter().any(|m| (m.time - time).abs() < frame) {
            return Err(EditError::MarkerAlreadyAt { time });
        }
        let marker = Marker::new(time, name);
        self.markers
            .get_or_insert_with(Vec::new)
            .push(marker.clone());
        Ok(marker)
    }

    /// Removes the marker; removing the last one empties `markers` back to
    /// none (original `EditorModel.deleteMarker`). An unknown id is a no-op.
    pub fn delete_marker(&mut self, id: Uuid) {
        if let Some(markers) = &mut self.markers {
            markers.retain(|marker| marker.id != id);
            if markers.is_empty() {
                self.markers = None;
            }
        }
    }

    // MARK: Track switches

    /// Mutes or unmutes a track.
    pub fn set_muted(&mut self, track_id: TrackId, muted: bool) -> Result<(), EditError> {
        self.update_track(track_id, |track| track.muted = muted)
    }

    /// Solos or unsolos a track.
    pub fn set_solo(&mut self, track_id: TrackId, solo: bool) -> Result<(), EditError> {
        self.update_track(track_id, |track| track.solo = solo)
    }

    /// Hides or shows a video track's clips.
    pub fn set_hidden(&mut self, track_id: TrackId, hidden: bool) -> Result<(), EditError> {
        self.update_track(track_id, |track| track.hidden = hidden)
    }

    /// Locks or unlocks a track.
    pub fn set_locked(&mut self, track_id: TrackId, locked: bool) -> Result<(), EditError> {
        self.update_track(track_id, |track| track.locked = locked)
    }

    /// Sets one clip's gain in dB.
    pub fn set_clip_gain(&mut self, clip_id: ClipId, db: f64) -> Result<(), EditError> {
        let index = self
            .index_of(clip_id)
            .ok_or(EditError::ClipNotFound(clip_id))?;
        self.clips[index].gain_db = db;
        Ok(())
    }

    fn update_track(
        &mut self,
        track_id: TrackId,
        change: impl FnOnce(&mut crate::model::Track),
    ) -> Result<(), EditError> {
        let all = self
            .video_tracks
            .iter_mut()
            .chain(&mut self.audio_tracks)
            .find(|track| track.id == track_id);
        match all {
            None => Err(EditError::TrackNotFound(track_id)),
            Some(track) => {
                change(track);
                Ok(())
            }
        }
    }
}

/// Builds a fresh clip with the original's default `color` and `text`
/// (`Clip.swift:167`): the original's decoder requires both keys on every
/// clip, so clips this crate creates carry them from the start.
pub(crate) fn new_clip(
    track_id: TrackId,
    kind: ClipKind,
    asset_id: Option<AssetId>,
    start: f64,
    duration: f64,
    link_id: Option<Uuid>,
) -> Clip {
    let mut other = BTreeMap::new();
    other.insert("color".to_string(), default_color());
    other.insert("text".to_string(), default_text());
    Clip {
        id: Uuid::new_v4(),
        track_id,
        kind,
        asset_id,
        start,
        duration,
        source_start: 0.0,
        speed: 1.0,
        gain_db: 0.0,
        fade_in: 0.0,
        fade_out: 0.0,
        link_id,
        other,
    }
}

/// `RGBA(r: 0.16, g: 0.16, b: 0.2, a: 1)` — the default clip colour.
pub(crate) fn default_color() -> serde_json::Value {
    json!({ "r": 0.16, "g": 0.16, "b": 0.2, "a": 1.0 })
}

/// `TextStyle()` — the default title style.
pub(crate) fn default_text() -> serde_json::Value {
    json!({
        "string": "Text",
        "fontName": "Helvetica",
        "bold": true,
        "size": 110.0,
        "color": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 },
        "x": 0.5,
        "y": 0.5,
    })
}

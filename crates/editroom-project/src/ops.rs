//! The editing operations added for the full-parity phase, translated from
//! the original `Model/Project.swift` and `Model/EditorModel.swift`: moving
//! clips with overlap resolution, ripple and sticky trims, freeze frames,
//! duplicates, titles, reverse, transitions, speed retiming, grade and
//! property paste, captions and level matching.
//!
//! Each method changes the document in place and reports errors instead of
//! clamping silently where a caller can reasonably get it wrong; the
//! editor's one-step undo wrapper lives in `editroom-editor`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use uuid::Uuid;

use crate::captions::{CaptionBlock, CaptionFix, CaptionTrack};
use crate::effects::{
    ChromaKey, ClipBlend, ClipMask, CopiedProperties, Equalizer, FilmGrain, HueSaturation,
    LevelsAdjust, VoiceIsolation,
};
use crate::error::EditError;
use crate::grade::{ColorGrade, GradeCopy};
use crate::model::{Clip, ClipKind, Track, TrackKind};
use crate::project::MAX_TIME;
use crate::ramp::SpeedRamp;
use crate::text::TextStyle;
use crate::transition::{ReverseSource, Transition, TransitionKind};
use crate::{AssetId, ClipId, Project, TrackId};

/// Options for [`Project::move_clips`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MoveOptions {
    /// Tracks to move the clips by (positive is up the stack for video,
    /// down for audio, matching the original's track index direction).
    pub track_delta: i32,
    /// When set, snap the moved edges to a target within this many seconds
    /// (the shell works this out from pixels and pans-per-second).
    pub snap_tolerance: Option<f64>,
}

impl Project {
    fn tracks_of(&self, kind: TrackKind) -> &[Track] {
        match kind {
            TrackKind::Video => &self.video_tracks,
            TrackKind::Audio => &self.audio_tracks,
        }
    }

    fn tracks_of_mut(&mut self, kind: TrackKind) -> &mut Vec<Track> {
        match kind {
            TrackKind::Video => &mut self.video_tracks,
            TrackKind::Audio => &mut self.audio_tracks,
        }
    }

    // MARK: Tracks and sequence

    /// Adds a track and returns its id (original `Project.addTrack`).
    pub fn add_track(&mut self, kind: TrackKind) -> TrackId {
        let track = Track::new(kind);
        let id = track.id;
        self.tracks_of_mut(kind).push(track);
        id
    }

    /// Removes a track and the clips on it; the last track of a kind stays
    /// (original `Project.removeTrack`). Returns whether it was removed.
    pub fn remove_track(&mut self, id: TrackId) -> bool {
        let removed_from_video = if self.video_tracks.len() > 1 {
            if let Some(i) = self.video_tracks.iter().position(|t| t.id == id) {
                self.video_tracks.remove(i);
                true
            } else {
                false
            }
        } else {
            false
        };
        let removed_from_audio = if !removed_from_video && self.audio_tracks.len() > 1 {
            if let Some(i) = self.audio_tracks.iter().position(|t| t.id == id) {
                self.audio_tracks.remove(i);
                true
            } else {
                false
            }
        } else {
            false
        };
        if removed_from_video || removed_from_audio {
            self.clips.retain(|c| c.track_id != id);
            true
        } else {
            false
        }
    }

    /// Names a track (original `Track.rename`).
    pub fn rename_track(&mut self, track_id: TrackId, name: &str) -> Result<(), EditError> {
        let track = self
            .video_tracks
            .iter_mut()
            .chain(self.audio_tracks.iter_mut())
            .find(|t| t.id == track_id)
            .ok_or(EditError::TrackNotFound(track_id))?;
        track.rename(name);
        Ok(())
    }

    /// Sets a track's gain in dB.
    pub fn set_track_gain(&mut self, track_id: TrackId, db: f64) -> Result<(), EditError> {
        if !db.is_finite() {
            return Err(EditError::InvalidValue { what: "track gain" });
        }
        self.update_track(track_id, |t| t.gain_db = db)
    }

    /// Turns one audio track down while another has sound, or stops it
    /// (original `EditorModel.duck`).
    pub fn set_duck(
        &mut self,
        track_id: TrackId,
        voice: Option<TrackId>,
        amount: Option<f64>,
    ) -> Result<(), EditError> {
        if let Some(amount) = amount
            && !amount.is_finite()
        {
            return Err(EditError::InvalidValue {
                what: "duck amount",
            });
        }
        if let Some(voice) = voice
            && self.track(voice).is_none()
        {
            return Err(EditError::TrackNotFound(voice));
        }
        self.update_track(track_id, |t| {
            t.duck_under = voice;
            if let Some(amount) = amount {
                t.duck_db = amount;
            }
        })
    }

    /// Sets the sequence frame size, locking the settings (original
    /// `EditorModel.setSequence`).
    pub fn set_sequence(&mut self, width: u32, height: u32) -> Result<(), EditError> {
        if width == 0 || height == 0 || width > 32_768 || height > 32_768 {
            return Err(EditError::InvalidValue {
                what: "sequence size",
            });
        }
        self.width = width;
        self.height = height;
        self.settings_locked = true;
        Ok(())
    }

    /// Sets the sequence frame rate (original `EditorModel.setFPS`).
    pub fn set_fps(&mut self, fps: f64) -> Result<(), EditError> {
        if !fps.is_finite() || fps <= 0.0 || fps > 1000.0 {
            return Err(EditError::InvalidValue {
                what: "sequence fps",
            });
        }
        self.fps = fps;
        self.settings_locked = true;
        Ok(())
    }

    /// Turns HDR on or off, locking the settings (original `setHDR`).
    pub fn set_hdr(&mut self, on: bool) {
        self.hdr = if on { Some(true) } else { None };
        self.settings_locked = true;
    }

    // MARK: Effects and grades

    /// Sets or clears a clip's colour grade (original `Clip.grade`).
    pub fn set_grade(
        &mut self,
        clip_id: ClipId,
        grade: Option<ColorGrade>,
    ) -> Result<(), EditError> {
        let index = self
            .index_of(clip_id)
            .ok_or(EditError::ClipNotFound(clip_id))?;
        self.clips[index].grade = grade;
        Ok(())
    }

    /// Clears a clip's grade group: colour grade, hue/saturation and levels.
    pub fn clear_grade(&mut self, clip_id: ClipId) -> Result<(), EditError> {
        let index = self
            .index_of(clip_id)
            .ok_or(EditError::ClipNotFound(clip_id))?;
        self.clips[index].grade = None;
        self.clips[index].hue_saturation = None;
        self.clips[index].levels = None;
        Ok(())
    }

    /// The grade carried by a clip for Copy Grade (original `copyGrade`).
    pub fn grade_copy_of(&self, clip_id: ClipId) -> Result<GradeCopy, EditError> {
        let clip = self.clip(clip_id).ok_or(EditError::ClipNotFound(clip_id))?;
        Ok(GradeCopy {
            color: clip.grade.clone(),
            hue_saturation: clip.hue_saturation.clone(),
            levels: clip.levels.clone(),
        })
    }

    /// Gives every unlocked video/image clip in `ids` the copied grade,
    /// replacing theirs (original `pasteGrade`). Returns how many changed.
    pub fn paste_grade(&mut self, ids: &[ClipId], copy: &GradeCopy) -> Result<usize, EditError> {
        let editable = self.unlocked(ids);
        let mut changed = 0;
        for clip in &mut self.clips {
            if !editable.contains(&clip.id) {
                continue;
            }
            if !matches!(clip.kind, ClipKind::Video | ClipKind::Image) {
                continue;
            }
            clip.grade = copy.color.clone();
            clip.hue_saturation = copy.hue_saturation.clone();
            clip.levels = copy.levels.clone();
            changed += 1;
        }
        Ok(changed)
    }

    /// The properties to copy from the selection: one clip (a video and its
    /// own sound count as one) (original `EditorModel.propertiesSource`).
    pub fn copied_properties(&self, selection: &[ClipId]) -> Option<CopiedProperties> {
        let picked: Vec<&Clip> = self
            .clips
            .iter()
            .filter(|c| selection.contains(&c.id))
            .collect();
        let first = *picked.first()?;
        let distinct: BTreeSet<Uuid> = picked.iter().map(|c| c.link_id.unwrap_or(c.id)).collect();
        if distinct.len() != 1 {
            return None;
        }
        let picture = picked.iter().copied().find(|c| c.kind != ClipKind::Audio);
        let sound = picked
            .iter()
            .copied()
            .find(|c| c.kind == ClipKind::Audio)
            .or(if picture.is_none() { Some(first) } else { None });
        Some(CopiedProperties {
            picture: picture.cloned(),
            sound: sound.cloned(),
        })
    }

    /// Pastes copied properties onto every unlocked clip in `ids`
    /// (original `pasteProperties`): transform, colour, hue/saturation,
    /// levels, mask, green screen, grain, blend, fades and volume — not
    /// speed or transitions. Returns how many clips were touched.
    pub fn paste_properties(
        &mut self,
        ids: &[ClipId],
        copied: &CopiedProperties,
    ) -> Result<usize, EditError> {
        let editable = self.unlocked(ids);
        let mut touched = 0;
        for i in 0..self.clips.len() {
            if !editable.contains(&self.clips[i].id) {
                continue;
            }
            let mut c = self.clips[i].clone();
            if c.kind == ClipKind::Audio {
                let Some(s) = &copied.sound else {
                    continue;
                };
                c.gain_db = s.gain_db;
                c.fade_in = s.fade_in.min(c.duration);
                c.fade_out = s.fade_out.min(c.duration);
                c.fade_in_curve = s.fade_in_curve;
                c.fade_out_curve = s.fade_out_curve;
                c.voice_isolation = s.voice_isolation.clone();
                c.eq = s.eq.clone();
            } else if let Some(s) = &copied.picture {
                c.fade_in = s.fade_in.min(c.duration);
                c.fade_out = s.fade_out.min(c.duration);
                c.fade_in_curve = s.fade_in_curve;
                c.fade_out_curve = s.fade_out_curve;
                if c.is_transformable() && s.is_transformable() {
                    c.transform = s.transform.clone();
                    c.mask = s.mask.clone();
                    c.grain = s.grain.clone();
                    c.blend = s.blend.clone();
                }
                let footage = matches!(c.kind, ClipKind::Video | ClipKind::Image);
                let source_footage = matches!(s.kind, ClipKind::Video | ClipKind::Image);
                if footage && source_footage {
                    c.grade = s.grade.clone();
                    c.hue_saturation = s.hue_saturation.clone();
                    c.levels = s.levels.clone();
                    c.green_screen = s.green_screen.clone();
                }
            } else {
                continue;
            }
            self.clips[i] = c;
            touched += 1;
        }
        Ok(touched)
    }

    /// Whether any picked clip has a property to reset (original
    /// `canResetProperties`).
    pub fn can_reset_properties(&self, selection: &[ClipId]) -> bool {
        self.clips.iter().any(|c| {
            if !selection.contains(&c.id) {
                return false;
            }
            c.transform.as_ref().is_some_and(|t| !t.is_identity())
                || c.fade_in > 0.0
                || c.fade_out > 0.0
                || c.gain_db != 0.0
                || c.grade.as_ref().is_some_and(|g| !g.is_neutral())
                || c.hue_saturation.as_ref().is_some_and(|h| !h.is_neutral())
                || c.levels.as_ref().is_some_and(|l| !l.is_neutral())
                || c.mask.as_ref().is_some_and(|m| *m != ClipMask::default())
                || c.green_screen
                    .as_ref()
                    .is_some_and(|g| *g != ChromaKey::default())
                || c.grain.as_ref().is_some_and(|g| *g != FilmGrain::default())
                || c.blend.as_ref().is_some_and(|b| *b != ClipBlend::default())
                || c.voice_isolation
                    .as_ref()
                    .is_some_and(|v| v.amount != 100.0 || !v.other.is_empty())
                || c.eq.as_ref().is_some_and(|e| *e != Equalizer::default())
        })
    }

    /// Every picked clip back to how a new one starts, keeping the effects
    /// it has at their starting values (original `resetProperties`).
    pub fn reset_properties(&mut self, selection: &[ClipId]) {
        let editable = self.unlocked(selection);
        for clip in &mut self.clips {
            if !editable.contains(&clip.id) {
                continue;
            }
            clip.transform = None;
            clip.fade_in = 0.0;
            clip.fade_out = 0.0;
            clip.gain_db = 0.0;
            if clip.grade.is_some() {
                clip.grade = Some(ColorGrade::default());
            }
            if clip.hue_saturation.is_some() {
                clip.hue_saturation = Some(HueSaturation::default());
            }
            if clip.levels.is_some() {
                clip.levels = Some(LevelsAdjust::default());
            }
            if clip.mask.is_some() {
                clip.mask = Some(ClipMask::default());
            }
            if clip.green_screen.is_some() {
                clip.green_screen = Some(ChromaKey::default());
            }
            if clip.grain.is_some() {
                clip.grain = Some(FilmGrain::default());
            }
            if clip.blend.is_some() {
                clip.blend = Some(ClipBlend::default());
            }
            if clip.voice_isolation.is_some() {
                clip.voice_isolation = Some(VoiceIsolation::default());
            }
            if clip.eq.is_some() {
                clip.eq = Some(Equalizer::default());
            }
        }
    }

    /// Whether any picked clip has an effect to remove (original
    /// `canRemoveEffects`).
    pub fn can_remove_effects(&self, selection: &[ClipId]) -> bool {
        self.clips.iter().any(|c| {
            selection.contains(&c.id)
                && (c.grade.is_some()
                    || c.hue_saturation.is_some()
                    || c.levels.is_some()
                    || c.mask.is_some()
                    || c.green_screen.is_some()
                    || c.grain.is_some()
                    || c.blend.is_some()
                    || c.drop_shadow.is_some()
                    || c.voice_isolation.is_some()
                    || c.eq.is_some())
        })
    }

    /// Removes every effect from the picked clips (original `removeEffects`).
    pub fn remove_effects(&mut self, selection: &[ClipId]) {
        let editable = self.unlocked(selection);
        for clip in &mut self.clips {
            if !editable.contains(&clip.id) {
                continue;
            }
            clip.grade = None;
            clip.hue_saturation = None;
            clip.levels = None;
            clip.mask = None;
            clip.green_screen = None;
            clip.grain = None;
            clip.blend = None;
            clip.drop_shadow = None;
            clip.voice_isolation = None;
            clip.eq = None;
        }
    }

    /// Sets a clip's fades, clamped inside the clip. A curve passed as
    /// `Some` replaces that fade's curve; `None` leaves the curve it had
    /// (a fade without an explicit curve stays linear).
    pub fn set_fades(
        &mut self,
        clip_id: ClipId,
        fade_in: f64,
        fade_out: f64,
        fade_in_curve: Option<crate::effects::FadeCurve>,
        fade_out_curve: Option<crate::effects::FadeCurve>,
    ) -> Result<(), EditError> {
        if !fade_in.is_finite() || !fade_out.is_finite() {
            return Err(EditError::InvalidValue { what: "fade" });
        }
        let index = self
            .index_of(clip_id)
            .ok_or(EditError::ClipNotFound(clip_id))?;
        let clip = &mut self.clips[index];
        clip.fade_in = fade_in.max(0.0);
        clip.fade_out = fade_out.max(0.0);
        if fade_in_curve.is_some() {
            clip.fade_in_curve = fade_in_curve;
        }
        if fade_out_curve.is_some() {
            clip.fade_out_curve = fade_out_curve;
        }
        clip.clamp_fades();
        Ok(())
    }

    /// Sets or clears a clip's equalizer; non-finite band gains are refused.
    pub fn set_clip_eq(&mut self, clip_id: ClipId, eq: Option<Equalizer>) -> Result<(), EditError> {
        let index = self
            .index_of(clip_id)
            .ok_or(EditError::ClipNotFound(clip_id))?;
        if let Some(eq) = &eq
            && !eq.is_finite()
        {
            return Err(EditError::InvalidValue { what: "equalizer" });
        }
        self.clips[index].eq = eq.map(Equalizer::clamped);
        Ok(())
    }

    // MARK: Link, move, overlap resolution

    /// Breaks the link between the given clips and their partners (original
    /// `Project.unlink`; the Detach Audio command).
    pub fn unlink(&mut self, ids: &[ClipId]) {
        let all = self.linked(ids);
        for clip in &mut self.clips {
            if all.contains(&clip.id) {
                clip.link_id = None;
            }
        }
    }

    /// Overwrite edit: the given clips win; anything underneath on their
    /// tracks is trimmed, split or removed (original `resolveOverlaps`).
    pub fn resolve_overlaps(&mut self, keeping: &[ClipId]) {
        let eps = 1e-6;
        let keeping_set: HashSet<ClipId> = keeping.iter().copied().collect();
        let moving: Vec<Clip> = self
            .clips
            .iter()
            .filter(|c| keeping_set.contains(&c.id))
            .cloned()
            .collect();
        // The right-hand pieces of clips split in two, by what they were
        // linked to and where they were cut.
        let mut rights: HashMap<ClipId, (Uuid, f64, f64)> = HashMap::new();
        for m in moving {
            let mut result: Vec<Clip> = Vec::with_capacity(self.clips.len() + 1);
            for mut c in self.clips.drain(..) {
                if keeping_set.contains(&c.id)
                    || c.track_id != m.track_id
                    || c.end() <= m.start + eps
                    || c.start >= m.end() - eps
                {
                    result.push(c);
                    continue;
                }
                let head = c.start < m.start - eps;
                let tail = c.end() > m.end() + eps;
                if head && tail {
                    let mut right = c.clone();
                    right.id = Uuid::new_v4();
                    right.link_id = None;
                    if let Some(link) = c.link_id {
                        rights.insert(right.id, (link, m.start, m.end()));
                    }
                    right.fade_in = 0.0;
                    right.trim_head_to(m.end());
                    c.fade_out = 0.0;
                    c.trim_tail_to(m.start);
                    result.push(c);
                    result.push(right);
                } else if head {
                    c.trim_tail_to(m.start);
                    result.push(c);
                } else if tail {
                    c.trim_head_to(m.end());
                    result.push(c);
                }
            }
            self.clips = result;
        }
        // Right-hand pieces split from a linked pair at the same cut stay
        // linked to each other; a piece whose partner wasn't split stays on
        // its own.
        let mut groups: HashMap<(Uuid, i64, i64), Vec<ClipId>> = HashMap::new();
        for (right_id, (link, from, to)) in &rights {
            let key = (
                *link,
                (from * 1000.0).round() as i64,
                (to * 1000.0).round() as i64,
            );
            groups.entry(key).or_default().push(*right_id);
        }
        for pieces in groups.values() {
            if pieces.len() < 2 {
                continue;
            }
            let mut kinds: HashSet<TrackKind> = HashSet::new();
            for id in pieces {
                if let Some(clip) = self.clip(*id) {
                    kinds.insert(clip.track_kind());
                }
            }
            if kinds.len() < 2 {
                continue;
            }
            let link = Uuid::new_v4();
            for id in pieces {
                if let Some(index) = self.index_of(*id) {
                    self.clips[index].link_id = Some(link);
                }
            }
        }
    }

    /// Slides the clips (and their linked partners, unlocked ones only) in
    /// time by `delta` and optionally across tracks by
    /// `options.track_delta`, clamping at zero, optionally snapping to other
    /// clips' edges and resolving what they land on (original drag move,
    /// `TimelineCanvas.updateMove` + mouse-up `resolveOverlaps`). Returns
    /// the delta actually applied (`0.0` when nothing moved).
    pub fn move_clips(
        &mut self,
        ids: &[ClipId],
        delta: f64,
        options: MoveOptions,
    ) -> Result<f64, EditError> {
        if !delta.is_finite() {
            return Err(EditError::InvalidValue {
                what: "move distance",
            });
        }
        // The grabbed clip (the first id that names one) decides which kind
        // of track move: as in the original's drag, the grabbed clip's kind
        // moves its track group; linked partners on the other kind follow.
        let Some(primary_kind) = ids
            .iter()
            .find_map(|id| self.clip(*id))
            .map(Clip::track_kind)
        else {
            return Ok(0.0);
        };
        let targets = self.unlocked(&self.linked(ids));
        let originals: Vec<Clip> = self
            .clips
            .iter()
            .filter(|c| targets.contains(&c.id))
            .cloned()
            .collect();
        if originals.is_empty() {
            return Ok(0.0);
        }
        let target_set: HashSet<ClipId> = targets.iter().copied().collect();
        let min_start = originals
            .iter()
            .map(|c| c.start)
            .fold(f64::INFINITY, f64::min);
        let mut delta = delta.max(-min_start);

        // Snap the moved edges to stationary edges when asked.
        if let Some(tolerance) = options.snap_tolerance {
            let snap_targets = self.snap_targets(&targets);
            let mut candidates: Vec<f64> = Vec::with_capacity(originals.len() * 2);
            for c in &originals {
                candidates.push(c.start + delta);
                candidates.push(c.end() + delta);
            }
            let mut best: Option<(f64, f64)> = None;
            for candidate in candidates {
                for target in &snap_targets {
                    let d = target - candidate;
                    if d.abs() <= tolerance
                        && best.is_none_or(|(_, bd)| d.abs() < bd)
                        && min_start + delta + d >= -1e-9
                    {
                        best = Some((d, d.abs()));
                    }
                }
            }
            if let Some((adjust, _)) = best {
                delta += adjust;
            }
        }

        // Upper bound: the moved clips must still sit inside the document's
        // time range (the original clamps at zero; an absurd drag is refused
        // rather than written as a value the project can't save).
        if originals.iter().any(|c| {
            let start = c.start + delta;
            let end = start + c.duration;
            !start.is_finite() || !end.is_finite() || start < -1e-9 || end > MAX_TIME
        }) {
            return Err(EditError::InvalidValue {
                what: "move distance",
            });
        }

        // Work out each primary-kind clip's destination track.
        let mut dest_track: BTreeMap<ClipId, TrackId> = BTreeMap::new();
        let tracks = self.tracks_of(primary_kind).to_vec();
        let mut dragged_track: HashMap<Uuid, usize> = HashMap::new();
        for c in &originals {
            if c.track_kind() != primary_kind {
                continue;
            }
            let Some(i) = tracks.iter().position(|t| t.id == c.track_id) else {
                return Err(EditError::TrackNotFound(c.track_id));
            };
            let ni = i as i64 + i64::from(options.track_delta);
            if ni < 0 || ni as usize >= tracks.len() {
                return Err(EditError::TrackOutOfRange {
                    track_id: c.track_id,
                    offset: options.track_delta,
                });
            }
            let dest = &tracks[ni as usize];
            if dest.locked {
                return Err(EditError::TrackLocked { track_id: dest.id });
            }
            dest_track.insert(c.id, dest.id);
            if let Some(link) = c.link_id {
                dragged_track.insert(link, i);
            }
        }

        // What the moved pictures land on: their links may be overwritten.
        let mut overwritten: HashSet<Uuid> = HashSet::new();
        for c in &originals {
            let Some(&dest) = dest_track.get(&c.id) else {
                continue;
            };
            let start = (c.start + delta).max(0.0);
            let end = start + c.duration;
            for o in &self.clips {
                if o.track_id == dest
                    && !target_set.contains(&o.id)
                    && o.start < end - 1e-6
                    && o.end() > start + 1e-6
                    && let Some(link) = o.link_id
                {
                    overwritten.insert(link);
                }
            }
        }

        // Linked partners on the other kind of track move the same number
        // of tracks when they start matched and the destination is free.
        let other_kind = if primary_kind == TrackKind::Video {
            TrackKind::Audio
        } else {
            TrackKind::Video
        };
        let other_tracks = self.tracks_of(other_kind).to_vec();
        let moved_links: HashSet<Uuid> = originals
            .iter()
            .filter(|c| c.track_kind() == primary_kind)
            .filter_map(|c| c.link_id)
            .collect();
        let mut out: BTreeMap<ClipId, Clip> = BTreeMap::new();
        for c in &originals {
            let mut m = c.clone();
            let start = (c.start + delta).max(0.0);
            let end = start + c.duration;
            m.start = start;
            if c.track_kind() == primary_kind {
                m.track_id = dest_track[&c.id];
            } else if let Some(link) = c.link_id
                && moved_links.contains(&link)
                && let Some(i) = other_tracks.iter().position(|t| t.id == c.track_id)
                && dragged_track.get(&link) == Some(&i)
            {
                let ni = i as i64 + i64::from(options.track_delta);
                if ni < 0 || ni as usize >= other_tracks.len() {
                    // No track to land on: the partner stays where it is,
                    // as in the original.
                } else {
                    let candidate = other_tracks[ni as usize].clone();
                    if !candidate.locked && candidate.id != c.track_id {
                        let taken = self.clips.iter().any(|o| {
                            o.track_id == candidate.id
                                && !target_set.contains(&o.id)
                                && o.start < end - 1e-6
                                && o.end() > start + 1e-6
                                && !o.link_id.is_some_and(|l| overwritten.contains(&l))
                        });
                        if !taken {
                            m.track_id = candidate.id;
                        }
                    }
                }
            }
            out.insert(m.id, m);
        }
        for m in out.into_values() {
            if let Some(index) = self.index_of(m.id) {
                self.clips[index] = m;
            }
        }
        self.resolve_overlaps(&targets);
        Ok(delta)
    }

    // MARK: Ripple and sticky trims

    /// Takes the time from `a` to `b` out of these tracks and closes it up
    /// (original `Project.rippleRemove`). Locked tracks are left alone.
    pub fn ripple_remove(&mut self, from: f64, to: f64, tracks: &[TrackId]) {
        if !from.is_finite() || !to.is_finite() {
            return;
        }
        let tracks: Vec<TrackId> = tracks
            .iter()
            .copied()
            .filter(|t| !self.is_locked(*t))
            .collect();
        let gap = to - from;
        if gap <= 1e-9 || tracks.is_empty() {
            return;
        }
        let on = |c: &Clip| tracks.contains(&c.track_id);
        let crossing = |project: &Project, t: f64| -> Vec<ClipId> {
            project
                .clips
                .iter()
                .filter(|c| on(c) && c.start < t && c.end() > t)
                .map(|c| c.id)
                .collect()
        };
        let ids = crossing(self, from);
        self.split_ids(&ids, from);
        let ids = crossing(self, to);
        self.split_ids(&ids, to);
        let eps = 0.5 / self.fps;
        self.clips
            .retain(|c| !(on(c) && c.start >= from - eps && c.end() <= to + eps));
        for c in &mut self.clips {
            if on(c) && c.start >= to - eps {
                c.start = (c.start - gap).max(0.0);
            }
        }
    }

    /// Pulls everything on a track from a time onward left by an amount,
    /// with linked clips on other tracks moving too; if something isn't
    /// moving is in the way, it goes only as far as fits (original
    /// `Project.pullLeft`). Returns how far it moved.
    pub fn pull_left(&mut self, track: TrackId, from: f64, by: f64) -> f64 {
        if self.is_locked(track) || by <= 1e-9 || !by.is_finite() {
            return 0.0;
        }
        let ids: Vec<ClipId> = self
            .clips
            .iter()
            .filter(|c| c.track_id == track && c.start >= from - 1e-6)
            .map(|c| c.id)
            .collect();
        let movers = self.unlocked(&self.linked(&ids));
        if movers.is_empty() {
            return 0.0;
        }
        let moved = |d: f64| -> BTreeMap<ClipId, Clip> {
            self.clips
                .iter()
                .filter(|c| movers.contains(&c.id))
                .map(|c| {
                    let mut m = c.clone();
                    m.start -= d;
                    (c.id, m)
                })
                .collect()
        };
        let mut d = by;
        if !self.fits(&moved(d)) {
            let mut ok = 0.0;
            let mut bad = d;
            for _ in 0..30 {
                let mid = (ok + bad) / 2.0;
                if self.fits(&moved(mid)) {
                    ok = mid;
                } else {
                    bad = mid;
                }
            }
            let snapped = self.snap_frame(ok);
            d = if snapped <= ok + 1e-9 { snapped } else { ok };
            if !self.fits(&moved(d)) {
                d = ok;
            }
        }
        if d <= 1e-9 {
            return 0.0;
        }
        for (index, clip) in moved(d) {
            if let Some(i) = self.index_of(index) {
                self.clips[i] = clip;
            }
        }
        d
    }

    /// Closes every gap between clips on a track (original
    /// `Project.closeAllGaps`).
    pub fn close_all_gaps(&mut self, track: TrackId) {
        for _ in 0..500 {
            let mut here: Vec<Clip> = self
                .clips
                .iter()
                .filter(|c| c.track_id == track)
                .cloned()
                .collect();
            here.sort_by(|a, b| a.start.total_cmp(&b.start));
            let mut gap = None;
            for i in 0..here.len().saturating_sub(1) {
                if here[i + 1].start - here[i].end() > 1e-6 {
                    gap = Some((here[i].end(), here[i + 1].start));
                    break;
                }
            }
            let Some((end, next_start)) = gap else {
                return;
            };
            if self.pull_left(track, next_start, next_start - end) < 1e-9 {
                return;
            }
        }
    }

    /// Closes the gap around a time on a track; returns whether it moved
    /// (original `EditorModel.deleteGap`).
    pub fn delete_gap(&mut self, track: TrackId, at: f64) -> bool {
        let Some((start, end)) = self.gap_on(track, at) else {
            return false;
        };
        self.pull_left(track, end, end - start) > 1e-9
    }

    /// Sticky edges: the clips keep their start (a head trim takes content
    /// off the front instead of moving the clip), and everything touching
    /// their moving ends follows, with linked partners kept in sync
    /// (original `Project.carried`). `edited` holds the edited clips' new
    /// states; the result holds every clip carried along.
    pub fn carried(&self, edited: &BTreeMap<ClipId, Clip>) -> BTreeMap<ClipId, Clip> {
        let touch = 0.5 / self.fps;
        let mut out: BTreeMap<ClipId, Clip> = BTreeMap::new();
        let mut queue: VecDeque<(TrackId, f64, f64)> = VecDeque::new();
        for (id, e) in edited {
            if let Some(o) = self.clip(*id) {
                queue.push_back((o.track_id, o.end(), e.end()));
            }
        }
        while let Some((track, old_end, new_end)) = queue.pop_front() {
            let shift = new_end - old_end;
            if shift.abs() <= 1e-9 || self.is_locked(track) {
                continue;
            }
            let following: Vec<Clip> = self
                .clips
                .iter()
                .filter(|c| c.track_id == track && c.start >= old_end - touch)
                .cloned()
                .collect();
            let Some(nearest) = following
                .iter()
                .map(|c| c.start)
                .fold(None, |acc: Option<f64>, v| {
                    Some(acc.map_or(v, |a| a.min(v)))
                })
            else {
                continue;
            };
            if following
                .iter()
                .any(|c| edited.contains_key(&c.id) && c.start <= nearest + 1e-9)
            {
                continue;
            }
            for c in following
                .iter()
                .filter(|c| !edited.contains_key(&c.id) && c.start <= nearest + 1e-9)
            {
                let touching = (c.start - old_end).abs() <= touch;
                let run_into = shift > 0.0 && c.start < new_end - 1e-9;
                if !(touching || run_into) {
                    continue;
                }
                let s = new_end - c.start;
                for id in self.linked(&[c.id]) {
                    if edited.contains_key(&id) {
                        continue;
                    }
                    let Some(base) = self.clip(id) else {
                        continue;
                    };
                    if let Some(already) = out.get(&id)
                        && already.start >= base.start + s - 1e-9
                    {
                        continue;
                    }
                    let old_clip_end = out.get(&id).map(Clip::end).unwrap_or_else(|| base.end());
                    let mut m = base.clone();
                    m.start += s;
                    out.insert(id, m.clone());
                    let base_end = self.clip(id).map(Clip::end).unwrap_or(old_clip_end);
                    queue.push_back((m.track_id, base_end, m.end()));
                }
            }
        }
        out
    }

    /// True when applying `changed` leaves nothing before zero and no two
    /// clips on a track overlapping (original `Project.fits`).
    pub fn fits(&self, changed: &BTreeMap<ClipId, Clip>) -> bool {
        if changed.values().any(|c| c.start < -1e-9) {
            return false;
        }
        let all: Vec<Clip> = self
            .clips
            .iter()
            .map(|c| changed.get(&c.id).cloned().unwrap_or_else(|| c.clone()))
            .collect();
        let mut by_track: BTreeMap<TrackId, Vec<&Clip>> = BTreeMap::new();
        for c in &all {
            by_track.entry(c.track_id).or_default().push(c);
        }
        for group in by_track.values_mut() {
            group.sort_by(|a, b| a.start.total_cmp(&b.start));
            for pair in group.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if (changed.contains_key(&a.id) || changed.contains_key(&b.id))
                    && a.end() > b.start + 1e-6
                {
                    return false;
                }
            }
        }
        true
    }

    /// Stationary clip edges that block `changed` from fitting without
    /// overlap (original `Project.trimBlockers`). `bool` is true for the
    /// blocker's right edge, false for its left.
    pub fn trim_blockers(&self, changed: &BTreeMap<ClipId, Clip>) -> Vec<(ClipId, bool)> {
        let mut blockers: Vec<(ClipId, bool)> = Vec::new();
        let mut seen: HashSet<ClipId> = HashSet::new();
        let all: Vec<Clip> = self
            .clips
            .iter()
            .map(|c| changed.get(&c.id).cloned().unwrap_or_else(|| c.clone()))
            .collect();
        let mut by_track: BTreeMap<TrackId, Vec<&Clip>> = BTreeMap::new();
        for c in &all {
            by_track.entry(c.track_id).or_default().push(c);
        }
        for group in by_track.values_mut() {
            group.sort_by(|a, b| a.start.total_cmp(&b.start));
            for pair in group.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if a.end() <= b.start + 1e-6 {
                    continue;
                }
                let (a_changed, b_changed) =
                    (changed.contains_key(&a.id), changed.contains_key(&b.id));
                if !a_changed {
                    if seen.insert(a.id) {
                        blockers.push((a.id, true));
                    }
                } else if !b_changed {
                    if seen.insert(b.id) {
                        blockers.push((b.id, false));
                    }
                } else {
                    if seen.insert(a.id) {
                        blockers.push((a.id, true));
                    }
                    if seen.insert(b.id) {
                        blockers.push((b.id, false));
                    }
                }
            }
        }
        blockers
    }

    /// Sticky trim of a group by `delta` on the same edge (original
    /// `TimelineCanvas.updateStickyTrim`): the clips keep their start on a
    /// head trim, neighbours ride along, and the move stops where something
    /// carried would overlap a stationary clip. Returns the delta actually
    /// applied.
    pub fn sticky_trim_group(
        &mut self,
        clip_ids: &[ClipId],
        head: bool,
        delta: f64,
    ) -> Result<f64, EditError> {
        if !delta.is_finite() {
            return Err(EditError::InvalidValue { what: "trim time" });
        }
        let mut ids: Vec<ClipId> = Vec::new();
        for id in clip_ids {
            if !ids.contains(id) {
                ids.push(*id);
            }
            if self.index_of(*id).is_none() {
                return Err(EditError::ClipNotFound(*id));
            }
        }
        if ids.is_empty() {
            return Ok(0.0);
        }
        let min_dur = self.min_clip_duration();
        let originals: Vec<Clip> = ids
            .iter()
            .filter_map(|id| self.clip(*id).cloned())
            .collect();
        let mut lo = f64::NEG_INFINITY;
        let mut hi = f64::INFINITY;
        for c in &originals {
            if head {
                if c.plays_source() {
                    lo = lo.max(-c.timeline_span(0.0, c.source_start));
                }
                hi = hi.min(c.duration - min_dur);
            } else {
                lo = lo.max(min_dur - c.duration);
                if let Some(limit) = self.source_limit(c) {
                    hi = hi.min(c.timeline_span(c.source_start, limit) - c.duration);
                }
            }
        }
        let mut desired = delta.max(lo).min(lo.max(hi));
        if desired == 0.0 || !desired.is_finite() {
            return Ok(0.0);
        }
        let result = |project: &Project, d: f64| -> BTreeMap<ClipId, Clip> {
            let mut edited: BTreeMap<ClipId, Clip> = BTreeMap::new();
            for c in &originals {
                let mut e = c.clone();
                if head {
                    let start = e.start;
                    e.trim_head_to(e.start + d);
                    e.start = start;
                } else {
                    let end = e.end();
                    e.trim_tail_to(end + d);
                }
                edited.insert(e.id, e);
            }
            let carried = project.carried(&edited);
            for (id, c) in carried {
                edited.entry(id).or_insert(c);
            }
            edited
        };
        let out = result(self, desired);
        if !self.fits(&out) {
            let mut ok = 0.0;
            let mut bad = desired;
            for _ in 0..24 {
                let mid = (ok + bad) / 2.0;
                if self.fits(&result(self, mid)) {
                    ok = mid;
                } else {
                    bad = mid;
                }
            }
            desired = ok;
        }
        let out = result(self, desired);
        for (id, c) in out {
            if let Some(index) = self.index_of(id) {
                self.clips[index] = c;
            }
        }
        Ok(desired)
    }

    // MARK: Freeze, duplicate, text, reverse

    /// Holds the frame at `at` for `hold` seconds: splits the clip (and its
    /// links) there, shifts what follows on those tracks along, and inserts
    /// a freeze frame (original `EditorModel.freezeFrame`). Returns the new
    /// clip's id.
    pub fn freeze_frame(
        &mut self,
        clip_id: ClipId,
        at: f64,
        hold: f64,
    ) -> Result<ClipId, EditError> {
        if !hold.is_finite() || hold <= 0.0 {
            return Err(EditError::InvalidValue {
                what: "freeze hold",
            });
        }
        if !at.is_finite() {
            return Err(EditError::InvalidValue {
                what: "freeze time",
            });
        }
        let t = self.snap_frame(at);
        let Some(c) = self.clip(clip_id).cloned() else {
            return Err(EditError::ClipNotFound(clip_id));
        };
        if c.kind != ClipKind::Video
            || c.is_freeze()
            || self.is_locked(c.track_id)
            || !(t >= c.start && t < c.end())
        {
            return Err(EditError::InvalidValue {
                what: "freeze frame target",
            });
        }
        let mut source = c.source_time_at(t);
        if c.plays_backwards()
            && let Some(length) = self
                .source_limit(&c)
                .or_else(|| self.asset_of(&c).map(|a| a.duration))
        {
            source = (length - source - 0.001).max(0.0);
        }
        let group = self.linked(&[c.id]);
        self.split_ids(&group, t);
        let tracks: HashSet<TrackId> = self
            .clips
            .iter()
            .filter(|clip| group.contains(&clip.id))
            .map(|clip| clip.track_id)
            .collect();
        let shifting_raw: Vec<ClipId> = self
            .clips
            .iter()
            .filter(|clip| tracks.contains(&clip.track_id) && clip.start >= t - 1e-6)
            .map(|clip| clip.id)
            .collect();
        let shifting = self.unlocked(&self.linked(&shifting_raw));
        for clip in &mut self.clips {
            if shifting.contains(&clip.id) {
                clip.start += hold;
            }
        }
        let mut freeze =
            crate::edit::new_clip(c.track_id, ClipKind::Video, c.asset_id, t, hold, None);
        freeze.freeze = Some(true);
        freeze.source_start = source;
        freeze.grade = c.grade.clone();
        freeze.transform = c.transform.clone();
        let freeze_id = freeze.id;
        self.clips.push(freeze);
        let mut keeping = shifting;
        keeping.push(freeze_id);
        self.resolve_overlaps(&keeping);
        Ok(freeze_id)
    }

    /// Fresh copies of clips placed at `offset` seconds later (original
    /// `placed`): new ids, links kept between the copies, copies landing on
    /// an open track of their kind when their track is gone or locked.
    ///
    /// Difference from the original: where the original falls back to a new
    /// placeholder track (`TrackToken.newVideo/Audio`, materialised on
    /// insert), this method reuses the first unlocked track of the kind and
    /// returns [`EditError::NoUnlockedTrack`] when every track of that kind
    /// is locked.
    pub fn placed_clips(&self, clips: &[Clip], offset: f64) -> Result<Vec<Clip>, EditError> {
        let mut links: HashMap<Uuid, Uuid> = HashMap::new();
        let mut out = Vec::with_capacity(clips.len());
        for original in clips {
            let mut c = original.clone();
            c.id = Uuid::new_v4();
            if let Some(link) = c.link_id {
                let mapped = *links.entry(link).or_insert_with(Uuid::new_v4);
                c.link_id = Some(mapped);
            }
            c.start += offset;
            let track_ok = self.track(c.track_id).is_some_and(|t| !t.locked)
                && self
                    .track(c.track_id)
                    .is_some_and(|t| t.kind == c.track_kind());
            if !track_ok {
                let kind = c.track_kind();
                let open = self.tracks_of(kind).iter().find(|t| !t.locked);
                match open {
                    Some(t) => c.track_id = t.id,
                    None => {
                        return Err(EditError::NoUnlockedTrack { kind });
                    }
                }
            }
            out.push(c);
        }
        Ok(out)
    }

    /// Copies the selection (and links) straight after it, on the same
    /// tracks (original `EditorModel.duplicateSelection`). Returns the ids
    /// of the copies; an empty selection returns an empty list.
    ///
    /// Like [`Project::placed_clips`], a copy whose track is locked or gone
    /// lands on the first unlocked track of its kind instead of the
    /// original's placeholder new track, and fails with
    /// [`EditError::NoUnlockedTrack`] if there is none.
    pub fn duplicate_clips(&mut self, ids: &[ClipId]) -> Result<Vec<ClipId>, EditError> {
        let targets = self.unlocked(&self.linked(ids));
        let originals: Vec<Clip> = self
            .clips
            .iter()
            .filter(|c| targets.contains(&c.id))
            .cloned()
            .collect();
        let Some(t0) = originals
            .iter()
            .map(|c| c.start)
            .fold(None, |a: Option<f64>, v| Some(a.map_or(v, |x| x.min(v))))
        else {
            return Ok(Vec::new());
        };
        let t1 = originals
            .iter()
            .map(Clip::end)
            .fold(f64::NEG_INFINITY, f64::max);
        let copies = self.placed_clips(&originals, t1 - t0)?;
        let new_ids: Vec<ClipId> = copies.iter().map(|c| c.id).collect();
        self.clips.extend(copies);
        self.resolve_overlaps(&new_ids);
        Ok(new_ids)
    }

    /// Adds a title at the playhead: the first free video spot from `at` for
    /// five seconds, or a new video track at `at` when every track is busy
    /// (original `EditorModel.addAtPlayhead(.text)`). Returns the clip id.
    pub fn add_text_clip(&mut self, at: f64) -> Result<ClipId, EditError> {
        if !at.is_finite() {
            return Err(EditError::InvalidValue { what: "text time" });
        }
        let duration = 5.0;
        let (track, start) = match self.first_free_video_spot(at, duration) {
            Some(spot) => spot,
            None => (self.add_track(TrackKind::Video), at),
        };
        let mut clip = crate::edit::new_clip(track, ClipKind::Text, None, start, duration, None);
        clip.text = TextStyle::default();
        let id = clip.id;
        self.clips.push(clip);
        self.resolve_overlaps(&[id]);
        Ok(id)
    }

    /// Adds a solid at the playhead, the same way as a title (original
    /// `EditorModel.addAtPlayhead(.solid)`).
    pub fn add_solid_clip(&mut self, at: f64) -> Result<ClipId, EditError> {
        if !at.is_finite() {
            return Err(EditError::InvalidValue { what: "solid time" });
        }
        let duration = 5.0;
        let (track, start) = match self.first_free_video_spot(at, duration) {
            Some(spot) => spot,
            None => (self.add_track(TrackKind::Video), at),
        };
        let clip = crate::edit::new_clip(track, ClipKind::Solid, None, start, duration, None);
        let id = clip.id;
        self.clips.push(clip);
        self.resolve_overlaps(&[id]);
        Ok(id)
    }

    /// Plays the selected clip (and its linked partners) backwards;
    /// reversing again plays it forwards (original `reverseSelection`).
    /// Returns the clips in the group.
    pub fn reverse_clips(&mut self, ids: &[ClipId]) -> Result<Vec<ClipId>, EditError> {
        let Some(c) = self
            .clips
            .iter()
            .find(|c| ids.contains(&c.id) && c.plays_source() && !self.is_locked(c.track_id))
            .cloned()
        else {
            return Ok(Vec::new());
        };
        let group = self.unlocked(&self.linked(&[c.id]));
        if c.reversed_from.is_some() {
            for clip in &mut self.clips {
                if !group.contains(&clip.id) {
                    continue;
                }
                let Some(from) = clip.reversed_from.clone() else {
                    continue;
                };
                clip.asset_id = Some(from.asset_id);
                clip.source_start = from.source_start;
                clip.reversed_from = None;
            }
            return Ok(group);
        }
        let backwards = !c.plays_backwards();
        for i in 0..self.clips.len() {
            if !group.contains(&self.clips[i].id)
                || !self.clips[i].plays_source()
                || self.clips[i].reversed_from.is_some()
            {
                continue;
            }
            let Some(length) = self.asset_of(&self.clips[i]).map(|a| a.duration) else {
                continue;
            };
            let m = self.clips[i].clone();
            let start = (length - (m.source_start + m.source_length())).max(0.0);
            self.clips[i].source_start = start;
            self.clips[i].ramp = m.ramp.as_ref().map(|r| r.mirrored(length));
            self.clips[i].reversed = if backwards { Some(true) } else { None };
        }
        Ok(group)
    }

    /// Marks a clip as reversed from an older reversed copy of its file
    /// (kept so re-reversing can restore the original; original
    /// `ReverseSource`).
    pub fn set_reversed_from(
        &mut self,
        clip_id: ClipId,
        from: ReverseSource,
    ) -> Result<(), EditError> {
        let index = self
            .index_of(clip_id)
            .ok_or(EditError::ClipNotFound(clip_id))?;
        self.clips[index].reversed_from = Some(from);
        Ok(())
    }

    // MARK: Transitions

    /// Sets (or with `None` removes) the transition into `clip_id` from the
    /// clip before it, making room in footage where there isn't enough
    /// (original `EditorModel.setTransition`).
    pub fn set_transition(
        &mut self,
        clip_id: ClipId,
        transition: Option<Transition>,
    ) -> Result<(), EditError> {
        let index = self
            .index_of(clip_id)
            .ok_or(EditError::ClipNotFound(clip_id))?;
        self.clips[index].transition_in = transition;
        self.make_room_for_transitions(&[clip_id]);
        Ok(())
    }

    /// The clip Add Dissolve picks: the selected cut nearest the playhead,
    /// either end of a selected clip, on an unlocked non-audio track
    /// (original `EditorModel.dissolveTarget`).
    pub fn dissolve_target(&self, playhead: f64, selection: &[ClipId]) -> Option<ClipId> {
        let cuts: Vec<&Clip> = self
            .clips
            .iter()
            .filter(|c| {
                c.kind != ClipKind::Audio
                    && !self.is_locked(c.track_id)
                    && self.previous_touching(c).is_some()
            })
            .collect();
        let selected: Vec<&Clip> = cuts
            .iter()
            .copied()
            .filter(|c| {
                selection.contains(&c.id)
                    || self
                        .previous_touching(c)
                        .is_some_and(|p| selection.contains(&p.id))
            })
            .collect();
        selected
            .into_iter()
            .min_by(|a, b| {
                (a.start - playhead)
                    .abs()
                    .total_cmp(&(b.start - playhead).abs())
            })
            .map(|c| c.id)
    }

    /// Final Cut's way of making room for a dissolve or wipe into a clip
    /// with too little unused footage on either side of the cut (original
    /// `Project.makeRoomForTransitions`).
    pub fn make_room_for_transitions(&mut self, ids: &[ClipId]) {
        let frame = 1.0 / self.fps;
        let mut sorted: Vec<ClipId> = ids
            .iter()
            .copied()
            .filter(|id| self.clip(*id).is_some())
            .collect();
        sorted.sort_by(|a, b| {
            let sa = self.clip(*a).map(|c| c.start).unwrap_or(0.0);
            let sb = self.clip(*b).map(|c| c.start).unwrap_or(0.0);
            sb.total_cmp(&sa)
        });
        for id in sorted {
            let Some(b) = self.clip(id).cloned() else {
                continue;
            };
            let Some(t) = b.transition_in.clone() else {
                continue;
            };
            if t.kind == TransitionKind::DipToBlack
                || !b.plays_source()
                || b.is_ramped()
                || self.is_locked(b.track_id)
            {
                continue;
            }
            let Some(a) = self.previous_touching(&b).cloned() else {
                continue;
            };
            let want = t.duration.min(a.duration).min(b.duration - frame);
            let head = self.head_room(&b);
            if want <= head.max(self.tail_room(&a)) + 1e-6 {
                continue;
            }
            let need = self.snap_frame(want - head);
            if need <= 1e-9 || b.duration - need < frame {
                continue;
            }
            let group = self.linked(&[b.id]);
            let old_end = b.end();
            for clip in &mut self.clips {
                if group.contains(&clip.id) && clip.plays_source() && !clip.is_ramped() {
                    let speed = clip.speed;
                    clip.source_start += need * speed;
                    clip.duration -= need;
                    clip.clamp_fades();
                }
            }
            self.pull_left(b.track_id, old_end, need);
        }
    }

    // MARK: Speed

    /// Changes playback speed of the given clips, keeping each one's source
    /// span (original `Project.setSpeed`).
    pub fn set_speed(&mut self, ids: &[ClipId], speed: f64, sticky: bool) -> Result<(), EditError> {
        if !speed.is_finite() || speed <= 0.0 {
            return Err(EditError::InvalidValue { what: "speed" });
        }
        let speed = speed.clamp(0.05, 100.0);
        self.retime(ids, sticky, |c| c.speed = speed);
        Ok(())
    }

    /// Sets the speed ramp drawn in the inspector on these clips (original
    /// `Project.setRamp`).
    #[allow(clippy::too_many_arguments)]
    pub fn set_ramp(
        &mut self,
        ids: &[ClipId],
        speed: f64,
        points: (f64, f64, f64, f64),
        start: f64,
        end: f64,
        sticky: bool,
    ) -> Result<(), EditError> {
        if !speed.is_finite() || speed <= 0.0 || !start.is_finite() || !end.is_finite() {
            return Err(EditError::InvalidValue { what: "ramp speed" });
        }
        let clamp = |v: f64| v.clamp(0.05, 100.0);
        let mid = clamp(speed);
        let (start, end) = (clamp(start), clamp(end));
        self.retime(ids, sticky, |c| {
            let s0 = c.source_start;
            let s1 = c.source_start + c.source_length();
            c.speed = mid;
            c.ramp = SpeedRamp::drawn(s0, s1, points, start, end, c.speed);
        });
        Ok(())
    }

    /// Changes how the given clips play, each keeping its footage so its
    /// length follows; changed clips on a track stay butted together, and
    /// anything overlapped is pushed later (original `Project.retime`).
    pub fn retime(&mut self, ids: &[ClipId], sticky: bool, change: impl Fn(&mut Clip)) {
        if sticky {
            let mut plain = self.clone();
            plain.retime_plain(ids, &change);
            let mut edited: BTreeMap<ClipId, Clip> = BTreeMap::new();
            for c in &plain.clips {
                if ids.contains(&c.id) {
                    edited.insert(c.id, c.clone());
                }
            }
            let carried = self.carried(&edited);
            for i in 0..self.clips.len() {
                let id = self.clips[i].id;
                if let Some(c) = edited.get(&id).or_else(|| carried.get(&id)) {
                    self.clips[i] = c.clone();
                }
            }
            return;
        }
        self.retime_plain(ids, &change);
    }

    fn retime_plain(&mut self, ids: &[ClipId], change: &impl Fn(&mut Clip)) {
        let fps = self.fps;
        let snap = move |t: f64| (t * fps).round() / fps;
        let min_frame = 1.0 / fps;
        let track_ids: Vec<TrackId> = self
            .video_tracks
            .iter()
            .chain(&self.audio_tracks)
            .map(|t| t.id)
            .collect();
        for track_id in track_ids {
            let mut order: Vec<usize> = (0..self.clips.len())
                .filter(|&i| self.clips[i].track_id == track_id)
                .collect();
            order.sort_by(|&a, &b| self.clips[a].start.total_cmp(&self.clips[b].start));
            if !order
                .iter()
                .any(|&i| ids.contains(&self.clips[i].id) && self.clips[i].plays_source())
            {
                continue;
            }
            let mut shift = 0.0;
            let mut prev_end = 0.0;
            for i in order {
                let mut c = self.clips[i].clone();
                if ids.contains(&c.id) && c.plays_source() {
                    let before = c.duration;
                    c.retime(snap, min_frame, |x| change(x));
                    if let Some(limit) = self.source_limit(&c)
                        && !c.is_ramped()
                        && c.source_start + c.source_length() > limit + 1e-6
                    {
                        c.duration = snap(c.timeline_span(c.source_start, limit)).max(min_frame);
                    }
                    c.start += shift;
                    shift += c.duration - before;
                } else if ids.contains(&c.id) {
                    c.start += shift;
                }
                c.start = c.start.max(prev_end);
                prev_end = c.end();
                self.clips[i] = c;
            }
        }
    }

    // MARK: Levels and captions

    /// The clip gains that bring each measured audio clip to the same typical
    /// level (original `EditorModel.levelGains`). `measured` holds
    /// `(clip id, envelope dB, peak dB)`; clips missing from it are left
    /// alone.
    pub fn level_gains(
        &self,
        measured: &[(ClipId, f64, f64)],
        match_output: bool,
    ) -> Vec<(ClipId, f64)> {
        struct Row {
            clip_id: ClipId,
            level: f64,
            peak: f64,
            track_gain: f64,
            clip_gain: f64,
        }
        let mut rows: Vec<Row> = Vec::new();
        for &(clip_id, level, peak) in measured {
            let Some(clip) = self.clip(clip_id) else {
                continue;
            };
            let track_gain = if match_output {
                self.track(clip.track_id).map(|t| t.gain_db).unwrap_or(0.0)
            } else {
                0.0
            };
            rows.push(Row {
                clip_id,
                level,
                peak,
                track_gain,
                clip_gain: clip.gain_db,
            });
        }
        if rows.is_empty() {
            return Vec::new();
        }
        let target = if match_output {
            let mut outputs: Vec<f64> = rows
                .iter()
                .map(|r| r.level + r.clip_gain + r.track_gain)
                .collect();
            outputs.sort_by(|a, b| a.total_cmp(b));
            let n = outputs.len();
            if n % 2 == 1 {
                outputs[n / 2]
            } else {
                (outputs[n / 2 - 1] + outputs[n / 2]) / 2.0
            }
        } else {
            -20.0
        };
        let mut gains: Vec<(ClipId, f64)> = Vec::with_capacity(rows.len());
        for r in rows {
            let mut g = target - r.level - r.track_gain;
            if match_output {
                g = g.min(-1.0 - r.peak - r.track_gain);
            }
            let rounded = (g * 10.0).round() / 10.0;
            gains.push((r.clip_id, rounded.clamp(-24.0, 12.0)));
        }
        gains
    }

    /// Sets clip gains in bulk (from [`Project::level_gains`]).
    pub fn set_audio_levels(&mut self, gains: &[(ClipId, f64)]) {
        for &(id, gain) in gains {
            if let Some(index) = self.index_of(id) {
                self.clips[index].gain_db = gain;
            }
        }
    }

    /// Turns captions on for these sound clips, making the caption track if
    /// there isn't one (original `Project.addCaptions`). Returns how many
    /// clips were marked.
    pub fn add_captions(&mut self, ids: &[ClipId]) -> usize {
        let targets: Vec<ClipId> = ids
            .iter()
            .copied()
            .filter(|id| {
                self.clip(*id)
                    .is_some_and(|c| c.kind == ClipKind::Audio && c.plays_source())
            })
            .collect();
        if targets.is_empty() {
            return 0;
        }
        if self.captions.is_none() {
            self.captions = Some(CaptionTrack::default());
        }
        for clip in &mut self.clips {
            if targets.contains(&clip.id) {
                clip.captioned = Some(true);
            }
        }
        targets.len()
    }

    /// Turns captions off for these clips; the track goes when nothing is
    /// captioned any more, and fixes for files no captioned clip uses go too
    /// (original `Project.removeCaptions`).
    pub fn remove_captions(&mut self, ids: &[ClipId]) {
        for clip in &mut self.clips {
            if ids.contains(&clip.id) {
                clip.captioned = None;
            }
        }
        if !self.clips.iter().any(|c| c.captioned == Some(true)) {
            self.remove_caption_track();
            return;
        }
        let still: HashSet<AssetId> = self
            .clips
            .iter()
            .filter(|c| c.captioned == Some(true))
            .filter_map(|c| c.asset_id)
            .collect();
        if let Some(fixes) = &mut self.caption_fixes {
            fixes.retain(|asset, _| still.contains(asset));
            if fixes.is_empty() {
                self.caption_fixes = None;
            }
        }
    }

    /// Removes the caption track, every clip's captions and every word fix
    /// (original `Project.removeCaptionTrack`).
    pub fn remove_caption_track(&mut self) {
        self.captions = None;
        self.caption_fixes = None;
        for clip in &mut self.clips {
            clip.captioned = None;
        }
    }

    /// Sets what a caption says (original `Project.setCaptionText`).
    pub fn set_caption_text(&mut self, block: &CaptionBlock, text: &str) {
        let new: Vec<&str> = text.split_whitespace().collect();
        let said = block.covered();
        let mut fixes: Vec<CaptionFix> = self
            .caption_fixes
            .as_ref()
            .and_then(|m| m.get(&block.asset_id))
            .cloned()
            .unwrap_or_default();
        let mut set = |source: f64, text: String, merged: bool| {
            fixes.retain(|f| (f.start - source).abs() >= 0.0005);
            fixes.push(CaptionFix {
                start: source,
                text,
                merged: if merged { Some(true) } else { None },
                other: BTreeMap::new(),
            });
        };
        if new.is_empty() {
            for source in &said {
                set(*source, String::new(), false);
            }
        } else if new.len() == said.len() {
            for (source, t) in said.iter().zip(new.iter()) {
                set(*source, (*t).to_owned(), false);
            }
        } else {
            let joined = new.join(" ");
            for (i, source) in said.iter().enumerate() {
                set(
                    *source,
                    if i == 0 {
                        joined.clone()
                    } else {
                        String::new()
                    },
                    i > 0,
                );
            }
        }
        fixes.sort_by(|a, b| a.start.total_cmp(&b.start));
        self.caption_fixes
            .get_or_insert_with(BTreeMap::new)
            .insert(block.asset_id, fixes);
    }
}

//! Read-only lookups on the project document, translated from the helpers on
//! the original `Project` (`Project.swift:663` onward).

use std::collections::BTreeMap;

use crate::AssetId;
use crate::ClipId;
use crate::TrackId;
use crate::effects::EqualizerSpan;
use crate::model::{Clip, ClipKind, Marker, MediaAsset, Track, TrackKind};
use crate::transition::{
    AudioCrossfade, FadeSpan, TransitionEdge, TransitionKind, TransitionPlan, TransitionSpan,
};

impl crate::Project {
    /// The last time any clip on any track ends; 0.0 with no clips
    /// (original `Project.duration`).
    pub fn duration(&self) -> f64 {
        self.clips.iter().fold(0.0, |end, clip| end.max(clip.end()))
    }

    /// The nearest frame boundary at or around `t`
    /// (original `Project.snapFrame`).
    pub fn snap_frame(&self, t: f64) -> f64 {
        (t * self.fps).round() / self.fps
    }

    /// The asset with this id (original `Project.asset`).
    pub fn asset(&self, id: crate::AssetId) -> Option<&MediaAsset> {
        self.assets.iter().find(|asset| asset.id == id)
    }

    /// The clip with this id, wherever it sits (original `Project.clip`).
    pub fn clip(&self, id: crate::ClipId) -> Option<&Clip> {
        self.clips.iter().find(|clip| clip.id == id)
    }

    /// The track with this id, video or audio (original `Project.track`).
    pub fn track(&self, id: crate::TrackId) -> Option<&Track> {
        self.video_tracks
            .iter()
            .find(|track| track.id == id)
            .or_else(|| self.audio_tracks.iter().find(|track| track.id == id))
    }

    /// Where the track sits in its own array (video bottom-up, audio
    /// top-down), with its kind (original `Project.trackIndex(_:kind:)`).
    pub fn track_index(&self, track_id: crate::TrackId) -> Option<(TrackKind, usize)> {
        if let Some(index) = self.video_tracks.iter().position(|t| t.id == track_id) {
            return Some((TrackKind::Video, index));
        }
        self.audio_tracks
            .iter()
            .position(|t| t.id == track_id)
            .map(|index| (TrackKind::Audio, index))
    }

    /// Whether the track is locked; a missing track is not locked
    /// (original `Project.isLocked`).
    pub fn is_locked(&self, track_id: crate::TrackId) -> bool {
        self.track(track_id).is_some_and(|track| track.locked)
    }

    /// Whether an audio track is heard, taking mute and solo into account:
    /// a muted track is silent, and while any track is soloed only soloed
    /// tracks are heard (original `Project.isAudible`,
    /// `Project.swift:655–660`).
    pub fn is_audible(&self, track: &Track) -> bool {
        if track.muted {
            return false;
        }
        !self.audio_tracks.iter().any(|t| t.solo) || track.solo
    }

    /// The clips on a track, earliest first (ties keep document order).
    pub fn clips_on(&self, track_id: crate::TrackId) -> Vec<&Clip> {
        let mut on = self
            .clips
            .iter()
            .filter(|clip| clip.track_id == track_id)
            .collect::<Vec<_>>();
        on.sort_by(|a, b| {
            a.start
                .partial_cmp(&b.start)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        on
    }

    /// The clip on the track covering time `t` (`start <= t < end`), the
    /// later one when two overlap.
    pub fn clip_at(&self, track_id: crate::TrackId, t: f64) -> Option<&Clip> {
        self.clips
            .iter()
            .filter(|clip| clip.track_id == track_id && clip.start <= t && t < clip.end())
            .max_by(|a, b| {
                a.start
                    .partial_cmp(&b.start)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    }

    /// When the last clip on the track ends; 0.0 when the track is empty.
    pub fn end_of_track(&self, track_id: crate::TrackId) -> f64 {
        self.clips_on(track_id)
            .iter()
            .fold(0.0, |end, clip| end.max(clip.end()))
    }

    /// The markers in the order they were added; none reads as empty.
    pub fn markers(&self) -> &[Marker] {
        self.markers.as_deref().unwrap_or(&[])
    }
}

impl crate::Project {
    /// Every clip edge (plus zero, markers and the in/out points) that
    /// things can snap to, excluding the clips moving themselves (original
    /// `Project.snapTargets`).
    pub fn snap_targets(&self, excluding: &[ClipId]) -> Vec<f64> {
        let mut out = vec![0.0];
        out.extend(self.markers().iter().map(|m| m.time));
        if let Some(i) = self.in_point {
            out.push(i);
        }
        if let Some(o) = self.out_point {
            out.push(o);
        }
        for c in &self.clips {
            if excluding.contains(&c.id) {
                continue;
            }
            out.push(c.start);
            out.push(c.end());
        }
        out
    }

    /// The in/out range, if one is set and longer than a frame
    /// (original `Project.playRange`).
    pub fn play_range(&self) -> Option<(f64, f64)> {
        if self.in_point.is_none() && self.out_point.is_none() {
            return None;
        }
        let a = self.in_point.unwrap_or(0.0);
        let b = self.out_point.unwrap_or_else(|| self.duration());
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        if hi - lo >= 1.0 / self.fps {
            Some((lo, hi))
        } else {
            None
        }
    }

    /// Just the in/out range, moved to start at zero: clips are cut at its
    /// edges and anything outside goes (original `Project.cropped(to:)`).
    pub fn cropped(&self, range: (f64, f64)) -> crate::Project {
        let mut p = self.clone();
        let all: Vec<ClipId> = p.clips.iter().map(|c| c.id).collect();
        p.split_ids(&all, range.0);
        let all2: Vec<ClipId> = p.clips.iter().map(|c| c.id).collect();
        p.split_ids(&all2, range.1);
        p.clips
            .retain(|c| !(c.end() <= range.0 + 1e-6 || c.start >= range.1 - 1e-6));
        for c in &mut p.clips {
            c.start -= range.0;
        }
        p.markers = p.markers.map(|markers| {
            markers
                .into_iter()
                .filter(|m| m.time >= range.0 && m.time <= range.1)
                .map(|mut m| {
                    m.time -= range.0;
                    m
                })
                .collect()
        });
        p.in_point = None;
        p.out_point = None;
        p
    }

    /// Sorted, de-duplicated edit points for playhead jumping (original
    /// `Project.editPoints`).
    pub fn edit_points(&self) -> Vec<f64> {
        let mut set: Vec<f64> = vec![0.0];
        for c in &self.clips {
            set.push(c.start);
            set.push(c.end());
        }
        for m in self.markers() {
            set.push(m.time);
        }
        set.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        set.dedup_by(|a, b| (*a - *b).abs() <= 1e-12);
        set
    }

    /// The first unlocked video track (bottom-up) that is empty across a
    /// range (original `Project.freeTrack`).
    pub fn free_track(&self, kind: TrackKind, start: f64, duration: f64) -> Option<TrackId> {
        let tracks = match kind {
            TrackKind::Video => &self.video_tracks,
            TrackKind::Audio => &self.audio_tracks,
        };
        for t in tracks.iter().filter(|t| !t.locked) {
            let busy = self.clips.iter().any(|c| {
                c.track_id == t.id && c.start < start + duration - 1e-6 && c.end() > start + 1e-6
            });
            if !busy {
                return Some(t.id);
            }
        }
        None
    }

    /// The earliest place at or after `time` where a clip of this length fits
    /// on an open video track, preferring lower tracks when equally early
    /// (original `Project.firstFreeVideoSpot`).
    pub fn first_free_video_spot(&self, from: f64, duration: f64) -> Option<(TrackId, f64)> {
        let mut best: Option<(TrackId, f64)> = None;
        for t in self.video_tracks.iter().filter(|t| !t.locked) {
            let mut here: Vec<&Clip> = self.clips.iter().filter(|c| c.track_id == t.id).collect();
            here.sort_by(|a, b| a.start.total_cmp(&b.start));
            let mut candidates: Vec<f64> = vec![from];
            candidates.extend(here.iter().map(|c| c.end()).filter(|e| *e > from));
            candidates.sort_by(|a, b| a.total_cmp(b));
            for start in candidates {
                let busy = here
                    .iter()
                    .any(|c| c.start < start + duration - 1e-6 && c.end() > start + 1e-6);
                if !busy {
                    if best.is_none_or(|(_, s)| start < s - 1e-9) {
                        best = Some((t.id, start));
                    }
                    break;
                }
            }
        }
        best
    }

    /// The clip ending where this one starts, on the same track
    /// (original `Project.previous(touching:)`).
    pub fn previous_touching<'a>(&'a self, clip: &Clip) -> Option<&'a Clip> {
        let tol = 0.5 / self.fps;
        self.clips.iter().find(|c| {
            c.id != clip.id
                && c.track_id == clip.track_id
                && c.kind != ClipKind::Audio
                && (c.end() - clip.start).abs() <= tol
        })
    }

    /// The clip starting where this one ends, on the same track
    /// (original `Project.next(touching:)`).
    pub fn next_touching<'a>(&'a self, clip: &Clip) -> Option<&'a Clip> {
        let tol = 0.5 / self.fps;
        self.clips.iter().find(|c| {
            c.id != clip.id
                && c.track_id == clip.track_id
                && c.kind != ClipKind::Audio
                && (c.start - clip.end()).abs() <= tol
        })
    }

    /// The source duration limit of a clip that plays through its footage
    /// (original `Project.sourceLimit`).
    pub fn source_limit(&self, clip: &Clip) -> Option<f64> {
        if !clip.plays_source() {
            return None;
        }
        clip.asset_id
            .and_then(|id| self.asset(id))
            .map(|a| a.duration)
    }

    /// Unused media before a clip's in point, in timeline seconds
    /// (original `headRoom`).
    pub fn head_room(&self, clip: &Clip) -> f64 {
        if clip.plays_source() {
            clip.timeline_span(0.0, clip.source_start)
        } else {
            f64::INFINITY
        }
    }

    /// Unused media after a clip's out point, in timeline seconds
    /// (original `tailRoom`).
    pub fn tail_room(&self, clip: &Clip) -> f64 {
        match (clip.plays_source(), self.source_limit(clip)) {
            (true, Some(limit)) => {
                (clip.timeline_span(clip.source_start + clip.source_length(), limit)).max(0.0)
            }
            _ => f64::INFINITY,
        }
    }

    /// Where the transition into `b` from `a` sits
    /// (original `Project.transitionSpan`).
    pub fn transition_span(&self, a: &Clip, b: &Clip) -> Option<TransitionSpan> {
        let t = b.transition_in.as_ref()?;
        if b.kind == ClipKind::Audio || a.kind == ClipKind::Audio {
            return None;
        }
        let cut = b.start;
        let frame = 1.0 / self.fps;
        if t.kind == TransitionKind::DipToBlack {
            let d = t.duration.min(2.0 * a.duration).min(2.0 * b.duration);
            return if d >= frame {
                Some(TransitionSpan {
                    start: cut - d / 2.0,
                    end: cut + d / 2.0,
                    from_head: false,
                })
            } else {
                None
            };
        }
        let want = t.duration.min(a.duration).min(b.duration);
        let head = self.head_room(b);
        let tail = self.tail_room(a);
        if head >= want {
            return Some(TransitionSpan {
                start: cut - want,
                end: cut,
                from_head: true,
            });
        }
        if tail >= want {
            return Some(TransitionSpan {
                start: cut,
                end: cut + want,
                from_head: false,
            });
        }
        let d = head.max(tail);
        if d.is_nan() || d < frame {
            return None;
        }
        Some(if head >= tail {
            TransitionSpan {
                start: cut - d,
                end: cut,
                from_head: true,
            }
        } else {
            TransitionSpan {
                start: cut,
                end: cut + d,
                from_head: false,
            }
        })
    }

    /// How transitions on either side of a clip change the way it's drawn
    /// (original `Project.transitionPlan(_:)`).
    pub fn transition_plan(&self, clip: &Clip) -> TransitionPlan {
        if clip.kind == ClipKind::Audio {
            return TransitionPlan::default();
        }
        let prev = self.previous_touching(clip);
        let next = self.next_touching(clip);
        self.transition_plan_between(clip, prev, next)
    }

    /// The same with the neighbours already in hand
    /// (original `transitionPlan(_:previous:next:)`).
    pub fn transition_plan_between(
        &self,
        clip: &Clip,
        prev: Option<&Clip>,
        next: Option<&Clip>,
    ) -> TransitionPlan {
        let mut plan = TransitionPlan::default();
        if clip.kind == ClipKind::Audio {
            return plan;
        }
        if let Some(a) = prev
            && let Some(span) = self.transition_span(a, clip)
            && let Some(kind) = clip.transition_in.as_ref().map(|t| t.kind)
        {
            if kind == TransitionKind::DipToBlack {
                plan.reveal = Some(TransitionEdge {
                    start: clip.start,
                    end: span.end,
                    kind,
                });
            } else {
                plan.reveal = Some(TransitionEdge {
                    start: span.start,
                    end: span.end,
                    kind,
                });
                if span.from_head {
                    plan.lead_in = clip.start - span.start;
                }
            }
        }
        if let Some(b) = next
            && let Some(span) = self.transition_span(clip, b)
            && let Some(kind) = b.transition_in.as_ref().map(|t| t.kind)
        {
            if kind == TransitionKind::DipToBlack {
                plan.conceal = Some(TransitionEdge {
                    start: span.start,
                    end: clip.end(),
                    kind,
                });
            } else if !span.from_head {
                plan.tail_out = span.end - clip.end();
            }
        }
        plan
    }

    /// How a video transition reaches the sound attached to its clips
    /// (original `Project.audioCrossfade`).
    pub fn audio_crossfade(&self, clip: &Clip) -> AudioCrossfade {
        let mut x = AudioCrossfade::default();
        if clip.kind != ClipKind::Audio
            || clip.link_id.is_none()
            || clip.is_ramped()
            || clip.plays_backwards()
            || !clip.plays_source()
        {
            return x;
        }
        let link = clip.link_id.expect("checked above");
        let tol = 0.5 / self.fps;
        let picture = self
            .clips
            .iter()
            .find(|c| c.link_id == Some(link) && c.kind == ClipKind::Video);
        let Some(v) = picture else {
            return x;
        };
        let sound_of = |target: &Clip| -> Option<&Clip> {
            let target_link = target.link_id?;
            self.clips.iter().find(|c| {
                c.link_id == Some(target_link)
                    && c.kind == ClipKind::Audio
                    && c.track_id == clip.track_id
            })
        };
        // Coming in.
        if (v.start - clip.start).abs() <= tol
            && let Some(a) = self.previous_touching(v)
            && let Some(a_sound) = sound_of(a)
            && (a_sound.end() - clip.start).abs() <= tol
            && !a_sound.is_ramped()
            && let Some(span) = self.transition_span(a, v)
            && let Some(kind) = v.transition_in.as_ref().map(|t| t.kind)
        {
            if kind == TransitionKind::DipToBlack {
                x.fade_in = Some(FadeSpan {
                    start: clip.start,
                    end: span.end.min(clip.end()),
                    power: false,
                });
            } else {
                let lead = if span.from_head {
                    (v.start - span.start).min(self.head_room(clip))
                } else {
                    0.0
                };
                x.lead_in = lead.max(0.0);
                x.fade_in = Some(FadeSpan {
                    start: clip.start - x.lead_in,
                    end: span.end.min(clip.end()),
                    power: true,
                });
            }
        }
        // Going out.
        if (v.end() - clip.end()).abs() <= tol
            && let Some(b) = self.next_touching(v)
            && let Some(b_sound) = sound_of(b)
            && (b_sound.start - clip.end()).abs() <= tol
            && !b_sound.is_ramped()
            && let Some(span) = self.transition_span(v, b)
            && let Some(kind) = b.transition_in.as_ref().map(|t| t.kind)
        {
            if kind == TransitionKind::DipToBlack {
                x.fade_out = Some(FadeSpan {
                    start: span.start.max(clip.start),
                    end: clip.end(),
                    power: false,
                });
            } else {
                let tail = if span.from_head {
                    0.0
                } else {
                    (span.end - v.end()).min(self.tail_room(clip))
                };
                x.tail_out = tail.max(0.0);
                x.fade_out = Some(FadeSpan {
                    start: span.start.max(clip.start),
                    end: clip.end() + x.tail_out,
                    power: true,
                });
            }
        }
        x
    }

    /// The equalizers that change the sound, by audio track, in timeline
    /// order (original `Project.equalizerSpans`).
    pub fn equalizer_spans(&self) -> BTreeMap<TrackId, Vec<EqualizerSpan>> {
        let mut out: BTreeMap<TrackId, Vec<EqualizerSpan>> = BTreeMap::new();
        for clip in &self.clips {
            if clip.kind != ClipKind::Audio {
                continue;
            }
            if let Some(eq) = &clip.eq
                && eq.active()
            {
                out.entry(clip.track_id).or_default().push(EqualizerSpan {
                    start: clip.start,
                    end: clip.end(),
                    eq: eq.clone(),
                });
            }
        }
        for spans in out.values_mut() {
            spans.sort_by(|a, b| a.start.total_cmp(&b.start));
        }
        out
    }

    /// Clips whose speech is captioned (original `Project.captionedClips`):
    /// sound clips that play their source forwards.
    pub fn captioned_clips(&self) -> Vec<&Clip> {
        if self.captions.is_none() {
            return Vec::new();
        }
        self.clips
            .iter()
            .filter(|c| {
                c.captioned == Some(true)
                    && c.kind == ClipKind::Audio
                    && c.plays_source()
                    && !c.plays_backwards()
            })
            .collect()
    }

    /// The sound clips that captioning `ids` means: each one's own sound or
    /// its linked sound (original `Project.captionTargets`).
    pub fn caption_targets(&self, ids: &[ClipId]) -> Vec<ClipId> {
        let group = self.linked(ids);
        self.clips
            .iter()
            .filter(|c| group.contains(&c.id) && c.kind == ClipKind::Audio && c.plays_source())
            .map(|c| c.id)
            .collect()
    }

    /// With nothing picked: the sound of clips from video files and of any
    /// track something ducks under (original `Project.defaultCaptionTargets`).
    pub fn default_caption_targets(&self) -> Vec<ClipId> {
        let voices: Vec<TrackId> = self
            .audio_tracks
            .iter()
            .filter_map(|t| t.duck_under)
            .collect();
        self.clips
            .iter()
            .filter(|c| {
                if c.kind != ClipKind::Audio || !c.plays_source() {
                    return false;
                }
                let Some(asset) = c.asset_id.and_then(|id| self.asset(id)) else {
                    return false;
                };
                asset.kind == crate::model::MediaKind::Video || voices.contains(&c.track_id)
            })
            .map(|c| c.id)
            .collect()
    }

    /// The empty stretch on a track around a time; `None` if the time is on
    /// a clip or past the last one (original `Project.gap`).
    pub fn gap_on(&self, track: TrackId, t: f64) -> Option<(f64, f64)> {
        let here: Vec<&Clip> = self.clips.iter().filter(|c| c.track_id == track).collect();
        if here.iter().any(|c| t >= c.start && t < c.end()) {
            return None;
        }
        let before = here
            .iter()
            .filter(|c| c.end() <= t + 1e-9)
            .map(|c| c.end())
            .fold(0.0_f64, f64::max);
        let after = here
            .iter()
            .filter(|c| c.start >= t - 1e-9)
            .map(|c| c.start)
            .fold(f64::INFINITY, f64::min);
        if after.is_finite() && after - before > 1e-6 {
            Some((before, after))
        } else {
            None
        }
    }

    /// What the timeline calls a clip (original `Project.name(of:)`).
    pub fn clip_name(&self, clip: &Clip) -> String {
        match clip.kind {
            ClipKind::Text => {
                let s = clip.text.string.replace('\n', " ");
                if s.is_empty() { "Text".to_owned() } else { s }
            }
            ClipKind::Solid => "Solid".to_owned(),
            _ => clip
                .asset_id
                .and_then(|id| self.asset(id))
                .map(|a| a.name.clone())
                .unwrap_or_else(|| "Missing".to_owned()),
        }
    }

    /// The markers in time order (original `Project.markerList`).
    pub fn marker_list(&self) -> Vec<&Marker> {
        let mut list: Vec<&Marker> = self.markers().iter().collect();
        list.sort_by(|a, b| a.time.total_cmp(&b.time));
        list
    }

    /// The asset id of a clip's footage, if any.
    pub fn asset_of(&self, clip: &Clip) -> Option<&MediaAsset> {
        clip.asset_id.and_then(|id: AssetId| self.asset(id))
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use crate::Project;
    use crate::model::{Clip, ClipKind, Track, TrackKind};

    fn clip_on(track: &Track, start: f64, duration: f64, kind: ClipKind) -> Clip {
        Clip {
            id: Uuid::new_v4(),
            track_id: track.id,
            kind,
            asset_id: None,
            start,
            duration,
            ..Clip::default()
        }
    }

    fn project_with_clips() -> (Project, Vec<Track>) {
        let mut project = Project::new(1920, 1080, 30.0);
        let v1 = project.video_tracks[0].clone();
        let a1 = project.audio_tracks[0].clone();
        let a2 = project.audio_tracks[1].clone();
        project.clips.push(clip_on(&v1, 2.0, 3.0, ClipKind::Video));
        project.clips.push(clip_on(&v1, 6.0, 2.0, ClipKind::Video));
        project.clips.push(clip_on(&a1, 0.0, 4.0, ClipKind::Audio));
        (project, vec![v1, a1, a2])
    }

    #[test]
    fn duration_is_the_latest_clip_end() {
        let (project, _) = project_with_clips();
        assert_eq!(project.duration(), 8.0);
    }

    #[test]
    fn snap_frame_rounds_to_the_frame_grid() {
        let (project, _) = project_with_clips();
        assert_eq!(project.snap_frame(0.51), 0.5);
        assert_eq!(project.snap_frame(0.49), 0.5);
    }

    #[test]
    fn track_index_reports_each_array_position() {
        let (project, tracks) = project_with_clips();
        assert_eq!(
            project.track_index(tracks[0].id),
            Some((TrackKind::Video, 0))
        );
        assert_eq!(
            project.track_index(tracks[1].id),
            Some((TrackKind::Audio, 0))
        );
        assert_eq!(
            project.track_index(tracks[2].id),
            Some((TrackKind::Audio, 1))
        );
        assert_eq!(project.track_index(Uuid::new_v4()), None);
    }

    #[test]
    fn clip_at_takes_the_clip_covering_the_time() {
        let (project, tracks) = project_with_clips();
        let v1 = tracks[0].id;
        assert_eq!(project.clip_at(v1, 2.5).map(|c| c.start), Some(2.0));
        assert_eq!(project.clip_at(v1, 5.5), None, "inside the gap");
        assert_eq!(project.clip_at(v1, 2.0).map(|c| c.start), Some(2.0));
        assert_eq!(
            project.clip_at(v1, 5.0),
            None,
            "end of the clip is the next clip's start"
        );
    }

    #[test]
    fn end_of_track_and_clips_on_are_sorted() {
        let (project, tracks) = project_with_clips();
        let v1 = tracks[0].id;
        let on = project.clips_on(v1);
        assert_eq!(on.len(), 2);
        assert!(on[0].start < on[1].start);
        assert_eq!(project.end_of_track(v1), 8.0);
        assert_eq!(project.end_of_track(tracks[2].id), 0.0);
    }

    #[test]
    fn is_audible_follows_mute_and_solo() {
        let (mut project, tracks) = project_with_clips();
        let a1 = tracks[1].id;
        let a2 = tracks[2].id;
        let a1_track = project.track(a1).expect("track").clone();
        assert!(project.is_audible(&a1_track));
        project.set_muted(a1, true).expect("mute");
        let a1_track = project.track(a1).expect("track").clone();
        assert!(!project.is_audible(&a1_track));
        project.set_muted(a1, false).expect("unmute");
        project.set_solo(a2, true).expect("solo");
        let a1_track = project.track(a1).expect("track").clone();
        let a2_track = project.track(a2).expect("track").clone();
        assert!(
            !project.is_audible(&a1_track),
            "a solo elsewhere mutes the rest"
        );
        assert!(project.is_audible(&a2_track));
    }
}

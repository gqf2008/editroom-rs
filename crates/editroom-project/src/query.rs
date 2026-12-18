//! Read-only lookups on the project document, translated from the helpers on
//! the original `Project` (`Project.swift:663` onward).

use crate::model::{Clip, Marker, MediaAsset, Track, TrackKind};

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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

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
            source_start: 0.0,
            speed: 1.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            link_id: None,
            other: BTreeMap::new(),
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

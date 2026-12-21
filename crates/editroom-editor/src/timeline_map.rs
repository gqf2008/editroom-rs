//! Plain data for a timeline view to draw from, and the player's timeline.
//!
//! [`snapshot`] reads a [`Project`] into owned rows — no borrow on the
//! editor outlives the call, so a view can hold the snapshot while it keeps
//! calling `&mut` methods such as `request_filmstrip`. Track and clip
//! conventions follow the original (`TimelineLayout.swift`,
//! `TimelineCanvas.swift`): video tracks are drawn top-down from the
//! highest (Vn) to V1, audio tracks below them top-down from A1, and a
//! clip's rectangle is `start` to `start + duration` on its track's row.
//!
//! [`media_timeline`] flattens the same project into what the playback
//! engine consumes (`editroom_media::Timeline`).

use std::path::PathBuf;
use std::time::Duration;

use editroom_media::{ClipMedia, Timeline, TimelineClip};
use editroom_project::{AssetId, ClipId, ClipKind, MarkerTint, Project, TrackId, TrackKind};

use crate::MarkerId;

/// Everything a timeline view draws, in display order.
#[derive(Clone, Debug, PartialEq)]
pub struct TimelineSnapshot {
    /// The project's frame rate: times snap to it and the ruler counts frames.
    pub fps: f64,
    /// When the last clip ends; 0.0 with no clips (`Project::duration`).
    pub duration: f64,
    /// The frame the viewer shows, in pixels.
    pub width: u32,
    pub height: u32,
    /// The tracks top to bottom: Vn … V1, then A1 … An.
    pub tracks: Vec<TrackRow>,
    /// The clips in document order — the order they were added in, which is
    /// also the order they are drawn in (the later one covers the earlier).
    pub clips: Vec<ClipRow>,
    /// The markers in the order they were added.
    pub markers: Vec<MarkerRow>,
    /// The in and out points (`Project::inPoint` / `outPoint`).
    pub in_point: Option<f64>,
    pub out_point: Option<f64>,
    /// Whether the project has a caption track (`Project.captions`): the
    /// timeline draws the C1 row above the video tracks when it does
    /// (`TimelineLayout.captionY`, `TimelineLayout.swift:25–43`).
    pub captions: bool,
}

/// One track's header and row.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackRow {
    pub id: TrackId,
    pub kind: TrackKind,
    /// Where the track sits in its own array: 0 is V1 for a video track,
    /// 0 is A1 for an audio track (the number the header shows).
    pub index: usize,
    /// What the person calls the track; empty when unnamed.
    pub name: String,
    pub hidden: bool,
    pub muted: bool,
    pub solo: bool,
    pub locked: bool,
    /// The track's gain in dB (audio).
    pub gain_db: f64,
}

/// One clip as the timeline draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipRow {
    pub id: ClipId,
    /// The row it sits on (`TimelineSnapshot::tracks`).
    pub track: TrackId,
    pub kind: ClipKind,
    /// The library item it plays; `None` for a solid or a title.
    pub asset: Option<AssetId>,
    /// Where it starts on the timeline, in seconds.
    pub start: f64,
    /// How long it runs, in seconds.
    pub duration: f64,
    /// Where its footage begins in the source, in seconds.
    pub source_start: f64,
    pub speed: f64,
    /// The library item's name (the original draws the media name); empty
    /// for a clip without media.
    pub name: String,
    /// Linked to a clip of the other kind (video with its own sound), so
    /// edits hit both. The same as `link.is_some()`.
    pub linked: bool,
    /// The link's id: every clip of one linked pair (or group) carries the
    /// same value; `None` when the clip is linked to nothing. `linked` is
    /// `link.is_some()` — the selection and trim rules group by this value,
    /// the way `Project.linked` (`Project.swift:718`) does.
    pub link: Option<ClipId>,
    /// Whether the clip is a freeze frame (`Clip.isFreeze`, `Project.swift:215`):
    /// it shows one frame, so it does not play through its source even though
    /// its kind is video or audio. Read from the unmodelled flag in `other`.
    pub frozen: bool,
    /// How long the clip's source runs, in seconds, when the clip plays
    /// through its footage (original `Project.sourceLimit`, `Project.swift:724`):
    /// the library item's duration. `None` for a clip that plays no source
    /// (an image, solid or title, or a freeze frame) and for one whose
    /// library item is missing. `interaction::TrimDrag` limits a tail trim
    /// by it.
    pub source_limit: Option<f64>,
    pub fade_in: f64,
    pub fade_out: f64,
    /// The clip's gain in dB.
    pub gain_db: f64,
}

impl ClipRow {
    /// When the clip ends on the timeline.
    pub fn end(&self) -> f64 {
        self.start + self.duration
    }
}

/// One marker.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkerRow {
    pub id: MarkerId,
    pub time: f64,
    pub name: String,
    pub tint: MarkerTint,
}

/// Whether the clip is a freeze frame (`Clip.isFreeze`, `Project.swift:215`).
/// The one definition both `snapshot` and the command table read.
pub(crate) fn is_freeze(clip: &editroom_project::Clip) -> bool {
    clip.is_freeze()
}

/// Reads a project into drawing data. Cheap enough to redo on every change:
/// a view rebuilds it when [`crate::Editor::revision`] moves.
pub fn snapshot(project: &Project) -> TimelineSnapshot {
    // Video tracks run bottom-up in the document (index 0 is V1) and are
    // drawn top-down from the highest: reverse them.
    let tracks = project
        .video_tracks
        .iter()
        .enumerate()
        .rev()
        .chain(project.audio_tracks.iter().enumerate())
        .map(|(index, track)| TrackRow {
            id: track.id,
            kind: track.kind,
            index,
            name: track.name.clone().unwrap_or_default(),
            hidden: track.hidden,
            muted: track.muted,
            solo: track.solo,
            locked: track.locked,
            gain_db: track.gain_db,
        })
        .collect();
    let clips = project
        .clips
        .iter()
        .map(|clip| ClipRow {
            id: clip.id,
            track: clip.track_id,
            kind: clip.kind,
            asset: clip.asset_id,
            start: clip.start,
            duration: clip.duration,
            source_start: clip.source_start,
            speed: clip.speed,
            name: clip
                .asset_id
                .and_then(|id| project.asset(id))
                .map(|asset| asset.name.clone())
                .unwrap_or_default(),
            linked: clip.link_id.is_some(),
            link: clip.link_id,
            frozen: is_freeze(clip),
            source_limit: {
                if clip.kind.uses_source() && !is_freeze(clip) {
                    clip.asset_id
                        .and_then(|id| project.asset(id))
                        .map(|asset| asset.duration)
                } else {
                    None
                }
            },
            fade_in: clip.fade_in,
            fade_out: clip.fade_out,
            gain_db: clip.gain_db,
        })
        .collect();
    let markers = project
        .markers()
        .iter()
        .map(|marker| MarkerRow {
            id: marker.id,
            time: marker.time,
            name: marker.name.clone(),
            tint: marker.tint,
        })
        .collect();
    TimelineSnapshot {
        fps: project.fps,
        duration: project.duration(),
        width: project.width,
        height: project.height,
        tracks,
        clips,
        markers,
        in_point: project.in_point,
        out_point: project.out_point,
        captions: project.captions.is_some(),
    }
}

/// Flattens the project into what the playback engine plays.
///
/// - **Video**: every video clip on a visible video track, in stacking order
///   (V1's clips first, then V2's, …), each at its timeline time and source
///   time. Image, solid and title clips are not in it yet — they need the
///   compositor.
/// - **Audio**: every audio clip on any audio track, with its gain (the
///   clip's and the track's, in dB, as a linear factor) and whether the track
///   is audible right now (`Project::is_audible`: mute and solo).
///
/// A clip whose library item is missing is left out: there is nothing to
/// open for it. Ids are the clips' UUIDs in their hyphenated form.
pub fn media_timeline(project: &Project) -> Timeline {
    let mut timeline = Timeline {
        fps: project.fps,
        ..Timeline::default()
    };
    for track in &project.video_tracks {
        if track.hidden {
            continue;
        }
        for clip in project.clips.iter() {
            if clip.track_id != track.id || clip.kind != ClipKind::Video {
                continue;
            }
            let Some(path) = clip.asset_id.and_then(|id| project.asset(id)) else {
                continue;
            };
            timeline.video.push(TimelineClip {
                id: clip.id.to_string(),
                kind: ClipMedia::Video,
                path: PathBuf::from(path.url()),
                start: secs(clip.start),
                duration: secs(clip.duration),
                source_start: secs(clip.source_start),
                speed: clip.speed,
                gain: 1.0,
                audible: true,
            });
        }
    }
    for track in &project.audio_tracks {
        let audible = project.is_audible(track);
        for clip in project.clips.iter() {
            if clip.track_id != track.id || clip.kind != ClipKind::Audio {
                continue;
            }
            let Some(path) = clip.asset_id.and_then(|id| project.asset(id)) else {
                continue;
            };
            timeline.audio.push(TimelineClip {
                id: clip.id.to_string(),
                kind: ClipMedia::Audio,
                path: PathBuf::from(path.url()),
                start: secs(clip.start),
                duration: secs(clip.duration),
                source_start: secs(clip.source_start),
                speed: clip.speed,
                gain: db_to_linear(clip.gain_db + track.gain_db),
                audible,
            });
        }
    }
    timeline
}

fn secs(seconds: f64) -> Duration {
    Duration::try_from_secs_f64(seconds.max(0.0)).unwrap_or(Duration::ZERO)
}

/// dB to a linear factor: 0 dB is 1.0, −20 dB is 0.1.
fn db_to_linear(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

#[cfg(test)]
mod tests {
    use editroom_project::{MediaKind, Project};

    use super::*;

    /// A two-video-track, two-audio-track project with one linked pair on
    /// V1/A1 and a bare audio clip on A2.
    fn project() -> (Project, ClipId, ClipId) {
        let mut project = Project::new(1280, 720, 25.0);
        let video = project.video_tracks[1].id;
        let audio = project.audio_tracks[1].id;
        let with_sound = project.assets.len();
        let mut asset = fixture_asset(MediaKind::Video, "/m/a.mov");
        asset.has_audio = true;
        project.assets.push(asset);
        project
            .assets
            .push(fixture_asset(MediaKind::Audio, "/m/music.m4a"));
        let linked = project
            .append_asset(
                project.assets[with_sound].id,
                video,
                project.audio_tracks[0].id,
            )
            .expect("pair");
        let bare = project
            .append_asset(
                project.assets[with_sound + 1].id,
                project.video_tracks[0].id,
                audio,
            )
            .expect("audio");
        (project, linked[0], bare[0])
    }

    fn fixture_asset(kind: MediaKind, path: &str) -> editroom_project::MediaAsset {
        editroom_project::MediaAsset {
            id: crate::import::fresh_id(),
            path: path.to_owned(),
            relative_path: None,
            playable_path: None,
            name: "a".to_owned(),
            kind,
            duration: 4.0,
            width: 1280,
            height: 720,
            fps: 25.0,
            has_audio: false,
            bookmark: None,
            other: Default::default(),
        }
    }

    #[test]
    fn tracks_come_in_display_order_with_their_own_indices() {
        let (project, _, _) = project();
        let snapshot = snapshot(&project);
        let kinds: Vec<_> = snapshot
            .tracks
            .iter()
            .map(|row| (row.kind, row.index))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (TrackKind::Video, 1),
                (TrackKind::Video, 0),
                (TrackKind::Audio, 0),
                (TrackKind::Audio, 1),
            ],
            "V2, V1, A1, A2 top to bottom"
        );
        assert_eq!(snapshot.fps, 25.0);
        assert_eq!((snapshot.width, snapshot.height), (1280, 720));
    }

    #[test]
    fn clips_carry_links_and_source_limits() {
        let (project, video_clip, audio_clip) = project();
        let snapshot = snapshot(&project);
        let video = snapshot
            .clips
            .iter()
            .find(|row| row.id == video_clip)
            .expect("video");
        let bare = snapshot
            .clips
            .iter()
            .find(|row| row.id == audio_clip)
            .expect("audio");
        let partner = snapshot
            .clips
            .iter()
            .find(|row| row.id != video_clip && row.link == video.link && row.link.is_some())
            .expect("the sound of the same media shares the video's link group");
        assert_ne!(partner.id, video_clip);
        assert!(bare.link.is_none(), "an audio-only clip is not linked");
        assert_eq!(video.source_limit, Some(4.0), "the asset is 4 s long");
        assert_eq!(bare.source_limit, Some(4.0));
    }

    #[test]
    fn clips_carry_timing_names_and_links() {
        let (project, video_clip, audio_clip) = project();
        let snapshot = snapshot(&project);
        assert_eq!(snapshot.clips.len(), 3);
        let video = snapshot
            .clips
            .iter()
            .find(|row| row.id == video_clip)
            .expect("video");
        assert!(video.linked, "the video clip is linked to its sound");
        assert_eq!(video.link, project.clip(video_clip).expect("clip").link_id);
        assert!(video.link.is_some());
        let sound = snapshot
            .clips
            .iter()
            .find(|row| row.link == video.link && row.id != video.id)
            .expect("the linked partner shares the link id");
        assert_eq!(sound.kind, ClipKind::Audio);
        assert_eq!(video.name, "a");
        assert_eq!(
            (video.start, video.duration, video.source_start),
            (0.0, 4.0, 0.0)
        );
        let bare = snapshot
            .clips
            .iter()
            .find(|row| row.id == audio_clip)
            .expect("audio");
        assert!(!bare.linked);
        assert_eq!(bare.link, None);
        assert_eq!(bare.end(), 4.0);
    }

    #[test]
    fn source_limit_is_none_for_freeze_images_and_missing_assets() {
        let json = r#"{
            "version": 1,
            "project": {
                "width": 1280,
                "height": 720,
                "fps": 30,
                "videoTracks": [
                    {"id": "00000000-0000-4000-8000-000000000001", "kind": "video"}
                ],
                "audioTracks": [],
                "assets": [
                    {
                        "id": "10000000-0000-4000-8000-000000000001",
                        "path": "/m/a.mov",
                        "name": "a",
                        "kind": "video",
                        "duration": 10
                    }
                ],
                "clips": [
                    {
                        "id": "20000000-0000-4000-8000-000000000001",
                        "trackID": "00000000-0000-4000-8000-000000000001",
                        "kind": "video",
                        "assetID": "10000000-0000-4000-8000-000000000001",
                        "start": 0, "duration": 1
                    },
                    {
                        "id": "20000000-0000-4000-8000-000000000002",
                        "trackID": "00000000-0000-4000-8000-000000000001",
                        "kind": "video",
                        "assetID": "10000000-0000-4000-8000-000000000001",
                        "start": 2, "duration": 1,
                        "freeze": true
                    },
                    {
                        "id": "20000000-0000-4000-8000-000000000003",
                        "trackID": "00000000-0000-4000-8000-000000000001",
                        "kind": "image",
                        "assetID": "10000000-0000-4000-8000-000000000001",
                        "start": 4, "duration": 1
                    },
                    {
                        "id": "20000000-0000-4000-8000-000000000004",
                        "trackID": "00000000-0000-4000-8000-000000000001",
                        "kind": "video",
                        "start": 6, "duration": 1
                    }
                ]
            }
        }"#;
        let project = Project::from_json(json).expect("project");
        let snapshot = snapshot(&project);
        let row = |start: f64| {
            snapshot
                .clips
                .iter()
                .find(|row| row.start == start)
                .expect("clip row")
        };
        let plain = row(0.0);
        assert!(!plain.frozen);
        assert_eq!(plain.source_limit, Some(10.0));
        let frozen = row(2.0);
        assert!(frozen.frozen);
        assert_eq!(frozen.source_limit, None, "a freeze frame plays no source");
        let image = row(4.0);
        assert!(!image.frozen);
        assert_eq!(image.source_limit, None, "an image plays no source");
        let missing = row(6.0);
        assert!(!missing.frozen);
        assert_eq!(
            missing.source_limit, None,
            "a missing asset has no known source end"
        );
    }

    #[test]
    fn media_timeline_stacks_video_and_mixes_audio() {
        let (mut project, video_clip, audio_clip) = project();
        project.video_tracks[0].hidden = true;
        project
            .set_muted(project.audio_tracks[1].id, true)
            .expect("mute");
        project.set_clip_gain(audio_clip, -20.0).expect("gain");
        let timeline = media_timeline(&project);
        assert_eq!(timeline.fps, 25.0);
        assert_eq!(timeline.video.len(), 1, "only V2 is visible");
        assert_eq!(timeline.video[0].id, video_clip.to_string());
        assert_eq!(timeline.audio.len(), 2);
        let bare = timeline
            .audio
            .iter()
            .find(|clip| clip.id == audio_clip.to_string())
            .expect("bare audio");
        assert!(!bare.audible, "A2 is muted");
        assert!((bare.gain - 0.1).abs() < 1e-6, "−20 dB is a tenth");
        assert_eq!(timeline.duration(), Duration::from_secs(4));
    }
}

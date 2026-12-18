//! The data types of an Editroom project: tracks, clips, media assets and
//! markers, translated from the original `Model/Project.swift`.
//!
//! Field names are the original JSON keys (`trackID`, `sourceStart`, `gainDB`,
//! …). Reading is lenient — fields the original fills by default may be
//! missing and fall back to the original's defaults — while writing always
//! emits every field the original's synthesized `Codable` requires, so the
//! original app can open what this crate saves.
//!
//! Fields this crate does not model are collected into each struct's
//! flattened `other` map and written back verbatim.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::serde_uuid;
use crate::{AssetId, ClipId, TrackId};

/// Shortest a clip may be after a trim (`Project.minClip` in the original,
/// 1/60 s).
///
/// Splits and the editor's own limits use finer bounds tied to the frame
/// rate; this constant is the floor the trimming policy enforces.
pub const MIN_CLIP: f64 = 1.0 / 60.0;

pub(crate) fn default_speed() -> f64 {
    1.0
}

fn default_duck_db() -> f64 {
    -12.0
}

pub(crate) fn default_width() -> u32 {
    1920
}

pub(crate) fn default_height() -> u32 {
    1080
}

pub(crate) fn default_fps() -> f64 {
    30.0
}

/// Video or audio (`TrackKind` in the original).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackKind {
    Video,
    Audio,
}

impl fmt::Display for TrackKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            TrackKind::Video => "video",
            TrackKind::Audio => "audio",
        })
    }
}

/// What a clip shows (`ClipKind` in the original): `"video"`, `"audio"`,
/// `"image"`, `"solid"` or `"text"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipKind {
    Video,
    Audio,
    Image,
    Solid,
    Text,
}

impl ClipKind {
    /// The kind of track the clip sits on (original `ClipKind.trackKind`):
    /// audio clips on audio tracks, everything else on video tracks.
    pub fn track_kind(self) -> TrackKind {
        if self == ClipKind::Audio {
            TrackKind::Audio
        } else {
            TrackKind::Video
        }
    }

    /// Whether the clip plays a media file (original `ClipKind.usesSource`):
    /// video and audio clips do, images, solids and titles don't.
    pub fn uses_source(self) -> bool {
        matches!(self, ClipKind::Video | ClipKind::Audio)
    }
}

/// What a media asset holds (`MediaKind` in the original).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Video,
    Audio,
    Image,
}

/// A marker flag's colour (`Marker.Tint` in the original).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MarkerTint {
    White,
    #[default]
    Yellow,
    Green,
    Blue,
    Purple,
    Red,
}

/// One track on the timeline (original `Track`, `Project.swift:14–50`).
///
/// `video_tracks` run bottom-up (index 0 is V1), `audio_tracks` top-down
/// (index 0 is A1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    #[serde(with = "serde_uuid")]
    pub id: TrackId,
    pub kind: TrackKind,
    /// Video only: the track's clips are hidden from the picture.
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub muted: bool,
    #[serde(rename = "gainDB", default)]
    pub gain_db: f64,
    /// Audio only: while any track is soloed, only soloed tracks are heard.
    #[serde(default)]
    pub solo: bool,
    /// A locked track's clips can't be selected, moved, trimmed or cut.
    #[serde(default)]
    pub locked: bool,
    /// Audio only: this track is turned down while the named track has sound.
    #[serde(
        rename = "duckUnder",
        default,
        with = "serde_uuid::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub duck_under: Option<Uuid>,
    #[serde(rename = "duckDB", default = "default_duck_db")]
    pub duck_db: f64,
    /// What the person calls this track; none (or blank) is unnamed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Fields this crate doesn't model yet, kept verbatim for the original.
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

impl Track {
    /// A fresh track with a new id, named nothing (`Track.init(kind:)`).
    pub fn new(kind: TrackKind) -> Track {
        Track {
            id: Uuid::new_v4(),
            kind,
            hidden: false,
            muted: false,
            gain_db: 0.0,
            solo: false,
            locked: false,
            duck_under: None,
            duck_db: -12.0,
            name: None,
            other: BTreeMap::new(),
        }
    }
}

/// One clip on the timeline (original `Clip`, `Project.swift:167–262`).
///
/// Timing: the clip plays from `start` for `duration` seconds of timeline
/// time; its footage begins `source_start` seconds into its asset and runs at
/// `speed` times normal rate.
///
/// Everything this crate doesn't model yet — `color`, `text`, `grade`,
/// `transform`, `transitionIn`, the effect and keyframe settings — lives in
/// `other`, verbatim. Clips created by this crate carry the original's default
/// `color` and `text`, because the original's decoder requires those keys.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    #[serde(with = "serde_uuid")]
    pub id: ClipId,
    /// The track the clip sits on (JSON key `trackID`).
    #[serde(rename = "trackID", with = "serde_uuid")]
    pub track_id: ClipId,
    pub kind: ClipKind,
    /// The media the clip plays; none for solids and titles (JSON key
    /// `assetID`).
    #[serde(
        rename = "assetID",
        default,
        with = "serde_uuid::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub asset_id: Option<AssetId>,
    #[serde(default)]
    pub start: f64,
    #[serde(default)]
    pub duration: f64,
    #[serde(rename = "sourceStart", default)]
    pub source_start: f64,
    #[serde(default = "default_speed")]
    pub speed: f64,
    #[serde(rename = "gainDB", default)]
    pub gain_db: f64,
    #[serde(rename = "fadeIn", default)]
    pub fade_in: f64,
    #[serde(rename = "fadeOut", default)]
    pub fade_out: f64,
    /// Links a video clip to the audio clip of its own sound, so edits hit
    /// both (JSON key `linkID`).
    #[serde(
        rename = "linkID",
        default,
        with = "serde_uuid::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub link_id: Option<Uuid>,
    /// Fields this crate doesn't model yet, kept verbatim for the original.
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

impl Clip {
    /// The time the clip ends: `start + duration` (original `Clip.end`).
    pub fn end(&self) -> f64 {
        self.start + self.duration
    }

    /// The kind of track the clip sits on (original `ClipKind.trackKind`).
    pub fn track_kind(&self) -> TrackKind {
        self.kind.track_kind()
    }

    /// Whether the clip plays a media file (original `ClipKind.usesSource`).
    pub fn uses_source(&self) -> bool {
        self.kind.uses_source()
    }

    /// A freeze frame shows one frame for its whole length. The flag is a
    /// field this crate doesn't model yet, so it is read from `other`.
    pub(crate) fn is_freeze(&self) -> bool {
        self.other
            .get("freeze")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// Plays through its source over time (so speed and source limits apply);
    /// a freeze frame doesn't (original `Clip.playsSource`).
    pub(crate) fn plays_source(&self) -> bool {
        self.uses_source() && !self.is_freeze()
    }

    /// True while the clip plays through a speed ramp (`Clip.isRamped`).
    /// The ramp itself is a field this crate doesn't model yet.
    pub(crate) fn is_ramped(&self) -> bool {
        match &self.other.get("ramp") {
            Some(Value::Null) | None => false,
            Some(_) => true,
        }
    }

    /// The footage showing at timeline time `t`, without a ramp
    /// (original `Clip.sourceTime(at:)`, linear branch).
    pub(crate) fn source_time_at(&self, t: f64) -> f64 {
        self.source_start + (t - self.start) * self.speed
    }

    /// Timeline seconds to play footage from `s0` to `s1`
    /// (original `Clip.timelineSpan(from:to:)`, linear branch — P1 has no
    /// speed ramps). A zero speed cannot reach any footage.
    pub(crate) fn timeline_span(&self, from: f64, to: f64) -> f64 {
        if self.speed > 1e-9 {
            (to - from) / self.speed
        } else {
            0.0
        }
    }

    /// Keeps fades inside the clip after a trim (original `Clip.clampFades`).
    pub(crate) fn clamp_fades(&mut self) {
        self.fade_in = self.fade_in.clamp(0.0, self.duration);
        self.fade_out = self.fade_out.clamp(0.0, self.duration - self.fade_in);
    }

    /// Trims the clip's head to `t`, pulling its source in point along
    /// (original `Clip.trimHead(to:)`). Keyframe curves inside `transform`
    /// are carried verbatim and not shifted — a recorded gap for the fields
    /// this crate doesn't model yet.
    pub(crate) fn trim_head_to(&mut self, t: f64) {
        let delta = t - self.start;
        let new_source = self.source_time_at(t);
        self.start = t;
        self.duration -= delta;
        if self.plays_source() {
            self.source_start = new_source.max(0.0);
        }
        self.clamp_fades();
    }

    /// Trims the clip's tail to `t` (original `Clip.trimTail(to:)`).
    pub(crate) fn trim_tail_to(&mut self, t: f64) {
        self.duration = t - self.start;
        self.clamp_fades();
    }
}

/// A media file in the project's library (original `MediaAsset`,
/// `Project.swift:532–553`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaAsset {
    #[serde(with = "serde_uuid")]
    pub id: AssetId,
    /// Where the file sits on disk.
    pub path: String,
    /// `path` as seen from the project file's folder, written on save; lets a
    /// project folder moved as a whole find its media again (JSON key
    /// `relativePath`).
    #[serde(
        rename = "relativePath",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub relative_path: Option<String>,
    /// Set when the original had to convert the file to something it can
    /// decode (JSON key `playablePath`).
    #[serde(
        rename = "playablePath",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub playable_path: Option<String>,
    pub name: String,
    pub kind: MediaKind,
    #[serde(default)]
    pub duration: f64,
    #[serde(default)]
    pub width: i64,
    #[serde(default)]
    pub height: i64,
    #[serde(default)]
    pub fps: f64,
    #[serde(rename = "hasAudio", default)]
    pub has_audio: bool,
    /// macOS security-scoped bookmark data, base64 in JSON; kept verbatim
    /// (JSON key `bookmark`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bookmark: Option<String>,
    /// Fields this crate doesn't model yet, kept verbatim for the original.
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

impl MediaAsset {
    /// The file to actually open: the playable conversion when there is one,
    /// the original file otherwise (original `MediaAsset.url`).
    pub fn url(&self) -> &str {
        self.playable_path.as_deref().unwrap_or(&self.path)
    }
}

/// A named point on the timeline (original `Marker`, `Project.swift:642–661`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    #[serde(with = "serde_uuid")]
    pub id: Uuid,
    #[serde(default)]
    pub time: f64,
    pub name: String,
    #[serde(default)]
    pub tint: MarkerTint,
}

impl Marker {
    /// A fresh marker with a new id at `time` (original `Marker.init`).
    pub fn new(time: f64, name: impl Into<String>) -> Marker {
        Marker {
            id: Uuid::new_v4(),
            time,
            name: name.into(),
            tint: MarkerTint::Yellow,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_defaults_apply_when_keys_are_missing() {
        let clip: Clip = serde_json::from_str(
            r#"{"id":"AAAAAAAA-0000-4000-8000-000000000001",
                "trackID":"AAAAAAAA-0000-4000-8000-000000000002",
                "kind":"video","start":1,"duration":2}"#,
        )
        .expect("minimal clip json");
        assert_eq!(clip.source_start, 0.0);
        assert_eq!(clip.speed, 1.0);
        assert_eq!(clip.gain_db, 0.0);
        assert_eq!(clip.fade_in, 0.0);
        assert_eq!(clip.link_id, None);
        assert!(clip.other.is_empty());
    }

    #[test]
    fn uuid_json_is_uppercase_and_reads_any_case() {
        let clip: Clip = serde_json::from_str(
            r#"{"id":"aaaaaaaa-0000-4000-8000-000000000001",
                "trackID":"AAAAAAAA-0000-4000-8000-000000000002",
                "kind":"video","start":0,"duration":1}"#,
        )
        .expect("clip json with lowercase id");
        let json = serde_json::to_string(&clip).expect("clip serializes");
        assert!(
            json.contains("\"id\":\"AAAAAAAA-0000-4000-8000-000000000001\""),
            "uuid should serialize uppercase: {json}"
        );
    }

    #[test]
    fn trim_head_moves_start_duration_and_source() {
        let mut clip = Clip {
            id: Uuid::new_v4(),
            track_id: Uuid::new_v4(),
            kind: ClipKind::Video,
            asset_id: None,
            start: 0.0,
            duration: 10.0,
            source_start: 2.0,
            speed: 2.0,
            gain_db: 0.0,
            fade_in: 1.0,
            fade_out: 3.0,
            link_id: None,
            other: BTreeMap::new(),
        };
        clip.trim_head_to(2.0);
        assert_eq!(clip.start, 2.0);
        assert_eq!(clip.duration, 8.0);
        // sourceStart(2) + (2 - 0) * speed(2), clamped at zero.
        assert_eq!(clip.source_start, 6.0);
        // Fades clamp to the new duration.
        assert_eq!(clip.fade_out, 3.0);
    }

    #[test]
    fn trim_tail_clamps_fades() {
        let mut clip = Clip {
            id: Uuid::new_v4(),
            track_id: Uuid::new_v4(),
            kind: ClipKind::Video,
            asset_id: None,
            start: 5.0,
            duration: 10.0,
            source_start: 0.0,
            speed: 1.0,
            gain_db: 0.0,
            fade_in: 4.0,
            fade_out: 4.0,
            link_id: None,
            other: BTreeMap::new(),
        };
        clip.trim_tail_to(7.0);
        assert_eq!(clip.duration, 2.0);
        assert_eq!(clip.fade_in, 2.0, "fade in clamps to the new duration");
        assert_eq!(clip.fade_out, 0.0, "fade out clamps to what is left");
    }

    #[test]
    fn freeze_and_ramp_flags_read_from_other() {
        let base = r#"{"id":"AAAAAAAA-0000-4000-8000-000000000001",
                        "trackID":"AAAAAAAA-0000-4000-8000-000000000002",
                        "kind":"video","start":0,"duration":1,"FREEZE_KEY":true,"ramp":null}"#;
        let plain: Clip = serde_json::from_str(base.replace("FREEZE_KEY", "nothing").as_str())
            .expect("plain clip");
        assert!(!plain.is_freeze());
        assert!(!plain.is_ramped());
        let frozen: Clip = serde_json::from_str(base.replace("FREEZE_KEY", "freeze").as_str())
            .expect("frozen clip");
        assert!(frozen.is_freeze());
        assert!(!frozen.plays_source());
        let ramped: Clip = serde_json::from_str(
            base.replace("FREEZE_KEY", "nothing")
                .replace("\"ramp\":null", "\"ramp\":{\"speed\":2}")
                .as_str(),
        )
        .expect("ramped clip");
        assert!(ramped.is_ramped());
    }
}

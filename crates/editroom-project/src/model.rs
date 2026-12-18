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

use crate::effects::{
    ChromaKey, ClipBlend, ClipMask, ClipTransform, Equalizer, FadeCurve, FilmGrain, HueSaturation,
    LevelsAdjust, VoiceIsolation,
};
use crate::grade::ColorGrade;
use crate::ramp::{SourceClock, SpeedRamp};
use crate::serde_uuid;
use crate::text::{Rgba, TextShadow, TextStyle};
use crate::transition::{ReverseSource, Transition};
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

    /// Names the track, without spaces round the name; a blank one leaves it
    /// unnamed (original `Track.rename`).
    pub fn rename(&mut self, new_name: &str) {
        let trimmed = new_name.trim();
        self.name = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        };
    }
}

/// One clip on the timeline (original `Clip`, `Project.swift:167–262`).
///
/// Timing: the clip plays from `start` for `duration` seconds of timeline
/// time; its footage begins `source_start` seconds into its asset and runs at
/// `speed` times normal rate (or along `ramp` when it has one).
///
/// Every field the original's `Clip` declares has a typed home here. Fields
/// this crate doesn't model yet are collected into `other`, verbatim.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    #[serde(with = "serde_uuid")]
    pub id: ClipId,
    /// The track the clip sits on (JSON key `trackID`).
    #[serde(rename = "trackID", with = "serde_uuid")]
    pub track_id: TrackId,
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
    #[serde(rename = "fadeIn", default)]
    pub fade_in: f64,
    #[serde(rename = "fadeOut", default)]
    pub fade_out: f64,
    #[serde(
        rename = "fadeInCurve",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub fade_in_curve: Option<FadeCurve>,
    #[serde(
        rename = "fadeOutCurve",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub fade_out_curve: Option<FadeCurve>,
    #[serde(rename = "gainDB", default)]
    pub gain_db: f64,
    /// Links a video clip to the audio clip of its own sound, so edits hit
    /// both (JSON key `linkID`).
    #[serde(
        rename = "linkID",
        default,
        with = "serde_uuid::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub link_id: Option<Uuid>,
    #[serde(default = "default_color")]
    pub color: Rgba,
    #[serde(default)]
    pub text: TextStyle,
    /// Colour correction for visual clips; `None` means untouched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<ColorGrade>,
    /// Size and placement for video, image and solid clips.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<ClipTransform>,
    /// A transition into this clip from the clip that ends where it starts,
    /// on the same track (JSON key `transitionIn`).
    #[serde(
        rename = "transitionIn",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub transition_in: Option<Transition>,
    /// A freeze frame: shows the single frame at `source_start` for its whole
    /// length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freeze: Option<bool>,
    /// Set on a reversed clip: where its footage came from, so reversing
    /// again restores it (JSON key `reversedFrom`).
    #[serde(
        rename = "reversedFrom",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub reversed_from: Option<ReverseSource>,
    /// Plays its source backwards (source time `s` is time `length - s` in
    /// the file).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reversed: Option<bool>,
    /// The speed changing across the clip; `None` plays at `speed` throughout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp: Option<SpeedRamp>,
    /// A sound clip whose speech shows on the caption track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captioned: Option<bool>,
    /// Effects added to a video, photo or solid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<ClipMask>,
    #[serde(
        rename = "greenScreen",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub green_screen: Option<ChromaKey>,
    #[serde(
        rename = "dropShadow",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub drop_shadow: Option<TextShadow>,
    #[serde(
        rename = "hueSaturation",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub hue_saturation: Option<HueSaturation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub levels: Option<LevelsAdjust>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain: Option<FilmGrain>,
    /// How the picture combines with what's under it (JSON key `blend`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<ClipBlend>,
    #[serde(
        rename = "voiceIsolation",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub voice_isolation: Option<VoiceIsolation>,
    /// An equalizer, on a sound clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eq: Option<Equalizer>,
    /// Fields this crate doesn't model yet, kept verbatim for the original.
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

fn default_color() -> Rgba {
    Rgba::clip_default()
}

impl Default for Clip {
    /// A placeholder clip (nil ids, defaults everywhere). Tests and builders
    /// use it with struct-update syntax `..Clip::default()`.
    fn default() -> Self {
        Clip {
            id: Uuid::nil(),
            track_id: Uuid::nil(),
            kind: ClipKind::Video,
            asset_id: None,
            start: 0.0,
            duration: 0.0,
            source_start: 0.0,
            speed: 1.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            fade_in_curve: None,
            fade_out_curve: None,
            link_id: None,
            color: Rgba::clip_default(),
            text: TextStyle::default(),
            grade: None,
            transform: None,
            transition_in: None,
            freeze: None,
            reversed_from: None,
            reversed: None,
            ramp: None,
            captioned: None,
            mask: None,
            green_screen: None,
            drop_shadow: None,
            hue_saturation: None,
            levels: None,
            grain: None,
            blend: None,
            voice_isolation: None,
            eq: None,
            other: BTreeMap::new(),
        }
    }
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

    /// A freeze frame shows one frame for its whole length
    /// (original `Clip.isFreeze`).
    pub fn is_freeze(&self) -> bool {
        self.freeze == Some(true)
    }

    /// Plays its source backwards (original `Clip.playsBackwards`).
    pub fn plays_backwards(&self) -> bool {
        self.reversed == Some(true)
    }

    /// Reversed either way: playing backwards, or (in older projects) using a
    /// reversed copy of a file (original `Clip.isReversed`).
    pub fn is_reversed(&self) -> bool {
        self.plays_backwards() || self.reversed_from.is_some()
    }

    /// Plays through its source over time (so speed and source limits
    /// apply); a freeze frame doesn't (original `Clip.playsSource`).
    pub fn plays_source(&self) -> bool {
        self.uses_source() && !self.is_freeze()
    }

    /// Clips that can be scaled and moved in the frame (original
    /// `Clip.isTransformable`).
    pub fn is_transformable(&self) -> bool {
        matches!(
            self.kind,
            ClipKind::Video | ClipKind::Image | ClipKind::Solid
        )
    }

    /// True while the clip plays through a speed ramp (original
    /// `Clip.isRamped`).
    pub fn is_ramped(&self) -> bool {
        self.ramp.is_some() && self.plays_source()
    }

    /// Whether the clip shows the speech on the caption track.
    pub fn is_captioned(&self) -> bool {
        self.captioned == Some(true)
    }

    /// Whether the clip carries a grade that changes its picture.
    pub fn has_grade(&self) -> bool {
        self.grade.as_ref().is_some_and(ColorGrade::is_graded)
    }

    /// The footage showing at timeline time `t` (any time, before or after
    /// the clip too) (original `Clip.sourceTime(at:)`).
    pub fn source_time_at(&self, t: f64) -> f64 {
        SourceClock::from_clip(self).source_at(t)
    }

    /// Where in the file the footage at timeline time `t` sits. Reversed
    /// clips read the file from the other end (`length - source time`);
    /// forward clips read their source time directly.
    pub fn file_time_at(&self, t: f64, file_length: f64) -> f64 {
        let s = self.source_time_at(t);
        if self.plays_backwards() {
            (file_length - s).clamp(0.0, file_length)
        } else {
            s
        }
    }

    /// Timeline seconds to play footage from `s0` to `s1`
    /// (original `Clip.timelineSpan(from:to:)`). A zero speed cannot reach
    /// any footage.
    pub fn timeline_span(&self, from: f64, to: f64) -> f64 {
        if let Some(ramp) = &self.ramp
            && self.plays_source()
        {
            return ramp.span(from, to, self.speed);
        }
        if self.speed > 1e-9 {
            (to - from) / self.speed
        } else {
            0.0
        }
    }

    /// Footage the clip covers (original `Clip.sourceLength`).
    pub fn source_length(&self) -> f64 {
        if self.is_ramped() {
            self.source_time_at(self.end()) - self.source_start
        } else {
            self.duration * self.speed
        }
    }

    /// The speed at a point in its footage (original `speed(atSource:)`).
    pub fn speed_at_source(&self, s: f64) -> f64 {
        if let Some(ramp) = &self.ramp
            && self.plays_source()
        {
            return ramp.speed_at(s, self.speed);
        }
        self.speed
    }

    /// The slowest and fastest it plays (original `Clip.speedRange`).
    pub fn speed_range(&self) -> (f64, f64) {
        if let Some(ramp) = &self.ramp
            && self.plays_source()
        {
            return ramp.extremes(self.speed);
        }
        (self.speed, self.speed)
    }

    /// Changes how it plays while keeping the same footage: its length
    /// follows (original `Clip.retime`).
    pub fn retime(
        &mut self,
        snap: impl Fn(f64) -> f64,
        minimum: f64,
        change: impl FnOnce(&mut Clip),
    ) {
        if !self.plays_source() {
            change(self);
            return;
        }
        let s0 = self.source_start;
        let length = self.source_length();
        change(self);
        self.duration = snap(self.timeline_span(s0, s0 + length)).max(minimum);
        self.clamp_fades();
    }

    /// The fade-in curve in use (original `inCurve`).
    pub fn in_curve(&self) -> FadeCurve {
        self.fade_in_curve.unwrap_or(FadeCurve::Linear)
    }

    /// The fade-out curve in use (original `outCurve`).
    pub fn out_curve(&self) -> FadeCurve {
        self.fade_out_curve.unwrap_or(FadeCurve::Linear)
    }

    /// Level from the fades at a time on the timeline, 0...1 (original
    /// `fadeGain(at:)`).
    pub fn fade_gain_at(&self, t: f64) -> f64 {
        let mut g = 1.0_f64;
        if self.fade_in > 0.0 {
            g = g.min(self.in_curve().apply((t - self.start) / self.fade_in));
        }
        if self.fade_out > 0.0 {
            g = g.min(self.out_curve().apply((self.end() - t) / self.fade_out));
        }
        g.clamp(0.0, 1.0)
    }

    /// Keeps fades inside the clip after a trim (original `Clip.clampFades`).
    pub fn clamp_fades(&mut self) {
        self.fade_in = self.fade_in.clamp(0.0, self.duration.max(0.0));
        self.fade_out = self
            .fade_out
            .clamp(0.0, (self.duration - self.fade_in).max(0.0));
    }

    /// Trims the clip's head to `t`, pulling its source in point along
    /// (original `Clip.trimHead(to:)`). A zoom or X/Y move stays on the
    /// picture it was on.
    pub fn trim_head_to(&mut self, t: f64) {
        let delta = t - self.start;
        let new_source = self.source_time_at(t);
        self.start = t;
        self.duration -= delta;
        if self.plays_source() {
            self.source_start = new_source.max(0.0);
        }
        self.clamp_fades();
        if let Some(transform) = &mut self.transform {
            let length = self.duration;
            if let Some(zoom) = &mut transform.zoom {
                zoom.shift(delta, length);
            }
            if let Some(move_x) = &mut transform.x_move {
                move_x.shift(delta, length);
            }
            if let Some(move_y) = &mut transform.y_move {
                move_y.shift(delta, length);
            }
        }
    }

    /// Trims the clip's tail to `t` (original `Clip.trimTail(to:)`).
    pub fn trim_tail_to(&mut self, t: f64) {
        self.duration = t - self.start;
        self.clamp_fades();
        if let Some(transform) = &mut self.transform {
            let length = self.duration;
            if let Some(zoom) = &mut transform.zoom {
                zoom.fit(length);
            }
            if let Some(move_x) = &mut transform.x_move {
                move_x.fit(length);
            }
            if let Some(move_y) = &mut transform.y_move {
                move_y.fit(length);
            }
        }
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

pub use crate::effects::{AxisMove, ZoomMode};
/// Types a clip can carry, re-exported for callers that only depend on the
/// project crate's model module.
pub use crate::effects::{ClipBlend as ClipBlendMode, HueRange, HueShift};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::{ZoomMode, ZoomMove};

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
        assert_eq!(clip.color, Rgba::clip_default());
        assert_eq!(clip.text, TextStyle::default());
        assert!(clip.grade.is_none() && clip.transform.is_none() && clip.ramp.is_none());
        let json = serde_json::to_value(&clip).expect("json");
        assert!(json.get("color").is_some(), "color is always written");
        assert!(json.get("text").is_some(), "text is always written");
        assert!(json.get("grade").is_none(), "absent optionals stay absent");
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
            fade_in: 1.0,
            fade_out: 3.0,
            ..Clip::default()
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
            fade_in: 4.0,
            fade_out: 4.0,
            ..Clip::default()
        };
        clip.trim_tail_to(7.0);
        assert_eq!(clip.duration, 2.0);
        assert_eq!(clip.fade_in, 2.0, "fade in clamps to the new duration");
        assert_eq!(clip.fade_out, 0.0, "fade out clamps to what is left");
    }

    #[test]
    fn freeze_and_ramp_flags_are_typed() {
        let base = r#"{"id":"AAAAAAAA-0000-4000-8000-000000000001",
                        "trackID":"AAAAAAAA-0000-4000-8000-000000000002",
                        "kind":"video","start":0,"duration":1,"freeze":true,
                        "ramp":{"inFrom":0,"inTo":1,"outFrom":1,"outTo":2,"startSpeed":2,"endSpeed":0.5}}"#;
        let clip: Clip = serde_json::from_str(base).expect("frozen clipped");
        assert!(clip.is_freeze());
        assert!(!clip.plays_source());
        assert!(!clip.is_ramped(), "a freeze frame has no ramp");
        let mut moving = clip.clone();
        moving.freeze = None;
        assert!(moving.is_ramped());
        let r = moving.ramp.clone().expect("ramp");
        assert!((moving.source_time_at(0.5) - r.source_after(0.0, 0.5, 1.0)).abs() < 1e-12);
        let reached = moving.source_time_at(0.5);
        assert!(reached > 0.0 && reached < 1.0, "{reached}");
        let json = serde_json::to_value(&moving).expect("json");
        assert_eq!(json["ramp"]["startSpeed"], 2.0);
        let plain: Clip = serde_json::from_str(
            r#"{"id":"AAAAAAAA-0000-4000-8000-000000000001",
                "trackID":"AAAAAAAA-0000-4000-8000-000000000002",
                "kind":"video","start":0,"duration":1,"ramp":null}"#,
        )
        .expect("null ramp");
        assert!(plain.ramp.is_none());
        assert!(!plain.is_ramped());
    }

    #[test]
    fn fade_curve_and_transform_trim_follow_the_original() {
        let mut clip = Clip {
            id: Uuid::new_v4(),
            track_id: Uuid::new_v4(),
            kind: ClipKind::Video,
            start: 0.0,
            duration: 6.0,
            fade_in: 2.0,
            fade_in_curve: Some(FadeCurve::EaseIn),
            fade_out: 2.0,
            fade_out_curve: Some(FadeCurve::Smooth),
            ..Clip::default()
        };
        assert_eq!(clip.fade_gain_at(0.0), 0.0);
        assert!((clip.fade_gain_at(2.0) - 1.0).abs() < 1e-12);
        assert_eq!(clip.fade_gain_at(3.0), 1.0);
        assert!((clip.fade_gain_at(4.0) - 1.0).abs() < 1e-12);
        assert!((clip.fade_gain_at(5.0) - 0.5).abs() < 1e-12);
        assert_eq!(clip.in_curve(), FadeCurve::EaseIn);
        assert_eq!(clip.out_curve(), FadeCurve::Smooth);

        let mut transform = ClipTransform {
            scale: 2.0,
            ..Default::default()
        };
        transform.zoom = Some(ZoomMove::starter(ZoomMode::ZoomIn, 6.0));
        clip.transform = Some(transform);
        let before = clip.transform.clone().expect("transform");
        clip.trim_head_to(1.0);
        let after = clip.transform.clone().expect("transform");
        let b0 = before.zoom.expect("zoom");
        let a0 = after.zoom.expect("zoom");
        assert_eq!(a0.p1, 0.0, "shifted points clamp at the clip's start");
        assert!((a0.p2 - (b0.p2 - 1.0)).abs() < 1e-12);
        assert!((b0.p1 - 0.0).abs() < 1e-12);
        clip.trim_tail_to(3.0);
        let fit = clip
            .transform
            .as_ref()
            .and_then(|t| t.zoom.clone())
            .expect("zoom");
        assert_eq!(fit.p1, 0.0);
        assert!(
            (fit.p2 - 0.5).abs() < 1e-12,
            "fitted into the new 2s length"
        );
    }

    #[test]
    fn reversed_clips_map_file_time_from_the_end() {
        let mut clip = Clip {
            id: Uuid::new_v4(),
            track_id: Uuid::new_v4(),
            kind: ClipKind::Video,
            start: 10.0,
            duration: 4.0,
            source_start: 2.0,
            speed: 1.0,
            ..Clip::default()
        };
        assert_eq!(clip.file_time_at(10.0, 20.0), 2.0);
        clip.reversed = Some(true);
        assert!(clip.plays_backwards());
        assert!(clip.is_reversed());
        assert_eq!(clip.file_time_at(10.0, 20.0), 18.0);
        assert_eq!(clip.file_time_at(11.0, 20.0), 17.0);
    }

    #[test]
    fn retime_keeps_the_source_span() {
        let mut clip = Clip {
            id: Uuid::new_v4(),
            track_id: Uuid::new_v4(),
            kind: ClipKind::Video,
            asset_id: None,
            start: 0.0,
            duration: 4.0,
            source_start: 1.0,
            speed: 1.0,
            ..Clip::default()
        };
        clip.retime(|t| (t * 30.0).round() / 30.0, 1.0 / 30.0, |c| c.speed = 2.0);
        // Footage covered was 4 s: at 2x it lasts 2 s on the timeline.
        assert!((clip.duration - 2.0).abs() < 1e-9);
        assert_eq!(clip.source_start, 1.0);
        assert_eq!(clip.source_length(), 4.0);
    }
}

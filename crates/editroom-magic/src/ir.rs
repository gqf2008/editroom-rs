//! The planning IR: `MagicEdit` (one small edit), `MagicTask` /
//! `ChoreographedStep` (an edit with the steps it waits for and a cursor
//! delay) and `MagicPlan { steps: Vec<ChoreographedStep> }`.
//!
//! Translated from the original `Magic/MagicPlan.swift`:
//!
//! - `MagicEdit` keeps the original variants (`place`, `trimHead`,
//!   `trimTail`, `move`, `blade`, `remove`, `type`, `gain`, `fadeIn`,
//!   `fadeOut`, `look`, `grade`, `transition`) one for one, except the
//!   original's opaque `.change(UUID?, String, (inout Project) -> Void)` —
//!   a Swift closure cannot be serialized — which is replaced by plain,
//!   serializable variants for the operations the local planners and the
//!   provider wire format need (`setSpeed`, `setSpeedRamp`, `setFrame`,
//!   `setFreeze`, `setMute`, `setLoudness`, `addMarker`, `setZoom`,
//!   `clearZoom`, `setInOut`, `addTrack`).
//! - `MagicPlan` is pure data: every field round-trips through serde JSON,
//!   so a provider can return a plan and the CLI can apply it later.
//! - `Choreographer` (in [`crate::planner`]) schedules steps into
//!   `ChoreographedStep`s with `after`, `delay`, `perform_time` and `at`.
//!
//! Times are seconds; IDs are UUIDs.

use std::collections::{BTreeMap, BTreeSet};

use editroom_project::{AssetId, Clip, ClipId, ClipKind, Project, TrackId, TrackKind};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{MagicError, Result};

/// The grade controls a cursor can drag on a floating grade card
/// (`MagicGradeKey` in the original: exposure, contrast, saturation).
/// `temperature` and `tint` are extensions translating the `ColorGrade`
/// fields of the same name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MagicGradeKey {
    Exposure,
    Contrast,
    Saturation,
    Temperature,
    Tint,
}

impl MagicGradeKey {
    /// The label shown on the cursor tag.
    pub fn label(self) -> &'static str {
        match self {
            MagicGradeKey::Exposure => "Exposure",
            MagicGradeKey::Contrast => "Contrast",
            MagicGradeKey::Saturation => "Saturation",
            MagicGradeKey::Temperature => "Temperature",
            MagicGradeKey::Tint => "Tint",
        }
    }

    /// The allowed range (`ColorGrade.swift`).
    pub fn range(self) -> (f64, f64) {
        match self {
            MagicGradeKey::Exposure => (-2.0, 2.0),
            MagicGradeKey::Contrast => (-50.0, 50.0),
            MagicGradeKey::Saturation => (-100.0, 100.0),
            MagicGradeKey::Temperature => (-50.0, 50.0),
            MagicGradeKey::Tint => (-50.0, 50.0),
        }
    }

    /// The clip's current value of this control (0 when it has no grade).
    pub fn value(self, grade: Option<&serde_json::Value>) -> f64 {
        let key = self.json_key();
        grade
            .and_then(|g| g.get(key))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0)
    }

    /// Writes a clamped value into a grade object (`ColorGrade` is a Swift
    /// struct with these exact JSON keys).
    pub fn set(self, grade: &mut serde_json::Value, value: f64) {
        let (lo, hi) = self.range();
        if let Some(object) = grade.as_object_mut() {
            object.insert(
                self.json_key().to_string(),
                serde_json::json!(value.clamp(lo, hi)),
            );
        }
    }

    fn json_key(self) -> &'static str {
        match self {
            MagicGradeKey::Exposure => "exposure",
            MagicGradeKey::Contrast => "contrast",
            MagicGradeKey::Saturation => "saturation",
            MagicGradeKey::Temperature => "temperature",
            MagicGradeKey::Tint => "tint",
        }
    }
}

/// Transition kinds (`TransitionKind` in the original `Project.swift`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransitionKind {
    Dissolve,
    DipToBlack,
    Wipe,
}

impl TransitionKind {
    /// The label the original shows (`TransitionKind.label`).
    pub fn label(self) -> &'static str {
        match self {
            TransitionKind::Dissolve => "Dissolve",
            TransitionKind::DipToBlack => "Dip to Black",
            TransitionKind::Wipe => "Wipe",
        }
    }

    /// The Swift raw value written to `clip.transitionIn.kind`.
    pub fn raw(self) -> &'static str {
        match self {
            TransitionKind::Dissolve => "dissolve",
            TransitionKind::DipToBlack => "dipToBlack",
            TransitionKind::Wipe => "wipe",
        }
    }
}

/// A transition into a clip (`Transition` in the original).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MagicTransition {
    pub kind: TransitionKind,
    /// Seconds; the editor may shorten it to what the clips allow.
    pub duration: f64,
}

impl MagicTransition {
    /// A dissolve of `duration` seconds.
    pub fn dissolve(duration: f64) -> MagicTransition {
        MagicTransition {
            kind: TransitionKind::Dissolve,
            duration,
        }
    }

    /// The JSON object written to `clip["transitionIn"]`.
    pub fn to_json(self) -> serde_json::Value {
        serde_json::json!({ "kind": self.kind.raw(), "duration": self.duration })
    }
}

/// The speed changing across a clip (`SpeedRamp` in
/// `Model/SpeedRamp.swift`), with the original's JSON keys.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SpeedRamp {
    pub in_from: f64,
    pub in_to: f64,
    pub out_from: f64,
    pub out_to: f64,
    pub start_speed: f64,
    pub end_speed: f64,
}

impl SpeedRamp {
    /// Checks the ramp's numbers are usable (finite, positive speeds, the
    /// in-ramp ending before the out-ramp starts).
    pub fn validate(&self) -> Result<()> {
        let numbers = [
            self.in_from,
            self.in_to,
            self.out_from,
            self.out_to,
            self.start_speed,
            self.end_speed,
        ];
        if numbers.iter().any(|v| !v.is_finite()) {
            return Err(MagicError::InvalidPlan(
                "speed ramp has a non-finite number".to_string(),
            ));
        }
        if self.start_speed <= 0.0 || self.end_speed <= 0.0 {
            return Err(MagicError::InvalidPlan(
                "speed ramp speeds must be positive".to_string(),
            ));
        }
        if self.in_to < self.in_from || self.out_to < self.out_from {
            return Err(MagicError::InvalidPlan(
                "speed ramp ranges are backwards".to_string(),
            ));
        }
        Ok(())
    }

    /// The JSON object written to `clip["ramp"]`.
    pub fn to_json(self) -> serde_json::Value {
        serde_json::json!({
            "inFrom": self.in_from,
            "inTo": self.in_to,
            "outFrom": self.out_from,
            "outTo": self.out_to,
            "startSpeed": self.start_speed,
            "endSpeed": self.end_speed,
        })
    }
}

/// Which way a zoom move goes (`ZoomMove.Mode` in the original).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ZoomMode {
    In,
    Out,
    InOut,
}

/// What a mute applies to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "target", rename_all = "snake_case")]
pub enum MuteTarget {
    Clip { clip: ClipId },
    Track { track: TrackId },
}

/// One small edit, the kind a person makes with one drag or click
/// (`MagicEdit` in the original `MagicPlan.swift`, plus the serializable
/// extensions listed in the module docs).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum MagicEdit {
    /// Drops new clips on the timeline. `asset` is the library item they
    /// came from; `None` for a title. Overlapping clips on the same track
    /// are trimmed to make room, as on the timeline.
    Place {
        clips: Vec<Clip>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asset: Option<AssetId>,
    },
    /// Trims the head of the clips to `to` (the original records `from` for
    /// the animation; applying a plan uses `to`).
    TrimHead {
        clips: Vec<ClipId>,
        from: f64,
        to: f64,
    },
    /// Trims the tail of the clips to `to`.
    TrimTail {
        clips: Vec<ClipId>,
        from: f64,
        to: f64,
    },
    /// Moves clips in time and onto other tracks. `tracks` maps a clip id
    /// (as a UUID string, for JSON) to the track it lands on.
    Move {
        clips: Vec<ClipId>,
        from: f64,
        to: f64,
        #[serde(default)]
        tracks: BTreeMap<String, String>,
    },
    /// Cuts clips in two with the blade; the right-hand pieces get the ids
    /// in `pieces` (UUID string → new UUID string). `link` is the new link
    /// id right-hand pieces of linked clips share.
    Blade {
        clips: Vec<ClipId>,
        at: f64,
        #[serde(default)]
        pieces: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<String>,
    },
    /// Removes clips (and their linked partners); `ripple` closes the gap.
    Remove { clips: Vec<ClipId>, ripple: bool },
    /// Types a title's text (`type` in the original).
    Type { clip: ClipId, text: String },
    /// Sets a clip's gain in dB, rounded to 0.1 as the original does.
    Gain { clip: ClipId, from: f64, to: f64 },
    /// Fades a clip in over `to` seconds.
    FadeIn { clip: ClipId, to: f64 },
    /// Fades a clip out over `to` seconds.
    FadeOut { clip: ClipId, to: f64 },
    /// Gives a clip a built-in look (`grade.look`); `"none"` or `""` takes
    /// the look off.
    Look { clip: ClipId, name: String },
    /// Sets one grade control.
    Grade {
        clip: ClipId,
        key: MagicGradeKey,
        to: f64,
    },
    /// Sets the transition into a clip (`transitionIn`).
    Transition {
        clip: ClipId,
        transition: MagicTransition,
    },
    /// Sets the speed of the clips (each keeps its footage; its length
    /// follows).
    SetSpeed { clips: Vec<ClipId>, speed: f64 },
    /// Sets or clears the speed ramp on the clips (`Other` = clear).
    SetSpeedRamp {
        clips: Vec<ClipId>,
        ramp: Option<SpeedRamp>,
    },
    /// Sets the project's frame size (画幅).
    SetFrame { width: u32, height: u32 },
    /// Turns the freeze-frame flag on or off for a clip.
    SetFreeze { clip: ClipId, on: bool },
    /// Mutes or unmutes a clip or a track.
    SetMute { target: MuteTarget, muted: bool },
    /// Sets the project's loudness target (the audio stage reads it).
    SetLoudness { target_lufs: f64, true_peak_db: f64 },
    /// Adds a named marker at `time`.
    AddMarker { time: f64, name: String },
    /// Sets a zoom move on the clips (`transform.scale` + `transform.zoom`).
    SetZoom {
        clips: Vec<ClipId>,
        scale: f64,
        mode: ZoomMode,
        #[serde(default = "default_true")]
        smooth: bool,
    },
    /// Takes the zoom move off the clips.
    ClearZoom { clips: Vec<ClipId> },
    /// Sets or clears the project's in/out points.
    SetInOut {
        #[serde(default)]
        in_point: Option<f64>,
        #[serde(default)]
        out_point: Option<f64>,
    },
    /// Adds a track of the given kind with the given id (the original adds
    /// tracks in `Choreographer` before the plan; in a serializable IR it is
    /// a step of its own).
    AddTrack { kind: TrackKind, track: TrackId },
    /// Moves several clip groups to absolute start times at once, without
    /// overlap resolution — the original's `.change` closure for a reorder
    /// (`LocalPointed.reorder`). Each item's first clip is the anchor: its
    /// start becomes `start` and every clip in the item moves by the same
    /// delta.
    Relayout {
        items: Vec<RelayoutItem>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        label: String,
    },
}

/// One group of clips in a [`MagicEdit::Relayout`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayoutItem {
    pub clips: Vec<ClipId>,
    pub start: f64,
}

fn default_true() -> bool {
    true
}

impl MagicEdit {
    /// What the cursor's tag says while it does this (`MagicEdit.label`).
    pub fn label(&self) -> String {
        match self {
            MagicEdit::Place { clips, .. } => match clips.first().map(|clip| clip.kind) {
                Some(ClipKind::Audio) => "Music".to_string(),
                Some(ClipKind::Text) => "Title".to_string(),
                _ => "Place".to_string(),
            },
            MagicEdit::TrimHead { .. } | MagicEdit::TrimTail { .. } => "Trim".to_string(),
            MagicEdit::Move { .. } => "Move".to_string(),
            MagicEdit::Blade { .. } => "✂ Cut".to_string(),
            MagicEdit::Remove { .. } => "Delete".to_string(),
            MagicEdit::Type { text, .. } => text.clone(),
            MagicEdit::Gain { to, .. } => format!("{} dB", to.round()).replace('-', "−"),
            MagicEdit::FadeIn { .. } => "Fade in".to_string(),
            MagicEdit::FadeOut { .. } => "Fade out".to_string(),
            MagicEdit::Look { name, .. } => name.clone(),
            MagicEdit::Grade { key, .. } => key.label().to_string(),
            MagicEdit::Transition { transition, .. } => transition.kind.label().to_string(),
            MagicEdit::SetSpeed { speed, .. } => format!("Speed ×{speed}"),
            MagicEdit::SetSpeedRamp { ramp, .. } => {
                if ramp.is_some() {
                    "Speed ramp".to_string()
                } else {
                    "No speed ramp".to_string()
                }
            }
            MagicEdit::SetFrame { .. } => "Frame".to_string(),
            MagicEdit::SetFreeze { on, .. } => if *on { "Freeze" } else { "Unfreeze" }.to_string(),
            MagicEdit::SetMute { muted, .. } => if *muted { "Mute" } else { "Unmute" }.to_string(),
            MagicEdit::SetLoudness { .. } => "Loudness".to_string(),
            MagicEdit::AddMarker { .. } => "Marker".to_string(),
            MagicEdit::SetZoom { .. } => "Zoom".to_string(),
            MagicEdit::ClearZoom { .. } => "Zoom off".to_string(),
            MagicEdit::SetInOut { .. } => "In/Out".to_string(),
            MagicEdit::AddTrack { kind, .. } => match kind {
                TrackKind::Video => "Add video track".to_string(),
                TrackKind::Audio => "Add audio track".to_string(),
            },
            MagicEdit::Relayout { label, .. } => {
                if label.is_empty() {
                    "Move".to_string()
                } else {
                    label.clone()
                }
            }
        }
    }

    /// How long the drag or click itself takes, in seconds
    /// (`MagicEdit.performTime` in the original).
    pub fn perform_time(&self) -> f64 {
        match self {
            MagicEdit::Place { .. } => 0.5,
            MagicEdit::TrimHead { .. } | MagicEdit::TrimTail { .. } => 0.28,
            MagicEdit::Move { .. } => 0.42,
            MagicEdit::Blade { .. } => 0.16,
            MagicEdit::Remove { .. } => 0.14,
            MagicEdit::Type { text, .. } => 0.12 + text.chars().count() as f64 * 0.045,
            MagicEdit::Gain { .. } => 0.24,
            MagicEdit::FadeIn { .. } | MagicEdit::FadeOut { .. } => 0.22,
            MagicEdit::Look { .. } => 0.1,
            MagicEdit::Grade { .. } => 0.2,
            MagicEdit::Transition { .. } => 0.46,
            MagicEdit::SetSpeed { .. } | MagicEdit::SetSpeedRamp { .. } => 0.3,
            MagicEdit::SetFrame { .. } => 0.2,
            MagicEdit::SetFreeze { .. } => 0.2,
            MagicEdit::SetMute { .. } => 0.12,
            MagicEdit::SetLoudness { .. } => 0.2,
            MagicEdit::AddMarker { .. } => 0.12,
            MagicEdit::SetZoom { .. } | MagicEdit::ClearZoom { .. } => 0.25,
            MagicEdit::SetInOut { .. } => 0.1,
            MagicEdit::AddTrack { .. } => 0.15,
            MagicEdit::Relayout { .. } => 0.42,
        }
    }

    /// Every clip this edit names (for dependency grouping and previews).
    pub fn clip_ids(&self) -> Vec<ClipId> {
        match self {
            MagicEdit::Place { clips, .. } => clips.iter().map(|clip| clip.id).collect(),
            MagicEdit::TrimHead { clips, .. }
            | MagicEdit::TrimTail { clips, .. }
            | MagicEdit::Move { clips, .. }
            | MagicEdit::Blade { clips, .. }
            | MagicEdit::Remove { clips, .. }
            | MagicEdit::SetSpeed { clips, .. }
            | MagicEdit::SetSpeedRamp { clips, .. }
            | MagicEdit::SetZoom { clips, .. }
            | MagicEdit::ClearZoom { clips, .. } => clips.clone(),
            MagicEdit::Type { clip, .. }
            | MagicEdit::Gain { clip, .. }
            | MagicEdit::FadeIn { clip, .. }
            | MagicEdit::FadeOut { clip, .. }
            | MagicEdit::Look { clip, .. }
            | MagicEdit::Grade { clip, .. }
            | MagicEdit::Transition { clip, .. }
            | MagicEdit::SetFreeze { clip, .. } => vec![*clip],
            MagicEdit::SetMute {
                target: MuteTarget::Clip { clip },
                ..
            } => vec![*clip],
            MagicEdit::SetMute { .. }
            | MagicEdit::SetFrame { .. }
            | MagicEdit::SetLoudness { .. }
            | MagicEdit::AddMarker { .. }
            | MagicEdit::SetInOut { .. }
            | MagicEdit::AddTrack { .. } => Vec::new(),
            MagicEdit::Relayout { items, .. } => items
                .iter()
                .flat_map(|item| item.clips.iter().copied())
                .collect(),
        }
    }

    /// Checks the edit's numbers before it is applied or serialized: no NaN
    /// or infinity, positive durations, sensible frame size.
    pub fn validate(&self) -> Result<()> {
        fn finite(value: f64, what: &str) -> Result<()> {
            if value.is_finite() {
                Ok(())
            } else {
                Err(MagicError::InvalidPlan(format!(
                    "{what} is not a number ({value})"
                )))
            }
        }
        match self {
            MagicEdit::Place { clips, .. } => {
                for clip in clips {
                    if !clip.start.is_finite()
                        || !clip.duration.is_finite()
                        || !clip.source_start.is_finite()
                        || !clip.speed.is_finite()
                        || !clip.gain_db.is_finite()
                        || !clip.fade_in.is_finite()
                        || !clip.fade_out.is_finite()
                    {
                        return Err(MagicError::InvalidPlan(
                            "a placed clip has a non-finite number".to_string(),
                        ));
                    }
                    if clip.duration <= 0.0 {
                        return Err(MagicError::InvalidPlan(
                            "a placed clip has no duration".to_string(),
                        ));
                    }
                    if clip.speed <= 0.0 {
                        return Err(MagicError::InvalidPlan(
                            "a placed clip has a non-positive speed".to_string(),
                        ));
                    }
                }
            }
            MagicEdit::TrimHead { from, to, .. } | MagicEdit::TrimTail { from, to, .. } => {
                finite(*from, "trim from")?;
                finite(*to, "trim to")?;
            }
            MagicEdit::Move {
                from, to, tracks, ..
            } => {
                finite(*from, "move from")?;
                finite(*to, "move to")?;
                for (clip, track) in tracks {
                    parse_uuid(clip, "move clip id")?;
                    parse_uuid(track, "move track id")?;
                }
            }
            MagicEdit::Blade {
                at, pieces, link, ..
            } => {
                finite(*at, "blade time")?;
                for (from, to) in pieces {
                    parse_uuid(from, "blade clip id")?;
                    parse_uuid(to, "blade piece id")?;
                }
                if let Some(link) = link {
                    parse_uuid(link, "blade link id")?;
                }
            }
            MagicEdit::Gain { from, to, .. } => {
                finite(*from, "gain from")?;
                finite(*to, "gain to")?;
            }
            MagicEdit::FadeIn { to, .. } | MagicEdit::FadeOut { to, .. } => {
                finite(*to, "fade")?;
                if *to < 0.0 {
                    return Err(MagicError::InvalidPlan(
                        "a fade cannot be negative".to_string(),
                    ));
                }
            }
            MagicEdit::Grade { to, .. } => finite(*to, "grade")?,
            MagicEdit::Transition { transition, .. } => {
                finite(transition.duration, "transition duration")?;
                if transition.duration <= 0.0 {
                    return Err(MagicError::InvalidPlan(
                        "a transition needs a positive duration".to_string(),
                    ));
                }
            }
            MagicEdit::SetSpeed { speed, .. } => {
                finite(*speed, "speed")?;
                if *speed <= 0.0 {
                    return Err(MagicError::InvalidPlan(
                        "speed must be positive".to_string(),
                    ));
                }
            }
            MagicEdit::SetSpeedRamp { ramp, .. } => {
                if let Some(ramp) = ramp {
                    ramp.validate()?;
                }
            }
            MagicEdit::SetFrame { width, height } => {
                if *width == 0 || *height == 0 || *width > 32_768 || *height > 32_768 {
                    return Err(MagicError::InvalidPlan(format!(
                        "frame size {width}x{height} is out of range"
                    )));
                }
            }
            MagicEdit::SetLoudness {
                target_lufs,
                true_peak_db,
            } => {
                finite(*target_lufs, "loudness target")?;
                finite(*true_peak_db, "true peak")?;
            }
            MagicEdit::AddMarker { time, .. } => finite(*time, "marker time")?,
            MagicEdit::SetZoom { scale, .. } => {
                finite(*scale, "zoom scale")?;
                if *scale <= 0.0 {
                    return Err(MagicError::InvalidPlan(
                        "zoom scale must be positive".to_string(),
                    ));
                }
            }
            MagicEdit::Relayout { items, .. } => {
                for item in items {
                    finite(item.start, "relayout start")?;
                }
            }
            MagicEdit::SetInOut {
                in_point,
                out_point,
            } => {
                if let Some(t) = in_point {
                    finite(*t, "in point")?;
                }
                if let Some(t) = out_point {
                    finite(*t, "out point")?;
                }
            }
            MagicEdit::Type { .. }
            | MagicEdit::Look { .. }
            | MagicEdit::SetFreeze { .. }
            | MagicEdit::SetMute { .. }
            | MagicEdit::ClearZoom { .. }
            | MagicEdit::AddTrack { .. }
            | MagicEdit::Remove { .. } => {}
        }
        Ok(())
    }
}

/// Parses a UUID from a JSON map key (accepts either case).
pub(crate) fn parse_uuid(text: &str, what: &str) -> Result<Uuid> {
    Uuid::parse_str(text).map_err(|error| {
        MagicError::InvalidPlan(format!("{what} \"{text}\" is not a UUID: {error}"))
    })
}

/// One built edit in the steps a person would take: the edit, the steps
/// that must finish before it, the cursor's extra wait, and the scheduled
/// timing the animation reads (`ChoreographedStep`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChoreographedStep {
    pub edit: MagicEdit,
    /// Indices of earlier steps this one waits for (`MagicTask.after`).
    #[serde(default)]
    pub after: Vec<usize>,
    /// Extra wait after its dependencies are done (`MagicTask.delay`).
    #[serde(default)]
    pub delay: f64,
    /// Cursor tag (`MagicEdit.label`); filled by [`MagicPlan::choreograph`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// How long the drag or click takes; filled by [`MagicPlan::choreograph`].
    #[serde(default, skip_serializing_if = "is_zero")]
    pub perform_time: f64,
    /// When the cursor starts, in seconds from the beginning of the run.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub at: f64,
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

/// An edit with the earlier steps it waits for (`MagicTask` in the original
/// `MagicPlan.swift`). In Rust it is [`ChoreographedStep`], which also
/// carries the cursor's label and scheduled timing.
pub type MagicTask = ChoreographedStep;

/// A finished edit plan: the edits that build the cut
/// (`MagicPlan { base, tasks }` in the original, with `base` passed
/// separately when applying).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MagicPlan {
    /// The request this plan came from, when a planner recorded it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    pub steps: Vec<ChoreographedStep>,
}

impl MagicPlan {
    /// A plan from steps as given (labels and timing are filled in by
    /// [`MagicPlan::choreograph`]).
    pub fn new(steps: Vec<ChoreographedStep>) -> MagicPlan {
        MagicPlan {
            prompt: None,
            steps,
        }
    }

    /// A plan that applies `edits` to `base` in order, computing the
    /// `after` dependencies from what each edit touches (like the original
    /// `MCPDraft.plan`).
    pub fn from_edits(base: &Project, edits: Vec<MagicEdit>) -> Result<MagicPlan> {
        crate::draft::plan_from_edits(base, edits)
    }

    /// The edits in order.
    pub fn edits(&self) -> impl Iterator<Item = &MagicEdit> {
        self.steps.iter().map(|step| &step.edit)
    }

    /// Whether the plan has nothing to do.
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// The undo label for applying this plan: `"Magic: <prompt>"` cut short,
    /// or `"Magic"` when the plan has no prompt.
    pub fn undo_label(&self, prompt: &str) -> String {
        let text = prompt.trim();
        if text.is_empty() {
            return "Magic".to_string();
        }
        let mut short: String = text.chars().take(60).collect();
        if text.chars().count() > 60 {
            short.push('…');
        }
        format!("Magic: {short}")
    }

    /// Checks every step: finite numbers, valid edits, `after` only points
    /// at earlier steps, delays and durations are not negative.
    pub fn validate(&self) -> Result<()> {
        for (index, step) in self.steps.iter().enumerate() {
            if !step.delay.is_finite() || step.delay < 0.0 {
                return Err(MagicError::InvalidPlan(format!(
                    "step {index}: delay {} is not a non-negative number",
                    step.delay
                )));
            }
            if !step.perform_time.is_finite() || step.perform_time < 0.0 {
                return Err(MagicError::InvalidPlan(format!(
                    "step {index}: perform_time {} is not a non-negative number",
                    step.perform_time
                )));
            }
            if !step.at.is_finite() || step.at < 0.0 {
                return Err(MagicError::InvalidPlan(format!(
                    "step {index}: at {} is not a non-negative number",
                    step.at
                )));
            }
            for &after in &step.after {
                if after >= index {
                    return Err(MagicError::InvalidPlan(format!(
                        "step {index}: waits for step {after}, which is not an earlier step"
                    )));
                }
            }
            step.edit.validate().map_err(|error| match error {
                MagicError::InvalidPlan(what) => {
                    MagicError::InvalidPlan(format!("step {index}: {what}"))
                }
                other => other,
            })?;
        }
        Ok(())
    }

    /// Fills `label`, `perform_time` and the scheduled `at` time of every
    /// step from its edit and its `after`/`delay` (the original
    /// `Choreographer`'s pure-data timing). Validates first.
    pub fn choreograph(&mut self) -> Result<()> {
        self.validate()?;
        for index in 0..self.steps.len() {
            let label = self.steps[index].edit.label();
            let perform_time = self.steps[index].edit.perform_time();
            let deps_end = self.steps[index]
                .after
                .iter()
                .filter_map(|&after| self.steps.get(after))
                .map(|step| step.at + step.perform_time)
                .fold(0.0_f64, f64::max);
            let step = &mut self.steps[index];
            step.label = label;
            step.perform_time = perform_time;
            step.at = deps_end + step.delay;
        }
        Ok(())
    }

    /// The steps without the timing decorations, for comparing plans.
    pub fn edits_vec(&self) -> Vec<MagicEdit> {
        self.steps.iter().map(|step| step.edit.clone()).collect()
    }
}

/// Every clip id a plan touches, for quick lookups.
pub fn plan_clip_ids(plan: &MagicPlan) -> BTreeSet<ClipId> {
    plan.steps
        .iter()
        .flat_map(|step| step.edit.clip_ids())
        .collect()
}

/// The original's easing curves (`MagicEase`), kept for animation consumers.
pub mod ease {
    /// Cubic ease-in-out (`MagicEase.inOut`).
    pub fn in_out(x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        if x < 0.5 {
            4.0 * x * x * x
        } else {
            1.0 - (-2.0 * x + 2.0).powi(3) / 2.0
        }
    }

    /// Cubic ease-out (`MagicEase.out`).
    pub fn out(x: f64) -> f64 {
        1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
    }
}

/// A repeatable random source (original `SeededRandom`), so the same
/// library always gives the same auto cut.
#[derive(Clone, Debug)]
pub struct SeededRandom {
    state: u64,
}

impl SeededRandom {
    /// A generator seeded with `seed`.
    pub fn new(seed: u64) -> SeededRandom {
        SeededRandom {
            state: seed.wrapping_add(0x9E37_79B9_7F4A_7C15),
        }
    }

    /// The next number in 0..1.
    pub fn next_f64(&mut self) -> f64 {
        self.state = self
            .state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.state >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_round_trip_through_json() {
        let clip = Clip {
            id: Uuid::new_v4(),
            track_id: Uuid::new_v4(),
            kind: ClipKind::Text,
            asset_id: None,
            start: 0.0,
            duration: 2.0,
            source_start: 0.0,
            speed: 1.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            link_id: None,
            other: BTreeMap::new(),
            ..Clip::default()
        };
        let id = Uuid::new_v4();
        let edits = vec![
            MagicEdit::Place {
                clips: vec![clip],
                asset: None,
            },
            MagicEdit::TrimHead {
                clips: vec![id],
                from: 0.0,
                to: 1.0,
            },
            MagicEdit::TrimTail {
                clips: vec![id],
                from: 4.0,
                to: 2.0,
            },
            MagicEdit::Move {
                clips: vec![id],
                from: 0.0,
                to: 1.0,
                tracks: BTreeMap::from([(id.to_string(), Uuid::new_v4().to_string())]),
            },
            MagicEdit::Blade {
                clips: vec![id],
                at: 1.0,
                pieces: BTreeMap::from([(id.to_string(), Uuid::new_v4().to_string())]),
                link: Some(Uuid::new_v4().to_string()),
            },
            MagicEdit::Remove {
                clips: vec![id],
                ripple: true,
            },
            MagicEdit::Type {
                clip: id,
                text: "Trip".to_string(),
            },
            MagicEdit::Gain {
                clip: id,
                from: 0.0,
                to: -2.0,
            },
            MagicEdit::FadeIn { clip: id, to: 0.3 },
            MagicEdit::FadeOut { clip: id, to: 0.5 },
            MagicEdit::Look {
                clip: id,
                name: "Warm film".to_string(),
            },
            MagicEdit::Grade {
                clip: id,
                key: MagicGradeKey::Exposure,
                to: 0.4,
            },
            MagicEdit::Transition {
                clip: id,
                transition: MagicTransition::dissolve(0.5),
            },
            MagicEdit::SetSpeed {
                clips: vec![id],
                speed: 2.0,
            },
            MagicEdit::SetSpeedRamp {
                clips: vec![id],
                ramp: Some(SpeedRamp {
                    in_from: 0.0,
                    in_to: 1.0,
                    out_from: 2.0,
                    out_to: 3.0,
                    start_speed: 0.5,
                    end_speed: 2.0,
                }),
            },
            MagicEdit::SetFrame {
                width: 1080,
                height: 1920,
            },
            MagicEdit::SetFreeze { clip: id, on: true },
            MagicEdit::SetMute {
                target: MuteTarget::Track {
                    track: Uuid::new_v4(),
                },
                muted: true,
            },
            MagicEdit::SetLoudness {
                target_lufs: -14.0,
                true_peak_db: -1.0,
            },
            MagicEdit::AddMarker {
                time: 1.0,
                name: "Intro".to_string(),
            },
            MagicEdit::SetZoom {
                clips: vec![id],
                scale: 2.0,
                mode: ZoomMode::In,
                smooth: true,
            },
            MagicEdit::ClearZoom { clips: vec![id] },
            MagicEdit::SetInOut {
                in_point: Some(1.0),
                out_point: Some(2.0),
            },
            MagicEdit::AddTrack {
                kind: TrackKind::Audio,
                track: Uuid::new_v4(),
            },
        ];
        for edit in edits {
            edit.validate().expect("valid edit");
            let json = serde_json::to_string(&edit).expect("serializes");
            let back: MagicEdit = serde_json::from_str(&json).expect("deserializes");
            assert_eq!(edit, back, "round trip of {json}");
        }
    }

    #[test]
    fn plan_round_trips_and_validates() {
        let id = Uuid::new_v4();
        let plan = MagicPlan {
            prompt: Some("hello".to_string()),
            steps: vec![
                ChoreographedStep {
                    edit: MagicEdit::Remove {
                        clips: vec![id],
                        ripple: true,
                    },
                    after: vec![],
                    delay: 0.0,
                    label: String::new(),
                    perform_time: 0.0,
                    at: 0.0,
                },
                ChoreographedStep {
                    edit: MagicEdit::AddMarker {
                        time: 1.0,
                        name: "Mark".to_string(),
                    },
                    after: vec![0],
                    delay: 0.25,
                    label: String::new(),
                    perform_time: 0.0,
                    at: 0.0,
                },
            ],
        };
        let json = serde_json::to_string(&plan).expect("serializes");
        let mut back: MagicPlan = serde_json::from_str(&json).expect("deserializes");
        assert_eq!(plan, back);
        back.choreograph().expect("choreographs");
        assert_eq!(back.steps[0].label, "Delete");
        assert_eq!(back.steps[1].label, "Marker");
        assert!((back.steps[1].at - (0.14 + 0.25)).abs() < 1e-9);
    }

    #[test]
    fn a_plan_waiting_for_a_later_step_is_invalid() {
        let plan = MagicPlan::new(vec![ChoreographedStep {
            edit: MagicEdit::AddMarker {
                time: 0.0,
                name: "x".to_string(),
            },
            after: vec![0],
            delay: 0.0,
            label: String::new(),
            perform_time: 0.0,
            at: 0.0,
        }]);
        assert!(matches!(plan.validate(), Err(MagicError::InvalidPlan(_))));
    }

    #[test]
    fn a_non_finite_number_is_refused() {
        let edit = MagicEdit::SetFrame {
            width: 0,
            height: 10,
        };
        assert!(matches!(edit.validate(), Err(MagicError::InvalidPlan(_))));
        let edit = MagicEdit::SetSpeed {
            clips: vec![],
            speed: f64::NAN,
        };
        assert!(matches!(edit.validate(), Err(MagicError::InvalidPlan(_))));
    }

    #[test]
    fn ease_curves_hit_their_ends() {
        assert_eq!(ease::in_out(0.0), 0.0);
        assert!((ease::in_out(1.0) - 1.0).abs() < 1e-12);
        assert!((ease::in_out(0.5) - 0.5).abs() < 1e-12);
        assert_eq!(ease::out(0.0), 0.0);
        assert!((ease::out(1.0) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn seeded_random_is_repeatable() {
        let mut a = SeededRandom::new(42);
        let mut b = SeededRandom::new(42);
        for _ in 0..10 {
            let x = a.next_f64();
            let y = b.next_f64();
            assert_eq!(x, y);
            assert!((0.0..1.0).contains(&x));
        }
    }
}

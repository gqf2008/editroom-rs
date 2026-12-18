//! Transitions between touching clips and the sound crossfade they imply,
//! translated from the original `Model/Project.swift` (`TransitionKind`,
//! `Transition`, `TransitionEdge`, `TransitionPlan`, `ReverseSource`,
//! `AudioCrossfade`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::serde_uuid;

/// The kind of transition into a clip (original `TransitionKind`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransitionKind {
    #[default]
    Dissolve,
    DipToBlack,
    Wipe,
}

impl TransitionKind {
    pub fn label(self) -> &'static str {
        match self {
            TransitionKind::Dissolve => "Dissolve",
            TransitionKind::DipToBlack => "Dip to Black",
            TransitionKind::Wipe => "Wipe",
        }
    }
}

/// A transition into a clip from the clip that ends where it starts, on the
/// same track (original `Transition`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    #[serde(default)]
    pub kind: TransitionKind,
    /// Seconds; may be shortened to what the clips allow.
    #[serde(default = "default_transition_duration")]
    pub duration: f64,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

fn default_transition_duration() -> f64 {
    0.5
}

impl Default for Transition {
    fn default() -> Self {
        Transition {
            kind: TransitionKind::Dissolve,
            duration: 0.5,
            other: BTreeMap::new(),
        }
    }
}

/// A stretch of time over which a clip is brought in or taken out by a
/// transition (original `TransitionEdge`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionEdge {
    pub start: f64,
    pub end: f64,
    pub kind: TransitionKind,
}

impl TransitionEdge {
    /// Progress 0...1 across the edge at time `t` (original `progress`).
    pub fn progress(&self, t: f64) -> f64 {
        ((t - self.start) / (self.end - self.start).max(1e-6)).clamp(0.0, 1.0)
    }
}

/// How transitions on either side of a clip change the way it's drawn
/// (original `TransitionPlan`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TransitionPlan {
    /// Seconds shown before the clip's start, from media before its in point.
    pub lead_in: f64,
    /// Seconds shown after its end, from media after its out point.
    pub tail_out: f64,
    pub reveal: Option<TransitionEdge>,
    pub conceal: Option<TransitionEdge>,
}

/// Where a transition sits on the timeline (original `transitionSpan`'s
/// return).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionSpan {
    pub start: f64,
    pub end: f64,
    /// True when the span ends at the cut (using media from before the
    /// incoming clip's in point), false when it starts at the cut.
    pub from_head: bool,
}

/// The footage a reversed clip was made from (original `ReverseSource`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReverseSource {
    #[serde(rename = "assetID", with = "serde_uuid")]
    pub asset_id: Uuid,
    #[serde(rename = "sourceStart", default)]
    pub source_start: f64,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

/// A timeline fade stretch; `power` is an equal-power curve (two sounds
/// crossing), otherwise a plain fade (original `AudioCrossfade`'s tuple).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FadeSpan {
    pub start: f64,
    pub end: f64,
    pub power: bool,
}

/// A clip's sound under its picture's transitions: played on before its
/// start or after its end and faded over them (original `AudioCrossfade`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AudioCrossfade {
    pub lead_in: f64,
    pub tail_out: f64,
    pub fade_in: Option<FadeSpan>,
    pub fade_out: Option<FadeSpan>,
}

impl AudioCrossfade {
    pub fn is_none(&self) -> bool {
        self.fade_in.is_none() && self.fade_out.is_none()
    }

    /// 0...1 at a time on the timeline (original `gain(at:)`).
    pub fn gain_at(&self, t: f64) -> f64 {
        let mut g = 1.0_f64;
        if let Some(f) = self.fade_in
            && f.end - f.start > 1e-6
        {
            let k = ((t - f.start) / (f.end - f.start)).clamp(0.0, 1.0);
            g = g.min(if f.power {
                (k * std::f64::consts::FRAC_PI_2).sin()
            } else {
                k
            });
        }
        if let Some(f) = self.fade_out
            && f.end - f.start > 1e-6
        {
            let k = ((f.end - t) / (f.end - f.start)).clamp(0.0, 1.0);
            g = g.min(if f.power {
                (k * std::f64::consts::FRAC_PI_2).sin()
            } else {
                k
            });
        }
        g
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transition_json_defaults_and_kinds() {
        let t: Transition = serde_json::from_str("{}").expect("default transition");
        assert_eq!(t.kind, TransitionKind::Dissolve);
        assert_eq!(t.duration, 0.5);
        let wipe: Transition =
            serde_json::from_str(r#"{"kind":"wipe","duration":1.25,"direction":"left"}"#)
                .expect("wipe");
        assert_eq!(wipe.kind, TransitionKind::Wipe);
        assert_eq!(wipe.duration, 1.25);
        assert_eq!(wipe.other.get("direction"), Some(&Value::from("left")));
        assert_eq!(
            serde_json::to_string(&TransitionKind::DipToBlack).expect("json"),
            "\"dipToBlack\""
        );
        assert_eq!(TransitionKind::DipToBlack.label(), "Dip to Black");
    }

    #[test]
    fn edge_progress_and_crossfade_gain() {
        let edge = TransitionEdge {
            start: 10.0,
            end: 12.0,
            kind: TransitionKind::Dissolve,
        };
        assert_eq!(edge.progress(9.0), 0.0);
        assert_eq!(edge.progress(11.0), 0.5);
        assert_eq!(edge.progress(12.0), 1.0);
        assert_eq!(edge.progress(20.0), 1.0);

        let x = AudioCrossfade {
            lead_in: 1.0,
            tail_out: 0.0,
            fade_in: Some(FadeSpan {
                start: 9.0,
                end: 11.0,
                power: true,
            }),
            fade_out: None,
        };
        assert_eq!(x.gain_at(9.0), 0.0);
        assert!((x.gain_at(10.0) - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-9);
        assert_eq!(x.gain_at(11.0), 1.0);
        assert_eq!(x.gain_at(12.0), 1.0);
        assert_eq!(
            x.gain_at(5.0),
            0.0,
            "before the crossfade starts the sound is out"
        );
        assert!(!x.is_none());
        assert!(AudioCrossfade::default().is_none());
    }

    #[test]
    fn reverse_source_round_trips_uuid() {
        let r: ReverseSource = serde_json::from_str(
            r#"{"assetID":"bbbbbbbb-b000-4000-8000-000000000001","sourceStart":2.5}"#,
        )
        .expect("reverse source");
        assert_eq!(r.source_start, 2.5);
        let json = serde_json::to_string(&r).expect("json");
        assert!(
            json.contains("BBBBBBBB-B000-4000-8000-000000000001"),
            "uppercase uuid: {json}"
        );
    }
}

//! Speed ramps and source↔timeline time mapping, translated from the
//! original `Model/SpeedRamp.swift`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A clip's speed changing over its footage: from `start_speed`, easing into
/// the clip's own speed between `in_from` and `in_to`, then easing out to
/// `end_speed` between `out_from` and `out_to`. Times are in the clip's
/// source seconds, so a trim or a split just shows a different part of the
/// same curve (original `SpeedRamp`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeedRamp {
    #[serde(rename = "inFrom", default)]
    pub in_from: f64,
    #[serde(rename = "inTo", default)]
    pub in_to: f64,
    #[serde(rename = "outFrom", default)]
    pub out_from: f64,
    #[serde(rename = "outTo", default)]
    pub out_to: f64,
    #[serde(rename = "startSpeed", default = "default_ramp_speed")]
    pub start_speed: f64,
    #[serde(rename = "endSpeed", default = "default_ramp_speed")]
    pub end_speed: f64,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

fn default_ramp_speed() -> f64 {
    1.0
}

impl SpeedRamp {
    /// Speed at a point in the footage, with `mid` the clip's own speed.
    /// Eased in log speed (original `speed(at:mid:)`).
    pub fn speed_at(&self, s: f64, mid: f64) -> f64 {
        if s < self.in_to {
            if s <= self.in_from {
                return self.start_speed;
            }
            return blend(
                self.start_speed,
                mid,
                (s - self.in_from) / (self.in_to - self.in_from),
            );
        }
        if s > self.out_from {
            if s >= self.out_to {
                return self.end_speed;
            }
            return blend(
                mid,
                self.end_speed,
                (s - self.out_from) / (self.out_to - self.out_from),
            );
        }
        mid
    }

    /// The fastest and slowest it plays (original `extremes`).
    pub fn extremes(&self, mid: f64) -> (f64, f64) {
        let lo = self.start_speed.min(mid).min(self.end_speed);
        let hi = self.start_speed.max(mid).max(self.end_speed);
        (lo, hi)
    }

    fn marks(&self) -> [f64; 4] {
        [self.in_from, self.in_to, self.out_from, self.out_to]
    }

    /// Timeline seconds to play footage from `s0` to `s1` (negative if `s1`
    /// is before `s0`) (original `span(from:to:mid:)`).
    pub fn span(&self, s0: f64, s1: f64, mid: f64) -> f64 {
        if s1 < s0 {
            return -self.span(s1, s0, mid);
        }
        let mut total = 0.0;
        let mut a = s0;
        for m in self.marks().into_iter().chain(std::iter::once(s1)) {
            if m > a {
                let b = m.min(s1);
                total += self.piece(a, b, mid);
                a = b;
                if a >= s1 {
                    break;
                }
            }
        }
        total
    }

    /// One stretch with no mark inside it: exact if the speed is constant,
    /// else Simpson's rule (original `piece`).
    fn piece(&self, a: f64, b: f64, mid: f64) -> f64 {
        if b <= a {
            return 0.0;
        }
        let va = self.speed_at(a, mid);
        let vb = self.speed_at(b, mid);
        let vm = self.speed_at((a + b) / 2.0, mid);
        if (va - vb).abs() < 1e-12 && (va - vm).abs() < 1e-12 {
            return (b - a) / va;
        }
        let n = 24;
        let h = (b - a) / n as f64;
        let mut sum = 1.0 / va + 1.0 / vb;
        for i in 1..n {
            let weight = if i % 2 == 0 { 2.0 } else { 4.0 };
            sum += weight / self.speed_at(a + i as f64 * h, mid);
        }
        sum * h / 3.0
    }

    /// The footage reached after playing `dt` timeline seconds from `s0`
    /// (backwards if `dt` is negative) (original `source(from:after:mid:)`).
    pub fn source_after(&self, s0: f64, dt: f64, mid: f64) -> f64 {
        if dt.abs() < 1e-12 {
            return s0;
        }
        let forward = dt > 0.0;
        let mut left = dt.abs();
        let mut a = s0;
        let mut stops: Vec<f64> = self
            .marks()
            .into_iter()
            .filter(|m| if forward { *m > s0 } else { *m < s0 })
            .collect();
        if forward {
            stops.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
        } else {
            stops.sort_by(|x, y| y.partial_cmp(x).unwrap_or(std::cmp::Ordering::Equal));
        }
        for m in stops {
            let t = self.span(a, m, mid).abs();
            if t >= left {
                return self.solve(a, m, left, mid);
            }
            left -= t;
            a = m;
        }
        let probe = if forward { a + 1e-9 } else { a - 1e-9 };
        let v = self.speed_at(probe, mid);
        a + if forward { 1.0 } else { -1.0 } * left * v
    }

    /// Within one stretch: the point `time` timeline seconds from `a`
    /// toward `b` (original `solve`).
    fn solve(&self, a: f64, b: f64, time: f64, mid: f64) -> f64 {
        let mut lo = 0.0;
        let mut hi = 1.0;
        for _ in 0..40 {
            let m = (lo + hi) / 2.0;
            if self.span(a, a + (b - a) * m, mid).abs() < time {
                lo = m;
            } else {
                hi = m;
            }
        }
        a + (b - a) * (lo + hi) / 2.0
    }

    /// The same curve with the footage measured from somewhere else
    /// (original `shifted(by:)`).
    pub fn shifted(&self, d: f64) -> SpeedRamp {
        SpeedRamp {
            in_from: self.in_from + d,
            in_to: self.in_to + d,
            out_from: self.out_from + d,
            out_to: self.out_to + d,
            start_speed: self.start_speed,
            end_speed: self.end_speed,
            other: self.other.clone(),
        }
    }

    /// The same curve measured from the other end of a file `length` long
    /// (original `mirrored(length:)`).
    pub fn mirrored(&self, length: f64) -> SpeedRamp {
        SpeedRamp {
            in_from: length - self.out_to,
            in_to: length - self.out_from,
            out_from: length - self.in_to,
            out_to: length - self.in_from,
            start_speed: self.end_speed,
            end_speed: self.start_speed,
            other: self.other.clone(),
        }
    }

    /// A ramp drawn over a clip's footage `s0...s1` from the inspector's
    /// graph (original `drawn(s0:s1:points:start:end:mid:)`). `None` when
    /// there is no ramp at either end.
    #[allow(clippy::too_many_arguments)]
    pub fn drawn(
        s0: f64,
        s1: f64,
        points: (f64, f64, f64, f64),
        start: f64,
        end: f64,
        mid: f64,
    ) -> Option<SpeedRamp> {
        let length = s1 - s0;
        let (p1, p2, p3, p4) = points;
        let has_in = p2 - p1 > 0.001;
        let has_out = p4 - p3 > 0.001;
        if !(has_in || has_out) || length <= 0.0 {
            return None;
        }
        let at = |f: f64| s0 + length * f.clamp(0.0, 1.0);
        let in_from = if has_in { at(p1) } else { s0 };
        let in_to = if has_in { at(p2) } else { s0 };
        let out_from = if has_out { in_to.max(at(p3)) } else { s1 };
        let out_to = if has_out { in_to.max(at(p4)) } else { s1 };
        Some(SpeedRamp {
            in_from,
            in_to,
            out_from,
            out_to,
            start_speed: if has_in { start } else { mid },
            end_speed: if has_out { end } else { mid },
            other: BTreeMap::new(),
        })
    }
}

fn blend(a: f64, b: f64, u: f64) -> f64 {
    let e = u * u * (3.0 - 2.0 * u);
    (a.ln() + (b.ln() - a.ln()) * e).exp()
}

/// Which footage a clip shows at each moment, for the renderer (original
/// `SourceClock`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceClock {
    pub start: f64,
    #[serde(rename = "sourceStart")]
    pub source_start: f64,
    pub speed: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp: Option<SpeedRamp>,
}

impl SourceClock {
    /// The clock of a clip: freeze frames hold `source_start` (speed 0, no
    /// ramp), every other clip plays at its speed and ramp.
    pub fn from_clip(clip: &crate::model::Clip) -> SourceClock {
        SourceClock {
            start: clip.start,
            source_start: clip.source_start,
            speed: if clip.is_freeze() { 0.0 } else { clip.speed },
            ramp: if clip.is_freeze() {
                None
            } else {
                clip.ramp.clone()
            },
        }
    }

    /// The footage at timeline time `t` (original `source(at:)`).
    pub fn source_at(&self, t: f64) -> f64 {
        match &self.ramp {
            None => self.source_start + (t - self.start) * self.speed,
            Some(ramp) => ramp.source_after(self.source_start, t - self.start, self.speed),
        }
    }

    /// Timeline seconds to play footage from `s0` to `s1`.
    pub fn timeline_span(&self, s0: f64, s1: f64) -> f64 {
        match &self.ramp {
            None => {
                if self.speed > 1e-9 {
                    (s1 - s0) / self.speed
                } else {
                    0.0
                }
            }
            Some(ramp) => ramp.span(s0, s1, self.speed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp() -> SpeedRamp {
        SpeedRamp {
            in_from: 1.0,
            in_to: 3.0,
            out_from: 7.0,
            out_to: 9.0,
            start_speed: 4.0,
            end_speed: 0.5,
            other: BTreeMap::new(),
        }
    }

    #[test]
    fn speed_at_blends_logarithmically_between_marks() {
        let r = ramp();
        assert_eq!(r.speed_at(0.0, 1.0), 4.0);
        assert_eq!(r.speed_at(1.0, 1.0), 4.0);
        assert_eq!(r.speed_at(3.0, 1.0), 1.0);
        assert_eq!(
            r.speed_at(5.0, 1.0),
            1.0,
            "the clip's own speed in the middle"
        );
        assert_eq!(r.speed_at(7.0, 1.0), 1.0);
        assert_eq!(r.speed_at(9.0, 1.0), 0.5);
        assert_eq!(r.speed_at(20.0, 1.0), 0.5);
        let mid = r.speed_at(2.0, 1.0);
        // Log-speed halfway = geometric mean of 4 and 1 = 2.
        assert!((mid - 2.0).abs() < 1e-9, "{mid}");
        assert_eq!(r.extremes(1.0), (0.5, 4.0));
    }

    #[test]
    fn span_and_source_after_invert_each_other() {
        let r = ramp();
        for &(s0, s1) in &[(0.0, 10.0), (2.0, 8.0), (1.0, 3.0), (8.0, 2.0)] {
            let dt = r.span(s0, s1, 1.0);
            let reached = r.source_after(s0, dt, 1.0);
            assert!(
                (reached - s1).abs() < 1e-5,
                "s0={s0} s1={s1} dt={dt} reached={reached}"
            );
        }
        // Constant-speed stretches are exact: 2 s at 1x = 2 s; 2 s at 0.5x = 4 s.
        assert!(
            (r.span(0.0, 1.0, 1.0) - 0.25).abs() < 1e-9,
            "1 s at 4x = 0.25 s"
        );
        let ease = r.span(0.0, 2.0, 1.0);
        assert!(ease > 0.5 && ease < 0.75, "the eased second second: {ease}");
        assert!((r.span(3.0, 7.0, 1.0) - 4.0).abs() < 1e-9);
        assert!((r.span(9.0, 11.0, 1.0) - 4.0).abs() < 1e-9);
        // Walking backwards reaches the same footage.
        let back = r.source_after(7.0, -r.span(3.0, 7.0, 1.0), 1.0);
        assert!((back - 3.0).abs() < 1e-5, "{back}");
        assert_eq!(r.source_after(4.0, 0.0, 1.0), 4.0);
    }

    #[test]
    fn shifted_mirrored_and_drawn() {
        let r = ramp();
        let s = r.shifted(0.5);
        assert_eq!(
            (s.in_from, s.in_to, s.out_from, s.out_to),
            (1.5, 3.5, 7.5, 9.5)
        );
        assert_eq!(s.speed_at(2.0, 1.0), r.speed_at(1.5, 1.0));
        let m = r.mirrored(10.0);
        assert_eq!(
            (m.in_from, m.in_to, m.out_from, m.out_to),
            (1.0, 3.0, 7.0, 9.0)
        );
        assert_eq!((m.start_speed, m.end_speed), (0.5, 4.0));
        let drawn =
            SpeedRamp::drawn(0.0, 10.0, (0.1, 0.2, 0.8, 0.9), 3.0, 0.5, 1.0).expect("drawn");
        assert!((drawn.in_from - 1.0).abs() < 1e-9);
        assert!((drawn.in_to - 2.0).abs() < 1e-9);
        assert!((drawn.out_from - 8.0).abs() < 1e-9);
        assert!((drawn.out_to - 9.0).abs() < 1e-9);
        assert_eq!((drawn.start_speed, drawn.end_speed), (3.0, 0.5));
        assert!(SpeedRamp::drawn(0.0, 10.0, (0.5, 0.5, 0.5, 0.5), 3.0, 0.5, 1.0).is_none());
        let only_out =
            SpeedRamp::drawn(0.0, 10.0, (0.0, 0.0, 0.8, 0.9), 3.0, 0.5, 1.0).expect("out");
        assert_eq!(only_out.start_speed, 1.0);
        assert_eq!(only_out.in_from, 0.0);
    }

    #[test]
    fn source_clock_linear_and_ramped() {
        let mut clip = crate::model::Clip {
            id: uuid::Uuid::new_v4(),
            track_id: uuid::Uuid::new_v4(),
            kind: crate::model::ClipKind::Video,
            asset_id: None,
            start: 10.0,
            duration: 4.0,
            source_start: 2.0,
            speed: 2.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            link_id: None,
            color: crate::text::Rgba::clip_default(),
            text: crate::text::TextStyle::default(),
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
            fade_in_curve: None,
            fade_out_curve: None,
            other: BTreeMap::new(),
        };
        let clock = SourceClock::from_clip(&clip);
        assert_eq!(clock.source_at(10.0), 2.0);
        assert_eq!(clock.source_at(11.0), 4.0);
        assert!((clock.timeline_span(2.0, 10.0) - 4.0).abs() < 1e-12);

        clip.ramp = Some(ramp());
        clip.speed = 1.0;
        let ramped = SourceClock::from_clip(&clip);
        assert!((ramped.source_at(11.0) - ramp().source_after(2.0, 1.0, 1.0)).abs() < 1e-12);

        clip.freeze = Some(true);
        let frozen = SourceClock::from_clip(&clip);
        assert_eq!(frozen.speed, 0.0);
        assert!(frozen.ramp.is_none());
        assert_eq!(frozen.source_at(13.5), 2.0);
    }
}

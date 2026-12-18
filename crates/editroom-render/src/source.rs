//! Source time mapping: constant speed, freeze frames, speed ramps and
//! reversing, ported from the original `Model/SpeedRamp.swift`
//! (`SpeedRamp`, `SourceClock`).
//!
//! Times are in the clip's source seconds for the ramp (so trimming just
//! shows a different part of the same curve); `SourceClock::source_time`
//! turns a timeline time into the file time to decode.

/// A clip's speed changing over its footage: from `start_speed`, easing into
/// the clip's own speed between `in_from` and `in_to`, then easing out to
/// `end_speed` between `out_from` and `out_to`. Times are in source seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpeedRamp {
    pub in_from: f64,
    pub in_to: f64,
    pub out_from: f64,
    pub out_to: f64,
    pub start_speed: f64,
    pub end_speed: f64,
}

impl SpeedRamp {
    /// Speed at a point in the footage, with `mid` the clip's own speed.
    /// Eased in log speed, so 100%→400% feels as even as 400%→100%.
    pub fn speed_at(&self, s: f64, mid: f64) -> f64 {
        if s < self.in_to {
            if s <= self.in_from {
                return self.start_speed.max(1e-6);
            }
            return blend_speeds(
                self.start_speed,
                mid,
                (s - self.in_from) / (self.in_to - self.in_from).max(1e-12),
            );
        }
        if s > self.out_from {
            if s >= self.out_to {
                return self.end_speed.max(1e-6);
            }
            return blend_speeds(
                mid,
                self.end_speed,
                (s - self.out_from) / (self.out_to - self.out_from).max(1e-12),
            );
        }
        mid
    }

    /// The fastest and slowest it plays.
    pub fn extremes(&self, mid: f64) -> (f64, f64) {
        let all = [self.start_speed, mid, self.end_speed];
        let lo = all.iter().cloned().fold(f64::INFINITY, f64::min);
        let hi = all.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        (lo, hi)
    }

    fn marks(&self) -> [f64; 4] {
        [self.in_from, self.in_to, self.out_from, self.out_to]
    }

    /// Timeline seconds to play footage from `s0` to `s1` (negative if `s1`
    /// is before `s0`).
    pub fn span(&self, from: f64, to: f64, mid: f64) -> f64 {
        if to < from {
            return -self.span(to, from, mid);
        }
        let mut total = 0.0;
        let mut a = from;
        for m in self.marks().into_iter().chain(std::iter::once(to)) {
            if m > a {
                let b = m.min(to);
                total += self.piece(a, b, mid);
                a = b;
                if a >= to {
                    break;
                }
            }
        }
        total
    }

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
        // Simpson's rule with 24 intervals, as the original.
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
    /// (backwards if `dt` is negative).
    pub fn source_from(&self, s0: f64, dt: f64, mid: f64) -> f64 {
        if dt.abs() < 1e-12 {
            return s0;
        }
        let forward = dt > 0.0;
        let mut left = dt.abs();
        let mut a = s0;
        let mut stops: Vec<f64> = self
            .marks()
            .into_iter()
            .filter(|&m| if forward { m > s0 } else { m < s0 })
            .collect();
        stops.sort_by(|x, y| {
            if forward {
                x.total_cmp(y)
            } else {
                y.total_cmp(x)
            }
        });
        for m in stops {
            let t = self.span(a, m, mid).abs();
            if t >= left {
                return self.solve(a, m, left, mid);
            }
            left -= t;
            a = m;
        }
        let v = self.speed_at(if forward { a + 1e-9 } else { a - 1e-9 }, mid);
        a + if forward { 1.0 } else { -1.0 } * left * v
    }

    /// Within one stretch: the point `time` timeline seconds from `a` toward `b`.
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

    /// The same curve with the footage measured from somewhere else.
    pub fn shifted(&self, d: f64) -> SpeedRamp {
        SpeedRamp {
            in_from: self.in_from + d,
            in_to: self.in_to + d,
            out_from: self.out_from + d,
            out_to: self.out_to + d,
            ..*self
        }
    }

    /// The same curve measured from the other end of a file `length` long.
    pub fn mirrored(&self, length: f64) -> SpeedRamp {
        SpeedRamp {
            in_from: length - self.out_to,
            in_to: length - self.out_from,
            out_from: length - self.in_to,
            out_to: length - self.in_from,
            start_speed: self.end_speed,
            end_speed: self.start_speed,
        }
    }

    /// A ramp drawn over footage `s0...s1`: each point is a fraction of the
    /// way across; `start` speed up to `points.0`, easing to `mid` by
    /// `points.1`, holding until `points.2`, then easing to `end` by
    /// `points.3`. `None` when there is no ramp at either end.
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
        if (!has_in && !has_out) || length <= 0.0 {
            return None;
        }
        let at = |f: f64| s0 + length * f.clamp(0.0, 1.0);
        let in_from = if has_in { at(p1) } else { s0 };
        let in_to = if has_in { at(p2) } else { s0 };
        let out_from = if has_out { at(p3).max(in_to) } else { s1 };
        let out_to = if has_out { at(p4).max(in_to) } else { s1 };
        Some(SpeedRamp {
            in_from,
            in_to,
            out_from,
            out_to,
            start_speed: if has_in { start } else { mid },
            end_speed: if has_out { end } else { mid },
        })
    }
}

fn blend_speeds(a: f64, b: f64, u: f64) -> f64 {
    let u = u.clamp(0.0, 1.0);
    let e = u * u * (3.0 - 2.0 * u);
    (a.max(1e-6).ln() + (b.max(1e-6).ln() - a.max(1e-6).ln()) * e).exp()
}

/// Which footage a clip shows at each moment: constant speed, freeze frame,
/// speed ramp, and (when `reversed` and a source length is known) mirrored
/// playback (`SourceClock` + `ScrubSource` in the original).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SourceClock {
    /// Timeline time of the clip's start (not the lead-in a transition may add).
    pub start: f64,
    /// Footage position at `start`.
    pub source_start: f64,
    /// Nominal speed; ignored when `freeze` is set.
    pub speed: f64,
    pub ramp: Option<SpeedRamp>,
    /// A freeze frame shows `source_start` for its whole length.
    pub freeze: bool,
    /// Plays the footage backwards: source time `s` becomes `length - s`.
    pub reversed: bool,
    /// The file's length, needed when `reversed`.
    pub source_length: Option<f64>,
}

impl SourceClock {
    /// The footage time to decode at timeline time `t` (any time, before or
    /// after the clip's own bounds too: transitions borrow lead-in/tail-out).
    pub fn source_time(&self, t: f64) -> f64 {
        let forward = if self.freeze {
            self.source_start
        } else if let Some(ramp) = &self.ramp {
            ramp.source_from(self.source_start, t - self.start, self.speed)
        } else {
            self.source_start + (t - self.start) * self.speed
        };
        if self.reversed
            && let Some(length) = self.source_length
        {
            return length - forward;
        }
        forward
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp() -> SpeedRamp {
        // Slow-motion in (0.5x → 1x over source [0, 1]), hold 1x, fast out
        // (1x → 2x over [3, 4]).
        SpeedRamp {
            in_from: 0.0,
            in_to: 1.0,
            out_from: 3.0,
            out_to: 4.0,
            start_speed: 0.5,
            end_speed: 2.0,
        }
    }

    #[test]
    fn constant_speed_maps_timeline_to_source() {
        let clock = SourceClock {
            start: 2.0,
            source_start: 5.0,
            speed: 2.0,
            ramp: None,
            freeze: false,
            reversed: false,
            source_length: None,
        };
        assert!((clock.source_time(2.0) - 5.0).abs() < 1e-9);
        assert!((clock.source_time(3.5) - 8.0).abs() < 1e-9);
        // Lead-in before the clip start reaches earlier source footage.
        assert!((clock.source_time(1.75) - 4.5).abs() < 1e-9);
    }

    #[test]
    fn freeze_holds_source_start_for_any_timeline_time() {
        let clock = SourceClock {
            start: 1.0,
            source_start: 3.25,
            speed: 1.0,
            ramp: None,
            freeze: true,
            reversed: false,
            source_length: None,
        };
        for t in [0.0, 1.0, 2.5, 100.0] {
            assert_eq!(clock.source_time(t), 3.25, "t={t}");
        }
    }

    #[test]
    fn freeze_ignores_speed_and_ramp() {
        let clock = SourceClock {
            start: 0.0,
            source_start: 7.0,
            speed: 4.0,
            ramp: Some(ramp()),
            freeze: true,
            reversed: false,
            source_length: None,
        };
        assert_eq!(clock.source_time(10.0), 7.0);
    }

    #[test]
    fn ramp_speeds_and_span_are_consistent() {
        let r = ramp();
        assert!((r.speed_at(0.0, 1.0) - 0.5).abs() < 1e-9);
        assert!(
            (r.speed_at(-2.0, 1.0) - 0.5).abs() < 1e-9,
            "before in_from holds start"
        );
        assert!(
            (r.speed_at(0.5, 1.0) - 0.5f64.sqrt()).abs() < 1e-6,
            "log midpoint of .5 and 1"
        );
        assert!((r.speed_at(1.0, 1.0) - 1.0).abs() < 1e-9);
        assert!((r.speed_at(2.0, 1.0) - 1.0).abs() < 1e-9);
        assert!((r.speed_at(4.0, 1.0) - 2.0).abs() < 1e-9);
        assert!((r.speed_at(9.0, 1.0) - 2.0).abs() < 1e-9);
        let (lo, hi) = r.extremes(1.0);
        assert_eq!((lo, hi), (0.5, 2.0));
        // Span of the slow-in stretch is longer than its footage (slow motion).
        let slow_span = r.span(0.0, 0.5, 1.0);
        assert!(
            slow_span > 0.5,
            "slow footage takes more timeline: {slow_span}"
        );
        // Span of the fast-out stretch is shorter than its footage.
        let fast_span = r.span(3.0, 4.0, 1.0);
        assert!(
            fast_span < 1.0 / 1.0,
            "fast footage takes less timeline: {fast_span}"
        );
        // The hold region is exactly 1:1.
        assert!((r.span(1.0, 3.0, 1.0) - 2.0).abs() < 1e-9);
    }

    #[test]
    fn ramp_source_from_inverts_span() {
        let r = ramp();
        for dt in [0.1, 0.4, 1.0, 2.5, 4.0, 6.0] {
            let s = r.source_from(0.0, dt, 1.0);
            let back = r.span(0.0, s, 1.0);
            assert!((back - dt).abs() < 1e-4, "dt={dt} s={s} back={back}");
        }
        // Backwards from inside the clip walks the same curve.
        let s0 = 3.5;
        let back = r.source_from(s0, -0.3, 1.0);
        assert!(back < s0);
        let forward = r.source_from(back, 0.3, 1.0);
        assert!((forward - s0).abs() < 1e-4);
        // Before in_from the speed is start_speed: 0.5, so 1 s of timeline is 0.5 s of footage.
        let s = r.source_from(-1.0, 1.0, 1.0);
        assert!((s - (-0.5)).abs() < 1e-9, "constant slow start: {s}");
    }

    #[test]
    fn clock_with_ramp_walks_footage_by_source_time() {
        let r = ramp();
        let clock = SourceClock {
            start: 4.0,
            source_start: 0.0,
            speed: 1.0,
            ramp: Some(r),
            freeze: false,
            reversed: false,
            source_length: None,
        };
        // At clip start the source is 0; after 1 s of timeline the footage has
        // advanced by the integral of the speed curve from 0, which is < 1.
        let t0 = clock.source_time(4.0);
        let t1 = clock.source_time(5.0);
        assert!(t0.abs() < 1e-9);
        assert!(
            t1 > 0.0 && t1 < 1.0,
            "slow-in advances less than real time: {t1}"
        );
        let expected = ramp().source_from(0.0, 1.0, 1.0);
        assert!((t1 - expected).abs() < 1e-9);
    }

    #[test]
    fn reversed_mirrors_time_when_length_is_known() {
        let clock = SourceClock {
            start: 0.0,
            source_start: 0.0,
            speed: 1.0,
            ramp: None,
            freeze: false,
            reversed: true,
            source_length: Some(10.0),
        };
        assert!((clock.source_time(0.0) - 10.0).abs() < 1e-9);
        assert!((clock.source_time(2.0) - 8.0).abs() < 1e-9);
        assert!((clock.source_time(10.0) - 0.0).abs() < 1e-9);
        // Without a known length reversing degrades to forward time.
        let no_len = SourceClock {
            source_length: None,
            ..clock
        };
        assert!((no_len.source_time(2.0) - 2.0).abs() < 1e-9);
    }

    #[test]
    fn shifted_mirrored_and_drawn_helpers() {
        let r = ramp();
        let shifted = r.shifted(10.0);
        assert!((shifted.speed_at(10.5, 1.0) - r.speed_at(0.5, 1.0)).abs() < 1e-9);
        let mirrored = r.mirrored(8.0);
        assert!((mirrored.speed_at(8.0 - 0.5, 1.0) - r.speed_at(0.5, 1.0)).abs() < 1e-6);
        assert_eq!(mirrored.start_speed, r.end_speed);
        assert_eq!(mirrored.end_speed, r.start_speed);
        let drawn =
            SpeedRamp::drawn(0.0, 10.0, (0.1, 0.3, 0.6, 0.8), 0.25, 4.0, 1.0).expect("ramp");
        assert!((drawn.start_speed - 0.25).abs() < 1e-9);
        assert!((drawn.end_speed - 4.0).abs() < 1e-9);
        assert!((drawn.in_from - 1.0).abs() < 1e-9);
        assert!((drawn.out_to - 8.0).abs() < 1e-9);
        assert!(SpeedRamp::drawn(0.0, 10.0, (0.0, 0.0, 1.0, 1.0), 2.0, 2.0, 1.0).is_none());
    }
}

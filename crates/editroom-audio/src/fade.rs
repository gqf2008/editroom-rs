//! Fade curves and gain conversion.
//!
//! Mirrors the original `FadeCurve` (`Model/Project.swift`): `linear`,
//! `easeIn` (exponential), `easeOut` (logarithmic) and `smooth` (S-curve).
//! `EqualPower` (`sin(x·π/2)`) is the curve the original uses when two
//! sounds cross-fade (`AudioCrossfade`); it is offered here as a fifth
//! choice for any fade.

/// A fade curve mapping progress `0..1` (silent → full) to a gain `0..1`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FadeCurve {
    #[default]
    Linear,
    /// Cubic rise (`x³`); the original labels it "Exponential".
    EaseIn,
    /// Cubic fall (`1 − (1 − x)³`); the original labels it "Logarithmic".
    EaseOut,
    /// Smoothstep (`x²(3 − 2x)`); the original labels it "S-Curve".
    Smooth,
    /// Constant-power cross-fade (`sin(x·π/2)`).
    EqualPower,
}

impl FadeCurve {
    /// Every curve, in the order the original lists them, plus equal-power.
    pub const ALL: [FadeCurve; 5] = [
        FadeCurve::Linear,
        FadeCurve::EaseIn,
        FadeCurve::EaseOut,
        FadeCurve::Smooth,
        FadeCurve::EqualPower,
    ];

    /// Maps fade progress (0 = silent, 1 = full) through the curve, clamped.
    pub fn apply(self, x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        match self {
            FadeCurve::Linear => x,
            FadeCurve::EaseIn => x * x * x,
            FadeCurve::EaseOut => 1.0 - (1.0 - x) * (1.0 - x) * (1.0 - x),
            FadeCurve::Smooth => x * x * (3.0 - 2.0 * x),
            FadeCurve::EqualPower => (x * std::f64::consts::FRAC_PI_2).sin(),
        }
    }

    /// The original's project-JSON key (`fadeInCurve` / `fadeOutCurve`
    /// values), if the curve exists in the original model. `EqualPower` is
    /// an audio-API-only extra (the original uses it internally for
    /// cross-fades, never in clip JSON) and returns `None`, so it can never
    /// be written into a project the original has to read back.
    pub fn key(self) -> Option<&'static str> {
        match self {
            FadeCurve::Linear => Some("linear"),
            FadeCurve::EaseIn => Some("easeIn"),
            FadeCurve::EaseOut => Some("easeOut"),
            FadeCurve::Smooth => Some("smooth"),
            FadeCurve::EqualPower => None,
        }
    }

    /// Reads a project-JSON curve key; `None` for anything unknown —
    /// including the audio-only `equalPower`, which is not a project value
    /// (the caller falls back to linear, the original's default when the
    /// key is absent).
    pub fn from_key(key: &str) -> Option<FadeCurve> {
        match key {
            "linear" => Some(FadeCurve::Linear),
            "easeIn" => Some(FadeCurve::EaseIn),
            "easeOut" => Some(FadeCurve::EaseOut),
            "smooth" => Some(FadeCurve::Smooth),
            _ => None,
        }
    }

    /// Human label, matching the inspector's names.
    pub fn label(self) -> &'static str {
        match self {
            FadeCurve::Linear => "Linear",
            FadeCurve::EaseIn => "Exponential",
            FadeCurve::EaseOut => "Logarithmic",
            FadeCurve::Smooth => "S-Curve",
            FadeCurve::EqualPower => "Equal Power",
        }
    }
}

/// Linear gain from a decibel value: `10^(db/20)`.
pub fn db_to_linear(db: f64) -> f64 {
    10.0_f64.powf(db / 20.0)
}

/// Decibels from a linear gain (0 or negative → −120 dB, like the
/// original's `db(_:)` helper).
pub fn linear_to_db(linear: f64) -> f64 {
    if linear > 0.0 {
        20.0 * linear.log10()
    } else {
        -120.0
    }
}

/// The fade gain of a clip spanning `[clip_start, clip_start + clip_duration)`
/// at timeline time `t`, `0..=1` (`Clip.fadeGain(at:)` in the original).
pub fn fade_gain(
    t: f64,
    clip_start: f64,
    clip_duration: f64,
    fade_in: f64,
    fade_out: f64,
    in_curve: FadeCurve,
    out_curve: FadeCurve,
) -> f64 {
    let clip_end = clip_start + clip_duration;
    let mut g = 1.0_f64;
    if fade_in > 0.0 {
        g = g.min(in_curve.apply((t - clip_start) / fade_in));
    }
    if fade_out > 0.0 {
        g = g.min(out_curve.apply((clip_end - t) / fade_out));
    }
    g.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, eps: f64) -> bool {
        (a - b).abs() <= eps
    }

    #[test]
    fn curves_map_endpoints_and_midpoints() {
        for curve in FadeCurve::ALL {
            assert!(close(curve.apply(0.0), 0.0, 1e-12), "{curve:?} at 0");
            assert!(close(curve.apply(1.0), 1.0, 1e-12), "{curve:?} at 1");
            // Clamping outside the range.
            assert_eq!(curve.apply(-1.0), curve.apply(0.0));
            assert_eq!(curve.apply(2.0), curve.apply(1.0));
        }
        assert!(close(FadeCurve::Linear.apply(0.25), 0.25, 1e-12));
        assert!(close(FadeCurve::EaseIn.apply(0.5), 0.125, 1e-12));
        assert!(close(FadeCurve::EaseOut.apply(0.5), 0.875, 1e-12));
        assert!(close(FadeCurve::Smooth.apply(0.5), 0.5, 1e-12));
        assert!(close(
            FadeCurve::EqualPower.apply(0.5),
            std::f64::consts::FRAC_1_SQRT_2,
            1e-12
        ));
    }

    #[test]
    fn curves_are_monotonic() {
        for curve in FadeCurve::ALL {
            let mut last = -1.0;
            for step in 0..=100 {
                let value = curve.apply(f64::from(step) / 100.0);
                assert!(value >= last - 1e-12, "{curve:?} fell at {step}");
                last = value;
            }
        }
    }

    #[test]
    fn keys_round_trip_and_unknown_is_none() {
        for curve in FadeCurve::ALL {
            match curve.key() {
                Some(key) => assert_eq!(FadeCurve::from_key(key), Some(curve)),
                None => assert_eq!(curve, FadeCurve::EqualPower),
            }
        }
        // EqualPower is audio-only: never a project JSON value.
        assert_eq!(FadeCurve::EqualPower.key(), None);
        assert_eq!(FadeCurve::from_key("equalPower"), None);
        assert_eq!(FadeCurve::from_key("bounce"), None);
        // The original's raw values are what the project JSON stores.
        assert_eq!(FadeCurve::from_key("easeIn"), Some(FadeCurve::EaseIn));
        assert_eq!(FadeCurve::from_key("easeOut"), Some(FadeCurve::EaseOut));
    }

    #[test]
    fn clip_fade_gain_follows_edges_and_curves() {
        // 2 s clip from 1 s: 0.5 s fade in (ease-in), 1 s fade out (linear).
        let g = |t: f64| fade_gain(t, 1.0, 2.0, 0.5, 1.0, FadeCurve::EaseIn, FadeCurve::Linear);
        assert!(close(g(1.0), 0.0, 1e-12));
        assert!(close(g(1.25), 0.125, 1e-12));
        assert!(close(g(1.5), 1.0, 1e-12), "fade-in ends at full level");
        assert!(close(g(2.0), 1.0, 1e-12));
        assert!(close(g(2.5), 0.5, 1e-12), "fade-out halfway");
        assert!(close(g(3.0), 0.0, 1e-12));
        // Both fades active at once: the smaller gain wins.
        // Both fades active at once: the smaller gain wins (each 0.625 here).
        let both = fade_gain(
            1.25,
            1.0,
            0.5,
            0.4,
            0.4,
            FadeCurve::Linear,
            FadeCurve::Linear,
        );
        assert!(close(both, 0.625, 1e-12), "both {both}");
    }

    #[test]
    fn db_conversion_round_trips() {
        assert!(close(db_to_linear(0.0), 1.0, 1e-12));
        assert!(close(db_to_linear(-6.0206), 0.5, 1e-4));
        assert!(close(linear_to_db(0.5), -6.0206, 1e-3));
        assert_eq!(linear_to_db(0.0), -120.0);
    }
}

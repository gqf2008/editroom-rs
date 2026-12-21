//! Live-mode lead: how far ahead of "now" the playhead is drawn.
//!
//! The lead is half of a frame's time on screen. Until the run has measured
//! its own refresh cadence the historical fallback is used (half of a 120 Hz
//! frame); after a few frames it follows half the median of the recent frame
//! intervals, so a 60 Hz window uses 8.33 ms and a 30 Hz window 16.67 ms.
//! An explicit `--lead-ms` always wins.

use std::collections::VecDeque;
use std::time::Duration;

use crate::stats::Summary;

/// Fallback lead (ms) until enough refresh intervals have been measured:
/// half of a 120 Hz refresh (the historical default, issue 22).
pub const FALLBACK_LEAD_MS: f64 = 1000.0 / 240.0;
/// Frame intervals kept for the median (about half a second at 60 Hz).
const WINDOW: usize = 31;
/// Fewest intervals before the measured estimate replaces the fallback.
const MIN_SAMPLES: usize = 5;

/// Where the live lead came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeadSource {
    /// An explicit `--lead-ms` was given.
    Flag,
    /// Half the median of the frame intervals measured at run time.
    Measured,
    /// The fallback (half of a 120 Hz refresh): too few intervals yet.
    Fallback,
}

impl LeadSource {
    /// The name written to `RESULT_JSON` (`default` = the fallback).
    pub fn name(self) -> &'static str {
        match self {
            Self::Flag => "flag",
            Self::Measured => "measured",
            Self::Fallback => "default",
        }
    }
}

/// Derives the lead (ms) from frame intervals: half the median interval,
/// the middle of a frame's time on screen. `None` until there are at least
/// `MIN_SAMPLES` finite, positive intervals.
pub fn lead_from_intervals(intervals_ms: &[f64]) -> Option<f64> {
    let valid: Vec<f64> = intervals_ms
        .iter()
        .copied()
        .filter(|ms| ms.is_finite() && *ms > 0.0)
        .collect();
    if valid.len() < MIN_SAMPLES {
        return None;
    }
    Some(Summary::of(&valid).p50 / 2.0)
}

/// Tracks the live lead over a run: the explicit `--lead-ms` when given,
/// otherwise half the median of the most recent frame intervals.
#[derive(Clone, Debug)]
pub struct LeadEstimator {
    explicit_ms: Option<f64>,
    recent: VecDeque<f64>,
    lead_ms: f64,
    source: LeadSource,
}

impl LeadEstimator {
    pub fn new(explicit_ms: Option<f64>) -> Self {
        match explicit_ms {
            Some(ms) => Self {
                explicit_ms: Some(ms),
                recent: VecDeque::new(),
                lead_ms: ms,
                source: LeadSource::Flag,
            },
            None => Self {
                explicit_ms: None,
                recent: VecDeque::new(),
                lead_ms: FALLBACK_LEAD_MS,
                source: LeadSource::Fallback,
            },
        }
    }

    /// Feeds one frame interval (ms since the previous frame) and updates
    /// the measured lead once there are enough samples.
    pub fn observe(&mut self, interval_ms: f64) {
        if self.explicit_ms.is_some() || !interval_ms.is_finite() || interval_ms <= 0.0 {
            return;
        }
        if self.recent.len() == WINDOW {
            self.recent.pop_front();
        }
        self.recent.push_back(interval_ms);
        let samples: Vec<f64> = self.recent.iter().copied().collect();
        if let Some(lead) = lead_from_intervals(&samples) {
            self.lead_ms = lead;
            self.source = LeadSource::Measured;
        }
    }

    /// The lead to draw with now.
    pub fn lead(&self) -> Duration {
        Duration::from_secs_f64(self.lead_ms / 1000.0)
    }

    /// The lead in milliseconds.
    pub fn lead_ms(&self) -> f64 {
        self.lead_ms
    }

    /// Whether the lead is the flag, the measurement or the fallback.
    pub fn source(&self) -> LeadSource {
        self.source
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f64, expected: f64, what: &str) {
        assert!(
            (actual - expected).abs() < 0.01,
            "{what}: {actual} vs {expected}"
        );
    }

    #[test]
    fn lead_is_half_the_median_frame_interval() {
        let sixty: Vec<f64> = vec![1000.0 / 60.0; 30];
        assert_close(
            lead_from_intervals(&sixty).expect("60 Hz"),
            8.3333,
            "60 Hz lead",
        );
        let thirty: Vec<f64> = vec![1000.0 / 30.0; 30];
        assert_close(
            lead_from_intervals(&thirty).expect("30 Hz"),
            16.6667,
            "30 Hz lead",
        );
        let one_twenty: Vec<f64> = vec![1000.0 / 120.0; 30];
        assert_close(
            lead_from_intervals(&one_twenty).expect("120 Hz"),
            4.1667,
            "120 Hz lead",
        );
    }

    #[test]
    fn jitter_and_late_frames_do_not_move_the_median() {
        // 60 Hz with spread jitter (-1.2 .. +1.2 ms, mean offset 0) and a few
        // late frames (25..60 ms): the median stays at the nominal period,
        // so the lead does.
        let base = 1000.0 / 60.0;
        let mut intervals = Vec::new();
        for index in 0..30 {
            let offset = (index % 5) as f64 - 2.0; // -2, -1, 0, 1, 2
            intervals.push(base + offset * 0.6);
        }
        intervals.extend([33.4, 40.0, 25.0, 50.0, 60.0]);
        let lead = lead_from_intervals(&intervals).expect("enough samples");
        assert_close(lead, 8.3333, "jittered 60 Hz lead");
    }

    #[test]
    fn too_few_samples_keep_the_fallback_until_measured() {
        let mut estimator = LeadEstimator::new(None);
        assert_eq!(estimator.source(), LeadSource::Fallback);
        assert_close(estimator.lead_ms(), FALLBACK_LEAD_MS, "fallback lead");
        assert_close(estimator.lead().as_secs_f64() * 1000.0, 4.1667, "fallback");
        for _ in 0..MIN_SAMPLES - 1 {
            estimator.observe(1000.0 / 30.0);
        }
        assert_eq!(estimator.source(), LeadSource::Fallback);
        assert_close(estimator.lead_ms(), FALLBACK_LEAD_MS, "still fallback");
        estimator.observe(1000.0 / 30.0);
        assert_eq!(estimator.source(), LeadSource::Measured);
        assert_close(estimator.lead_ms(), 16.6667, "30 Hz measured lead");
    }

    #[test]
    fn explicit_lead_ms_overrides_the_measurement() {
        let mut estimator = LeadEstimator::new(Some(4.167));
        assert_eq!(estimator.source(), LeadSource::Flag);
        for _ in 0..50 {
            estimator.observe(1000.0 / 30.0);
        }
        assert_eq!(estimator.source(), LeadSource::Flag);
        assert_close(estimator.lead_ms(), 4.167, "flag lead unchanged");
    }

    #[test]
    fn measurement_follows_a_refresh_rate_change() {
        let mut estimator = LeadEstimator::new(None);
        for _ in 0..20 {
            estimator.observe(1000.0 / 60.0);
        }
        assert_close(estimator.lead_ms(), 8.3333, "60 Hz phase");
        // The rolling window drains the 60 Hz samples after WINDOW frames.
        for _ in 0..WINDOW {
            estimator.observe(1000.0 / 30.0);
        }
        assert_eq!(estimator.source(), LeadSource::Measured);
        assert_close(estimator.lead_ms(), 16.6667, "30 Hz phase");
    }

    #[test]
    fn invalid_intervals_are_ignored() {
        let invalid = [f64::NAN, f64::INFINITY, 0.0, -16.0, 16.0];
        assert!(lead_from_intervals(&invalid).is_none());
        let mut estimator = LeadEstimator::new(None);
        for _ in 0..10 {
            estimator.observe(f64::NAN);
            estimator.observe(0.0);
            estimator.observe(-5.0);
        }
        assert_eq!(estimator.source(), LeadSource::Fallback);
    }
}

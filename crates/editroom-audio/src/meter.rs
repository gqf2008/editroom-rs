//! Level meters, ported from `Engine/Meters.swift` (`MeterReading`,
//! `MeterState.advance`) plus sample-level RMS and peak helpers.
//!
//! A meter holds the current level (falling at a fixed release per display
//! frame), the recent peak (held for 0.5 s, then falling), and a clip light
//! that lights while the signal is at full scale (≥ −0.1 dBFS). Values are
//! dBFS.

/// The bottom of the meter scale (`MeterState.floor`).
pub const FLOOR_DB: f64 = -60.0;
/// A reading at or above this lights the clip light (`reading >= -0.1`).
pub const CLIP_DB: f64 = -0.1;

/// One meter's reading (original `MeterReading`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeterReading {
    pub level_db: f64,
    pub peak_db: f64,
    /// Stays on once the signal reaches 0 dB, until the meter is reset.
    pub clipped: bool,
}

impl Default for MeterReading {
    fn default() -> Self {
        MeterReading {
            level_db: FLOOR_DB,
            peak_db: FLOOR_DB,
            clipped: false,
        }
    }
}

impl MeterReading {
    /// Whether the two readings differ enough to be worth redrawing
    /// (`MeterReading.differs`): > 0.2 dB on level or peak, or a clip
    /// light change.
    pub fn differs(&self, other: &MeterReading) -> bool {
        (self.level_db - other.level_db).abs() > 0.2
            || (self.peak_db - other.peak_db).abs() > 0.2
            || self.clipped != other.clipped
    }
}

/// One meter's state and how it advances (`MeterState` in the original).
///
/// Advance it once per display frame by handing the newest reading (dBFS)
/// and the current time in seconds. While playing, a level may fall by 4 dB
/// per frame and a held peak by 2 dB per frame; idle (scrubbing) the release
/// is 0.9 dB and peak fall 0.45 dB. Calling [`MeterState::advance`] with
/// `playing == false` clears the meter straight away, as the original does
/// when nothing is playing.
#[derive(Clone, Debug)]
pub struct MeterState {
    pub reading: MeterReading,
    /// How far the level may drop per frame.
    release_db_per_frame: f64,
    /// How fast a held peak falls after its hold.
    peak_fall_db_per_frame: f64,
    /// How long a peak holds before it starts to fall.
    peak_hold_secs: f64,
    hold_until: f64,
}

impl Default for MeterState {
    fn default() -> Self {
        MeterState::new()
    }
}

impl MeterState {
    pub const IDLE_RELEASE: f64 = 0.9;
    pub const PLAY_RELEASE: f64 = 4.0;
    pub const IDLE_PEAK_FALL: f64 = 0.45;
    pub const PLAY_PEAK_FALL: f64 = 2.0;
    pub const PEAK_HOLD_SECS: f64 = 0.5;

    pub fn new() -> MeterState {
        MeterState {
            reading: MeterReading::default(),
            release_db_per_frame: Self::IDLE_RELEASE,
            peak_fall_db_per_frame: Self::IDLE_PEAK_FALL,
            peak_hold_secs: Self::PEAK_HOLD_SECS,
            hold_until: 0.0,
        }
    }

    /// Empties the meter, clip light included (`stopped` in the original).
    pub fn reset(&mut self) {
        self.reading = MeterReading::default();
        self.hold_until = 0.0;
    }

    /// Advances the meter one display frame with the newest `reading_db`
    /// at time `now` (seconds). `playing == false` clears it; `quick` uses
    /// the fast playing release (also for scrubbing bursts).
    pub fn advance(&mut self, reading_db: f64, now: f64, playing: bool) -> MeterReading {
        self.advance_with(reading_db, now, playing, false)
    }

    /// Like [`MeterState::advance`], with `quick` forcing the fast
    /// release for short bursts (scrubbing).
    pub fn advance_with(
        &mut self,
        reading_db: f64,
        now: f64,
        playing: bool,
        quick: bool,
    ) -> MeterReading {
        if !playing {
            self.reset();
            return self.reading;
        }
        self.release_db_per_frame = if quick { 4.0 } else { Self::PLAY_RELEASE };
        self.peak_fall_db_per_frame = if quick { 2.0 } else { Self::PLAY_PEAK_FALL };
        // The original does not cap readings at 0 dBFS: a signal over full
        // scale reads positive (and lights the clip at >= −0.1 dBFS).
        let reading = if reading_db.is_finite() {
            reading_db.max(FLOOR_DB)
        } else {
            FLOOR_DB
        };
        let old = self.reading;
        let level = reading.max(FLOOR_DB.max(old.level_db - self.release_db_per_frame));
        let mut peak = old.peak_db;
        if reading >= old.peak_db {
            peak = reading;
            self.hold_until = now + self.peak_hold_secs;
        } else if now > self.hold_until {
            peak = FLOOR_DB.max(old.peak_db - self.peak_fall_db_per_frame);
        }
        self.reading = MeterReading {
            level_db: level,
            peak_db: peak,
            clipped: reading >= CLIP_DB,
        };
        self.reading
    }
}

/// The RMS level in dBFS of interleaved samples (all channels combined:
/// `10·log10(mean of squares)`), floored at −120 dB.
pub fn rms_db(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return -120.0;
    }
    let sum: f64 = samples
        .iter()
        .map(|v| {
            let x = f64::from(*v);
            x * x
        })
        .sum();
    let mean = sum / samples.len() as f64;
    if mean > 0.0 {
        (10.0 * mean.log10()).max(-120.0)
    } else {
        -120.0
    }
}

/// The largest absolute sample value in dBFS (floored at −120 dB).
pub fn sample_peak_db(samples: &[f32]) -> f64 {
    let peak = samples.iter().fold(0.0_f32, |acc, v| acc.max(v.abs()));
    if peak > 0.0 {
        (20.0 * f64::from(peak).log10()).max(-120.0)
    } else {
        -120.0
    }
}

/// `(rms_db, peak_db)` of a buffer of interleaved samples, the two numbers
/// a meter shows for it.
pub fn measure_levels(samples: &[f32]) -> (f64, f64) {
    (rms_db(samples), sample_peak_db(samples))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn close(a: f64, b: f64, eps: f64) -> bool {
        (a - b).abs() <= eps
    }

    #[test]
    fn rms_and_peak_of_a_sine_match_the_definition() {
        let rate = 48_000usize;
        let amplitude = 0.5_f32;
        let samples: Vec<f32> = (0..rate)
            .map(|i| (2.0 * PI * 1000.0 * i as f64 / rate as f64).sin() as f32 * amplitude)
            .collect();
        let (rms, peak) = measure_levels(&samples);
        // RMS = A/√2 → −9.03 dBFS; peak = A → −6.02 dBFS.
        assert!(close(rms, -9.0309, 0.01), "rms {rms}");
        assert!(close(peak, -6.0206, 0.01), "peak {peak}");
        assert_eq!(rms_db(&[]), -120.0);
        assert_eq!(sample_peak_db(&[0.0; 100]), -120.0);
        // Silent buffers sit at the floor.
        assert!(rms_db(&[0.0; 64]) <= -120.0);
    }

    #[test]
    fn level_falls_at_the_release_rate_while_playing() {
        let mut meter = MeterState::new();
        let r = meter.advance(-10.0, 0.0, true);
        assert!(close(r.level_db, -10.0, 1e-9));
        assert!(close(r.peak_db, -10.0, 1e-9));
        assert!(!r.clipped);
        // Reading drops to −40: the level follows at 4 dB per frame.
        let r = meter.advance(-40.0, 1.0 / 60.0, true);
        assert!(close(r.level_db, -14.0, 1e-9), "level {}", r.level_db);
        // The peak is held for 0.5 s, so it is still −10.
        assert!(close(r.peak_db, -10.0, 1e-9), "peak {}", r.peak_db);
        // After the hold it falls at 2 dB per frame.
        let r = meter.advance(-40.0, 0.6, true);
        assert!(close(r.peak_db, -12.0, 1e-9), "peak {}", r.peak_db);
        // The level never goes below the floor.
        let mut low = MeterState::new();
        low.advance(-59.9, 0.0, true);
        let r = low.advance(-59.9, 1.0 / 60.0, true);
        assert!(r.level_db >= FLOOR_DB - 1e-9, "floor {}", r.level_db);
    }

    #[test]
    fn clip_light_lights_at_full_scale_and_clears_when_idle() {
        let mut meter = MeterState::new();
        let r = meter.advance(-0.05, 0.0, true);
        assert!(r.clipped, "−0.05 dBFS lights the clip light");
        let r = meter.advance(-1.0, 1.0 / 60.0, true);
        assert!(!r.clipped, "lit only while the signal is at full scale");
        let r = meter.advance(0.2, 2.0 / 60.0, true);
        assert!(
            close(r.level_db, 0.2, 1e-9),
            "readings above 0 dBFS are kept"
        );
        assert_eq!(r.peak_db, 0.2);
        // Nothing playing: the meter empties at once.
        let r = meter.advance(0.0, 3.0 / 60.0, false);
        assert_eq!(r, MeterReading::default());
    }

    #[test]
    fn quick_release_and_differs() {
        let mut meter = MeterState::new();
        meter.advance(-10.0, 0.0, true);
        let r = meter.advance_with(-40.0, 0.01, true, true);
        assert!(close(r.level_db, -14.0, 1e-9));
        let a = MeterReading::default();
        let b = MeterReading {
            level_db: FLOOR_DB + 0.1,
            ..a
        };
        assert!(!a.differs(&b), "under 0.2 dB is not worth redrawing");
        let c = MeterReading { clipped: true, ..a };
        assert!(a.differs(&c));
        let d = MeterReading {
            peak_db: FLOOR_DB + 1.0,
            ..a
        };
        assert!(a.differs(&d));
    }
}

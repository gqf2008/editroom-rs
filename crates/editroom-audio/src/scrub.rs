//! The pure response of the audio scrubber, ported from
//! `Engine/AudioScrubber.swift`: each scrub position plays an 80 ms snippet
//! from the pre-rendered 32 kHz stereo mix, eased in over 96 frames and out
//! over its last 160 frames so a jump never clicks.

/// The scrub buffer's sample rate (`AudioScrubber.rate`).
pub const SCRUB_RATE: u32 = 32_000;
/// How long each scrub position keeps sounding (`AudioScrubber.snippet`).
pub const SCRUB_SNIPPET_SECS: f64 = 0.08;
/// Ease-in length in frames (`fade < 96`).
pub const SCRUB_FADE_IN_FRAMES: u32 = 96;
/// Ease-out length in frames (`remain < 160`).
pub const SCRUB_FADE_OUT_FRAMES: u32 = 160;

/// A rendered scrub buffer: interleaved stereo f32 at 32 kHz.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScrubBuffer {
    pub samples: Vec<f32>,
}

impl ScrubBuffer {
    pub fn new(samples: Vec<f32>) -> ScrubBuffer {
        ScrubBuffer { samples }
    }

    /// Number of stereo frames in the buffer.
    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }

    /// The peak level over `[time, time + seconds)`, 0…1 (`AudioScrubber.peak`).
    pub fn peak(&self, time: f64, seconds: f64) -> f32 {
        let total = self.frames();
        if total == 0 || !time.is_finite() || !seconds.is_finite() || time < 0.0 || seconds <= 0.0 {
            return 0.0;
        }
        let rate = f64::from(SCRUB_RATE);
        let start = time * rate;
        if start >= total as f64 {
            return 0.0;
        }
        let from = (start.floor() as usize).min(total);
        let end = (time + seconds) * rate;
        let to = if end.is_finite() {
            (end.ceil() as usize).min(total)
        } else {
            total
        };
        if to <= from {
            return 0.0;
        }
        self.samples[from * 2..to * 2]
            .iter()
            .fold(0.0_f32, |m, v| m.max(v.abs()))
    }

    /// A `frames`-long window of the scrub response starting at `time`:
    /// the 80 ms snippet eased in and out, silence after it — the same
    /// arithmetic as the original render callback, on f32 samples directly.
    pub fn burst(&self, time: f64, frames: usize) -> Vec<f32> {
        // Negative, NaN or absurdly large positions clamp to the buffer
        // (before it = start, past it = silence) and never panic.
        let count_frames = self.frames() as f64;
        let start = if time.is_finite() && time > 0.0 {
            (time * f64::from(SCRUB_RATE)).min(count_frames) as i64
        } else {
            0
        };
        let count = self.samples.len() as i64 / 2;
        let mut remaining = (SCRUB_SNIPPET_SECS * f64::from(SCRUB_RATE)) as i64;
        let mut fade = 0u32;
        let mut pos = start;
        let mut out = vec![0.0_f32; frames * 2];
        for frame in 0..frames {
            let i = frame * 2;
            if remaining > 0 && pos >= 0 && pos < count {
                let mut g = 1.0_f32;
                if fade < SCRUB_FADE_IN_FRAMES {
                    g = fade as f32 / SCRUB_FADE_IN_FRAMES as f32;
                    fade += 1;
                }
                if remaining < SCRUB_FADE_OUT_FRAMES as i64 {
                    g *= remaining as f32 / SCRUB_FADE_OUT_FRAMES as f32;
                }
                let base = (pos * 2) as usize;
                out[i] = self.samples[base] * g;
                out[i + 1] = self.samples[base + 1] * g;
                pos += 1;
                remaining -= 1;
            }
        }
        out
    }
}

/// The streaming state of a scrubber's render callback: where it reads,
/// how much of the snippet is left and how far the ease-in has got.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScrubPlayer {
    pub read_frame: i64,
    pub remaining: i64,
    pub fade_in: u32,
}

impl ScrubPlayer {
    /// Starts a fresh 80 ms burst at timeline time `time` (restarted on
    /// every scrub position change).
    pub fn play(&mut self, time: f64) {
        // Bounded so huge or non-finite positions cannot overflow later.
        let rate = f64::from(SCRUB_RATE);
        self.read_frame = if time.is_finite() && time > 0.0 {
            (time * rate).min(i64::MAX as f64 / 4.0) as i64
        } else {
            0
        };
        self.remaining = (SCRUB_SNIPPET_SECS * rate) as i64;
        self.fade_in = 0;
    }

    /// Stops any burst in flight.
    pub fn stop(&mut self) {
        self.remaining = 0;
    }

    /// Produces the next `frames` stereo frames from `buffer`, advancing
    /// the state — the original render callback minus the lock.
    pub fn process(&mut self, buffer: &[f32], frames: usize) -> Vec<f32> {
        let count = buffer.len() as i64 / 2;
        let mut out = vec![0.0_f32; frames * 2];
        for frame in 0..frames {
            let i = frame * 2;
            if self.remaining > 0 && self.read_frame >= 0 && self.read_frame < count {
                let mut g = 1.0_f32;
                if self.fade_in < SCRUB_FADE_IN_FRAMES {
                    g = self.fade_in as f32 / SCRUB_FADE_IN_FRAMES as f32;
                    self.fade_in += 1;
                }
                if self.remaining < SCRUB_FADE_OUT_FRAMES as i64 {
                    g *= self.remaining as f32 / SCRUB_FADE_OUT_FRAMES as f32;
                }
                let base = (self.read_frame * 2) as usize;
                out[i] = buffer[base] * g;
                out[i + 1] = buffer[base + 1] * g;
                self.read_frame += 1;
                self.remaining -= 1;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burst_last_eighty_ms_with_eased_edges_matches_the_buffer() {
        // A constant 0.5 buffer, 1 second long.
        let buffer = ScrubBuffer::new(vec![0.5_f32; 2 * SCRUB_RATE as usize]);
        let frames = 4000;
        let burst = buffer.burst(0.1, frames);
        assert_eq!(burst.len(), frames * 2);
        // 80 ms at 32 kHz = 2560 frames sound, the rest is silence.
        let sounding = 2560usize;
        // First frame: gain 0/96 → silent; frame 96 is at full gain.
        assert_eq!(burst[0], 0.0);
        assert!(
            (burst[96 * 2] - 0.5).abs() < 1e-6,
            "frame 96: {}",
            burst[96 * 2]
        );
        // Mid-snippet: full level.
        assert!((burst[1000 * 2] - 0.5).abs() < 1e-6);
        // Last frame of the snippet: remaining = 1 → gain 1/160.
        let last = (sounding - 1) * 2;
        let expected = 0.5 * 1.0 / 160.0;
        assert!(
            (burst[last] - expected).abs() < 1e-5,
            "tail {}",
            burst[last]
        );
        // After the snippet: silence.
        assert_eq!(burst[sounding * 2], 0.0);
        assert_eq!(burst[frames * 2 - 1], 0.0);
        // No click: every step is small compared to the full level.
        for pair in burst.as_chunks::<2>().0.windows(2) {
            assert!((pair[1][0] - pair[0][0]).abs() <= 0.5 / 96.0 + 1e-6);
        }
    }

    #[test]
    fn streaming_player_matches_the_buffer_burst() {
        let samples: Vec<f32> = (0..2 * SCRUB_RATE as usize)
            .map(|i| ((i / 2) as f32 * 0.001).sin() * 0.4)
            .collect();
        let buffer = ScrubBuffer::new(samples.clone());
        let mut player = ScrubPlayer::default();
        player.play(0.25);
        let streamed = player.process(&samples, 3000);
        let burst = buffer.burst(0.25, 3000);
        assert_eq!(streamed, burst);
        // After 2560 frames the burst is over and stays silent.
        let after = player.process(&samples, 500);
        assert!(after.iter().all(|v| *v == 0.0));
        // A new position restarts the burst.
        player.play(0.5);
        assert_eq!(player.remaining, 2560);
        assert_eq!(player.fade_in, 0);
        let again = player.process(&samples, 10);
        assert_eq!(again[0], 0.0, "ease-in restarts at zero");
        assert_ne!(again[2], 0.0);
        // Positions past the end produce silence, not a panic.
        player.play(99.0);
        let past = player.process(&samples, 64);
        assert!(past.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn peak_reads_a_short_stretch() {
        let mut samples = vec![0.0_f32; 2 * SCRUB_RATE as usize];
        // A 0.8 peak at 0.5 s, lasting 10 ms.
        for frame in (SCRUB_RATE as usize / 2)..(SCRUB_RATE as usize / 2 + 320) {
            samples[frame * 2] = 0.8;
            samples[frame * 2 + 1] = -0.4;
        }
        let buffer = ScrubBuffer::new(samples);
        assert!((buffer.peak(0.5, 0.05) - 0.8).abs() < 1e-6);
        assert_eq!(buffer.peak(0.0, 0.05), 0.0);
        assert_eq!(buffer.peak(-1.0, 0.05), 0.0);
        assert_eq!(buffer.peak(2.0, 0.05), 0.0);
        assert_eq!(buffer.frames(), SCRUB_RATE as usize);
        // Hostile inputs never panic.
        for bad in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            1.0e300,
            -1.0e300,
        ] {
            let _ = buffer.peak(bad, 0.05);
            let _ = buffer.peak(0.5, bad);
            let burst = buffer.burst(bad, 16);
            assert_eq!(burst.len(), 32);
            let mut player = ScrubPlayer::default();
            player.play(bad);
            assert_eq!(player.process(&buffer.samples, 16).len(), 32);
        }
        assert_eq!(buffer.peak(0.5, 0.0), 0.0);
        assert_eq!(buffer.peak(0.5, -1.0), 0.0);
    }
}

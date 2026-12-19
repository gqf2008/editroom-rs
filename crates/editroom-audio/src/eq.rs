//! The equalizer: a low cut plus three bands (low shelf, bell, high shelf)
//! as RBJ-cookbook biquads, ported from `Model/Equalizer.swift` and
//! `Engine/EqualizerFilter.swift`.
//!
//! New settings glide to their targets sample by sample (a ~3 ms time
//! constant, as the original's `vDSP_biquadm_SetTargetsDouble` does), so
//! changing a slider or crossing a clip boundary never clicks. When the
//! equalizer is switched off, the filters glide back to flat and keep
//! running for 50 ms while their state rings out (`fading`).

use std::f64::consts::PI;

/// One band as the filter plays it (original `Equalizer.Band`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EqBand {
    pub hz: f64,
    pub db: f64,
    /// How narrow the band is: higher is narrower.
    pub q: f64,
}

/// A clip's equalizer, matching the original `Equalizer` JSON model:
/// `on`, `cutRumble`, `bass`, `mid`, `treble` (dB in −12…12).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Equalizer {
    /// Off keeps the settings and leaves the sound alone.
    pub on: bool,
    /// High-pass under the rumble at 80 Hz.
    pub cut_rumble: bool,
    /// Below about 150 Hz, around 1 kHz, above about 5 kHz, in dB.
    pub bass: f64,
    pub mid: f64,
    pub treble: f64,
}

/// The built-in presets from `Equalizer.Preset`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EqPreset {
    ClearerVoice,
    BackgroundMusic,
    PhoneCall,
    Fuller,
    Crisper,
}

impl EqPreset {
    pub const ALL: [EqPreset; 5] = [
        EqPreset::ClearerVoice,
        EqPreset::BackgroundMusic,
        EqPreset::PhoneCall,
        EqPreset::Fuller,
        EqPreset::Crisper,
    ];

    pub fn title(self) -> &'static str {
        match self {
            EqPreset::ClearerVoice => "Clearer Voice",
            EqPreset::BackgroundMusic => "Background Music",
            EqPreset::PhoneCall => "Phone Call",
            EqPreset::Fuller => "Fuller",
            EqPreset::Crisper => "Crisper",
        }
    }

    /// The name agents use: `clearer_voice`, `background_music`, …
    pub fn key(self) -> String {
        self.title().to_lowercase().replace(' ', "_")
    }

    pub fn equalizer(self) -> Equalizer {
        match self {
            EqPreset::ClearerVoice => Equalizer::new(-2.0, 1.5, 2.5, true),
            EqPreset::BackgroundMusic => Equalizer::new(1.0, -4.0, 1.5, false),
            EqPreset::PhoneCall => Equalizer::new(-12.0, 4.0, -12.0, true),
            EqPreset::Fuller => Equalizer::new(3.0, -1.0, -3.0, false),
            EqPreset::Crisper => Equalizer::new(-1.0, 1.0, 4.0, false),
        }
    }
}

impl Default for Equalizer {
    fn default() -> Self {
        Equalizer {
            on: true,
            cut_rumble: false,
            bass: 0.0,
            mid: 0.0,
            treble: 0.0,
        }
    }
}

impl Equalizer {
    pub const DB_MIN: f64 = -12.0;
    pub const DB_MAX: f64 = 12.0;
    /// The low cut: a high-pass at this frequency, this Q.
    pub const RUMBLE_HZ: f64 = 80.0;
    pub const RUMBLE_Q: f64 = 0.71;
    pub const BAND_COUNT: usize = 3;
    /// A slider off zero by less than this is treated as flat.
    pub const FLAT_EPS: f64 = 0.001;

    pub fn new(bass: f64, mid: f64, treble: f64, cut_rumble: bool) -> Equalizer {
        Equalizer {
            on: true,
            cut_rumble,
            bass,
            mid,
            treble,
        }
    }

    /// The values clamped to the original's ±12 dB range.
    pub fn clamped(self) -> Equalizer {
        Equalizer {
            bass: self.bass.clamp(Self::DB_MIN, Self::DB_MAX),
            mid: self.mid.clamp(Self::DB_MIN, Self::DB_MAX),
            treble: self.treble.clamp(Self::DB_MIN, Self::DB_MAX),
            ..self
        }
    }

    /// A low shelf at 150 Hz, a broad bell at 1 kHz and a high shelf at 5 kHz
    /// (all Q 0.7), exactly the original's `bands`.
    pub fn bands(&self) -> [EqBand; Self::BAND_COUNT] {
        [
            EqBand {
                hz: 150.0,
                db: self.bass,
                q: 0.7,
            },
            EqBand {
                hz: 1000.0,
                db: self.mid,
                q: 0.7,
            },
            EqBand {
                hz: 5000.0,
                db: self.treble,
                q: 0.7,
            },
        ]
    }

    /// Whether it changes the sound: on, with the low cut or a slider off zero.
    pub fn active(&self) -> bool {
        self.on
            && (self.cut_rumble
                || self.bass.abs() > Self::FLAT_EPS
                || self.mid.abs() > Self::FLAT_EPS
                || self.treble.abs() > Self::FLAT_EPS)
    }

    /// The preset these settings are, if they match one (with `on` set).
    pub fn preset(&self) -> Option<EqPreset> {
        let mut with_on = *self;
        with_on.on = true;
        EqPreset::ALL.into_iter().find(|p| p.equalizer() == with_on)
    }
}

/// One biquad's normalised coefficients (`b0, b1, b2, a1, a2`, already
/// divided by `a0`), as in the original `EqualizerFilter.Co`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Biquad {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

impl Biquad {
    pub const FLAT: Biquad = Biquad {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    /// Frequency limited to 0.45 × rate, clear of Nyquist (the original's
    /// `angle`), then converted to radians.
    fn omega(hz: f64, rate: f64) -> f64 {
        2.0 * PI * hz.min(0.45 * rate) / rate
    }

    /// Peaking EQ bell (RBJ cookbook).
    pub fn bell(hz: f64, db: f64, q: f64, rate: f64) -> Biquad {
        let a = 10.0_f64.powf(db / 40.0);
        let w = Self::omega(hz, rate);
        let alpha = w.sin() / (2.0 * q);
        let c = w.cos();
        let a0 = 1.0 + alpha / a;
        Biquad {
            b0: (1.0 + alpha * a) / a0,
            b1: -2.0 * c / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: -2.0 * c / a0,
            a2: (1.0 - alpha / a) / a0,
        }
    }

    /// Low or high shelf (RBJ cookbook, same form as the original).
    pub fn shelf(high: bool, hz: f64, db: f64, q: f64, rate: f64) -> Biquad {
        let a = 10.0_f64.powf(db / 40.0);
        let w = Self::omega(hz, rate);
        let c = if high { -1.0 } else { 1.0 } * w.cos();
        let s = 2.0 * a.sqrt() * w.sin() / (2.0 * q);
        let a0 = (a + 1.0) + (a - 1.0) * c + s;
        let k = if high { -1.0 } else { 1.0 };
        Biquad {
            b0: a * ((a + 1.0) - (a - 1.0) * c + s) / a0,
            b1: k * 2.0 * a * ((a - 1.0) - (a + 1.0) * c) / a0,
            b2: a * ((a + 1.0) - (a - 1.0) * c - s) / a0,
            a1: k * -2.0 * ((a - 1.0) + (a + 1.0) * c) / a0,
            a2: ((a + 1.0) + (a - 1.0) * c - s) / a0,
        }
    }

    /// Second-order high-pass (the low cut at 80 Hz).
    pub fn high_pass(hz: f64, q: f64, rate: f64) -> Biquad {
        let w = Self::omega(hz, rate);
        let c = w.cos();
        let alpha = w.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Biquad {
            b0: (1.0 + c) / 2.0 / a0,
            b1: -(1.0 + c) / a0,
            b2: (1.0 + c) / 2.0 / a0,
            a1: -2.0 * c / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    /// Second-order low-pass (used by the voice enhancer's hiss cut).
    pub fn low_pass(hz: f64, q: f64, rate: f64) -> Biquad {
        let w = Self::omega(hz, rate);
        let c = w.cos();
        let alpha = w.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Biquad {
            b0: (1.0 - c) / 2.0 / a0,
            b1: (1.0 - c) / a0,
            b2: (1.0 - c) / 2.0 / a0,
            a1: -2.0 * c / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    /// The complex response at `hz`: magnitude and phase.
    pub fn response(&self, hz: f64, rate: f64) -> (f64, f64) {
        let w = 2.0 * PI * hz / rate;
        let (z1r, z1i) = (w.cos(), -w.sin());
        let (z2r, z2i) = (z1r * z1r - z1i * z1i, 2.0 * z1r * z1i);
        let num_r = self.b0 + self.b1 * z1r + self.b2 * z2r;
        let num_i = self.b1 * z1i + self.b2 * z2i;
        let den_r = 1.0 + self.a1 * z1r + self.a2 * z2r;
        let den_i = self.a1 * z1i + self.a2 * z2i;
        let den = den_r * den_r + den_i * den_i;
        let r = (num_r * den_r + num_i * den_i) / den;
        let i = (num_i * den_r - num_r * den_i) / den;
        (r.hypot(i), i.atan2(r))
    }

    /// Magnitude response in dB at `hz` at a 48 kHz rate.
    pub fn magnitude_db(&self, hz: f64) -> f64 {
        20.0 * self.response(hz, 48_000.0).0.max(1e-12).log10()
    }

    /// One sample through the transposed direct form II structure, the
    /// same equations as the original's `LoudnessMeter.Biquad.run`:
    /// `y = b0·x + z1; z1 = b1·x − a1·y + z2; z2 = b2·x − a2·y`.
    #[inline]
    pub fn step(&self, x: f64, z1: &mut f64, z2: &mut f64) -> f64 {
        let y = self.b0 * x + *z1;
        *z1 = self.b1 * x - self.a1 * y + *z2;
        *z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Per-channel biquad state.
#[derive(Clone, Copy, Debug, Default)]
struct SectionState {
    z1: f64,
    z2: f64,
}

/// The equalizer's sound: the low cut and the three bands as four filters
/// in a row, per channel, with parameters gliding sample by sample.
/// Not `Sync`: each stream owns its own, like the original.
#[derive(Clone, Debug)]
pub struct EqualizerFilter {
    channels: usize,
    rate: f64,
    /// What is being played now (None = flat).
    target_eq: Option<Equalizer>,
    /// Current coefficients per channel per section.
    current: Vec<[Biquad; 4]>,
    /// Target coefficients (shared by all channels).
    target: [Biquad; 4],
    state: Vec<[SectionState; 4]>,
    /// Next settings land at once: nothing has played yet or it jumped.
    jump: bool,
    /// Frames still to filter after the equalizer went, while the filters
    /// glide back to flat and ring out (50 ms at 48 kHz).
    fading: usize,
    /// Per-sample interpolation factor toward target coefficients
    /// (1 − e^(−1/(0.003·rate)), the original's ~3 ms target time constant).
    glide: f64,
    /// Nothing to do: the caller can leave the samples alone.
    passes: bool,
}

impl EqualizerFilter {
    /// A filter for `channels` interleaved channels at `rate` Hz.
    pub fn new(channels: usize, rate: f64) -> EqualizerFilter {
        let channels = channels.max(1);
        let rate = if rate > 0.0 { rate } else { 48_000.0 };
        let glide = if rate.is_finite() {
            1.0 - (-1.0 / (0.003 * rate)).exp()
        } else {
            0.0
        };
        let glide = if glide.is_finite() && glide > 0.0 {
            glide
        } else {
            0.0
        };
        EqualizerFilter {
            channels,
            rate,
            target_eq: None,
            current: vec![[Biquad::FLAT; 4]; channels],
            target: [Biquad::FLAT; 4],
            state: vec![[SectionState::default(); 4]; channels],
            jump: true,
            fading: 0,
            glide,
            passes: true,
        }
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn rate(&self) -> f64 {
        self.rate
    }

    /// Nothing to do right now (flat and not fading).
    pub fn passes(&self) -> bool {
        self.passes
    }

    /// The settings to play. `None`, or an equalizer that is off or flat,
    /// leaves the sound alone.
    pub fn set(&mut self, eq: Option<Equalizer>) {
        let live = eq.filter(|eq| eq.active()).map(|eq| eq.clamped());
        if live == self.target_eq {
            return;
        }
        if live.is_none() && !self.jump {
            self.fading = (0.05 * self.rate.max(48_000.0)) as usize;
        }
        self.target_eq = live;
        self.target = coefficients(live, self.rate);
        self.passes = self.target_eq.is_none() && self.fading == 0;
    }

    /// Forgets what went through and jumps to the target settings: for a
    /// jump to another place in the sound.
    pub fn reset(&mut self) {
        for channel in &mut self.state {
            channel.fill(SectionState::default());
        }
        self.jump = true;
        self.fading = 0;
        self.current.fill(self.target);
        self.passes = self.target_eq.is_none();
    }

    /// Filters `frames` frames of interleaved samples in place.
    ///
    /// Once the equalizer is off, only its 50 ms ring-out tail (`fading`
    /// frames) is filtered and everything after passes untouched. The tail
    /// is counted out frame by frame, so where the caller splits the sound
    /// into chunks does not matter: a chunked stream and one whole buffer
    /// produce the same samples, bit for bit.
    pub fn process(&mut self, samples: &mut [f32], frames: usize) {
        let channels = self.channels;
        if frames == 0 || samples.len() < frames * channels {
            return;
        }
        if self.passes {
            return;
        }
        if self.target_eq.is_none() {
            // Only the ring-out tail is left to filter; after it the sound
            // is untouched (and `passes` turns true below).
            let tail = frames.min(self.fading);
            if tail == 0 {
                self.snap_flat();
                return;
            }
            self.process_tail(samples, tail);
            return;
        }
        self.process_active(samples, frames);
    }

    /// The `fading`-frame ring-out after the equalizer went: glide to flat,
    /// then snap and pass.
    fn process_tail(&mut self, samples: &mut [f32], frames: usize) {
        self.process_active(samples, frames);
        self.fading = self.fading.saturating_sub(frames);
        if self.fading == 0 {
            self.snap_flat();
        }
    }

    fn snap_flat(&mut self) {
        let flat = [Biquad::FLAT, Biquad::FLAT, Biquad::FLAT, Biquad::FLAT];
        self.current.fill(flat);
        for channel in &mut self.state {
            channel.fill(SectionState::default());
        }
        self.fading = 0;
        self.passes = true;
    }

    fn process_active(&mut self, samples: &mut [f32], frames: usize) {
        let channels = self.channels;
        let jumping = self.jump;
        self.jump = false;
        for frame in 0..frames {
            let base = frame * channels;
            for ch in 0..channels {
                let mut x = f64::from(samples[base + ch]);
                for s in 0..4 {
                    let current = &mut self.current[ch][s];
                    if jumping || self.glide == 0.0 {
                        *current = self.target[s];
                    } else {
                        let target = self.target[s];
                        let g = self.glide;
                        current.b0 += (target.b0 - current.b0) * g;
                        current.b1 += (target.b1 - current.b1) * g;
                        current.b2 += (target.b2 - current.b2) * g;
                        current.a1 += (target.a1 - current.a1) * g;
                        current.a2 += (target.a2 - current.a2) * g;
                    }
                    let coeff = *current;
                    let state = &mut self.state[ch][s];
                    x = coeff.step(x, &mut state.z1, &mut state.z2);
                }
                samples[base + ch] = x as f32;
            }
        }
        if self.target_eq.is_some() && self.glide == 0.0 {
            self.jump = true;
        }
    }

    /// Filters interleaved samples that start at timeline time `at`, each
    /// stretch with its own settings (and none between them), gliding from
    /// one to the next — the original `EqualizerFilter.process(_:frames:channels:rate:at:spans:)`.
    pub fn process_spans(
        &mut self,
        samples: &mut [f32],
        frames: usize,
        at: f64,
        spans: &[(f64, f64, Equalizer)],
    ) {
        if frames == 0 {
            return;
        }
        let channels = self.channels;
        let rate = self.rate;
        let mut done = 0usize;
        while done < frames {
            let now = at + done as f64 / rate;
            // The same boundary epsilon on both sides: a boundary within
            // 1e-9 s of `now` is already behind us, so a stretch that ends
            // on a frame boundary (0.1 s + 1.3 s = 1.4 s = frame 67200)
            // turns off at that frame instead of running on to the end of
            // the buffer (which a chunked stream and one whole buffer
            // would disagree about).
            let span = spans
                .iter()
                .find(|(start, end, _)| now >= *start - 1e-9 && now < *end - 1e-9);
            let next = spans
                .iter()
                .flat_map(|(start, end, _)| [*start, *end])
                .filter(|boundary| *boundary > now + 1e-9)
                .fold(f64::INFINITY, f64::min);
            let n = if next.is_finite() {
                // A frame belongs to this stretch while its time is before
                // `next - 1e-9` (the epsilon the span lookup uses), counted
                // on the absolute frame grid: a boundary that falls on a
                // frame — clip starts and durations are often whole frames —
                // is the same frame in one whole buffer and in chunks.
                let boundary_frame = ((next - at) * rate - 1e-9 * rate).ceil();
                let until = (boundary_frame - done as f64).max(1.0) as usize;
                until.min(frames - done)
            } else {
                frames - done
            };
            self.set(span.map(|(_, _, eq)| *eq));
            let slice = &mut samples[done * channels..(done + n) * channels];
            self.process(slice, n);
            done += n;
        }
    }
}

/// Every section's coefficients for the given equalizer: low cut, bass
/// shelf, mid bell, treble shelf; flat where not in use.
fn coefficients(eq: Option<Equalizer>, rate: f64) -> [Biquad; 4] {
    let mut one = [Biquad::FLAT; 4];
    if let Some(eq) = eq {
        if eq.cut_rumble {
            one[0] = Biquad::high_pass(Equalizer::RUMBLE_HZ, Equalizer::RUMBLE_Q, rate);
        }
        for (i, band) in eq.bands().iter().enumerate() {
            if band.db.abs() > Equalizer::FLAT_EPS {
                one[i + 1] = match i {
                    0 => Biquad::shelf(false, band.hz, band.db, band.q, rate),
                    1 => Biquad::bell(band.hz, band.db, band.q, rate),
                    _ => Biquad::shelf(true, band.hz, band.db, band.q, rate),
                };
            }
        }
    }
    one
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    fn gain_db_at(eq: Equalizer, hz: f64) -> f64 {
        coefficients(Some(eq.clamped()), RATE)
            .iter()
            .map(|b| b.magnitude_db(hz))
            .sum()
    }

    /// Runs a sine through the filter (long enough to settle) and returns
    /// the output/input RMS ratio in dB.
    fn measured_gain_db(eq: Equalizer, hz: f64) -> f64 {
        let frames = 48_000usize * 2;
        let mut mono = vec![0.0_f32; frames];
        for (i, sample) in mono.iter_mut().enumerate() {
            *sample = (2.0 * PI * hz * i as f64 / RATE).sin() as f32 * 0.25;
        }
        let input = mono.clone();
        let mut filter = EqualizerFilter::new(1, RATE);
        filter.set(Some(eq));
        filter.process(&mut mono, frames);
        // Measure the last second (after the parameter glide and any ringing).
        let tail = &frames - 48_000;
        let rms = |x: &[f32]| -> f64 {
            (x[tail..]
                .iter()
                .map(|v| f64::from(*v) * f64::from(*v))
                .sum::<f64>()
                / 48_000.0)
                .sqrt()
        };
        let out = rms(&mono);
        let inp = rms(&input);
        20.0 * (out / inp).max(1e-12).log10()
    }

    #[test]
    fn presets_match_the_original() {
        assert_eq!(
            EqPreset::ClearerVoice.equalizer(),
            Equalizer::new(-2.0, 1.5, 2.5, true)
        );
        assert_eq!(
            EqPreset::BackgroundMusic.equalizer(),
            Equalizer::new(1.0, -4.0, 1.5, false)
        );
        assert_eq!(
            EqPreset::PhoneCall.equalizer(),
            Equalizer::new(-12.0, 4.0, -12.0, true)
        );
        assert_eq!(
            EqPreset::Fuller.equalizer(),
            Equalizer::new(3.0, -1.0, -3.0, false)
        );
        assert_eq!(
            EqPreset::Crisper.equalizer(),
            Equalizer::new(-1.0, 1.0, 4.0, false)
        );
        assert_eq!(EqPreset::ClearerVoice.key(), "clearer_voice");
        assert_eq!(EqPreset::BackgroundMusic.key(), "background_music");
        for preset in EqPreset::ALL {
            assert_eq!(preset.equalizer().preset(), Some(preset));
        }
        assert_eq!(Equalizer::default().preset(), None, "flat is no preset");
        assert!(!Equalizer::default().active());
        assert!(
            !Equalizer {
                on: false,
                ..Equalizer::new(6.0, 6.0, 6.0, true)
            }
            .active()
        );
        assert!(Equalizer::new(0.0, 0.0, 0.0, true).active());
        assert_eq!(
            Equalizer::new(99.0, -99.0, 0.0, false).clamped(),
            Equalizer::new(12.0, -12.0, 0.0, false)
        );
    }

    #[test]
    fn band_response_matches_the_rbj_design_within_half_a_db() {
        // Each band at its centre frequency, +6 dB. A shelf's corner
        // frequency is its half-gain point (+3 dB), and it settles at +6 dB
        // well past the corner.
        let bass = Equalizer::new(6.0, 0.0, 0.0, false);
        assert!(
            (gain_db_at(bass, 150.0) - 3.0).abs() < 0.5,
            "bass shelf half-gain at 150 Hz"
        );
        assert!(
            (gain_db_at(bass, 30.0) - 6.0).abs() < 0.5,
            "bass shelf +6 dB at 30 Hz"
        );
        let mid = Equalizer::new(0.0, 6.0, 0.0, false);
        assert!(
            (gain_db_at(mid, 1000.0) - 6.0).abs() < 0.5,
            "mid bell at 1 kHz"
        );
        let treble = Equalizer::new(0.0, 0.0, 6.0, false);
        assert!(
            (gain_db_at(treble, 5000.0) - 3.0).abs() < 0.5,
            "treble shelf half-gain at 5 kHz"
        );
        assert!(
            (gain_db_at(treble, 12_000.0) - 6.0).abs() < 0.5,
            "treble shelf +6 dB at 12 kHz"
        );
        // Low cut: 80 Hz high-pass (−24 dB an octave below 80 Hz, about −12 dB at 40 Hz).
        let rumble = Equalizer::new(0.0, 0.0, 0.0, true);
        let cut = gain_db_at(rumble, 20.0);
        assert!(cut < -20.0, "20 Hz cut {cut} dB");
        assert!(
            gain_db_at(rumble, 1000.0).abs() < 0.1,
            "1 kHz passes the low cut"
        );
        // Flat settings change nothing.
        for hz in [50.0, 500.0, 5000.0] {
            assert_eq!(gain_db_at(Equalizer::default(), hz), 0.0);
        }
    }

    #[test]
    fn filtered_sine_measures_the_designed_gain() {
        let mid_boost = Equalizer::new(0.0, 6.0, 0.0, false);
        let measured = measured_gain_db(mid_boost, 1000.0);
        assert!(
            (measured - 6.0).abs() < 0.5,
            "1 kHz sine through +6 dB bell measured {measured} dB"
        );
        let rumble_cut = Equalizer::new(0.0, 0.0, 0.0, true);
        let cut = measured_gain_db(rumble_cut, 30.0);
        assert!(cut < -15.0, "30 Hz through low cut measured {cut} dB");
        let full = EqPreset::PhoneCall.equalizer();
        let at_1k = measured_gain_db(full, 1000.0);
        assert!(
            (at_1k - 4.0).abs() < 0.7,
            "phone-call preset at 1 kHz measured {at_1k} dB"
        );
    }

    #[test]
    fn extreme_settings_stay_finite_and_bounded() {
        let mut samples: Vec<f32> = (0..48_000 * 2)
            .map(|i| {
                let t = i as f64 / RATE;
                ((t * 997.0 * 2.0 * PI).sin() * 0.7
                    + (t * 61.0 * 2.0 * PI).sin() * 0.3
                    + if i % 211 == 0 { 0.2 } else { 0.0 }) as f32
            })
            .collect();
        let mut filter = EqualizerFilter::new(1, RATE);
        let mut peak = 0.0_f32;
        for (n, eq) in [
            Equalizer::new(12.0, 12.0, 12.0, true),
            Equalizer::new(-12.0, -12.0, -12.0, true),
            Equalizer::new(12.0, -12.0, 12.0, false),
        ]
        .into_iter()
        .enumerate()
        {
            filter.set(Some(eq));
            let slice = &mut samples[n * 32_000..(n + 1) * 32_000];
            filter.process(slice, slice.len());
            for value in slice.iter() {
                assert!(value.is_finite(), "non-finite output at block {n}");
                peak = peak.max(value.abs());
            }
        }
        assert!(peak < 8.0, "extreme boost should not blow up: peak {peak}");
    }

    #[test]
    fn parameter_changes_glide_without_clicking() {
        // A 1 kHz sine at 0.4; change the EQ half way. The steady-state
        // sample-to-sample step is 2π·1000/48000·0.4 ≈ 0.052; a click would
        // show as a step far above the sine's own slope.
        let frames = 9_600usize; // 200 ms
        let mut samples: Vec<f32> = (0..frames)
            .map(|i| (2.0 * PI * 1000.0 * i as f64 / RATE).sin() as f32 * 0.4)
            .collect();
        let mut filter = EqualizerFilter::new(1, RATE);
        filter.set(Some(Equalizer::default()));
        filter.set(Some(Equalizer::new(0.0, 3.0, 0.0, false)));
        let first = &mut samples[..4_800];
        filter.process(first, first.len());
        filter.set(Some(Equalizer::new(0.0, -3.0, 0.0, false)));
        let second = &mut samples[4_800..];
        filter.process(second, second.len());

        // Largest gain in play: +3 dB → slope 0.0524 × 1.41 ≈ 0.074. An
        // instant switch without gliding would step by 0.4 × (1.41 − 0.71)
        // ≈ 0.28 at a waveform peak.
        let steady_step = 2.0 * PI * 1000.0 / RATE * 0.4 * 10.0_f64.powf(3.0 / 20.0);
        let max_step = samples
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs() as f64)
            .fold(0.0_f64, f64::max);
        assert!(
            max_step < steady_step * 1.4,
            "click: max step {max_step} vs sine slope {steady_step}"
        );
    }

    #[test]
    fn switched_off_filter_fades_out_and_reports_passes() {
        let mut filter = EqualizerFilter::new(2, RATE);
        assert!(filter.passes(), "flat filter does nothing");
        let eq = Equalizer::new(0.0, 6.0, 0.0, false);
        filter.set(Some(eq));
        assert!(!filter.passes());
        let mut samples = vec![0.1_f32; 4800 * 2];
        filter.process(&mut samples, 4800);
        filter.set(None);
        assert!(!filter.passes(), "still ringing out the 50 ms tail");
        let mut tail = vec![0.1_f32; 2000 * 2];
        filter.process(&mut tail, 2000);
        assert!(!filter.passes(), "50 ms = 2400 frames, not done yet");
        let mut tail2 = vec![0.0_f32; 400 * 2];
        filter.process(&mut tail2, 400);
        assert!(filter.passes(), "tail finished after 2400 frames");
    }

    #[test]
    fn spans_apply_per_stretch_and_glide_between() {
        // 1 s of 1 kHz sine: first half flat, second half +6 dB bell.
        let frames = 48_000usize;
        let mut samples: Vec<f32> = (0..frames)
            .map(|i| (2.0 * PI * 1000.0 * i as f64 / RATE).sin() as f32 * 0.2)
            .collect();
        let spans = vec![(0.5, 1.0, Equalizer::new(0.0, 6.0, 0.0, false))];
        let mut filter = EqualizerFilter::new(1, RATE);
        filter.process_spans(&mut samples, frames, 0.0, &spans);
        let rms = |from: usize, to: usize| -> f64 {
            (samples[from..to]
                .iter()
                .map(|v| f64::from(*v) * f64::from(*v))
                .sum::<f64>()
                / (to - from) as f64)
                .sqrt()
        };
        let before = rms(4800, 19_200);
        let after = rms(33_600, 48_000);
        let ratio_db = 20.0 * (after / before).log10();
        assert!(
            (ratio_db - 6.0).abs() < 0.6,
            "second stretch should be +6 dB: {ratio_db} dB"
        );
    }

    #[test]
    fn chunked_filtering_equals_one_whole_buffer_across_the_ring_out_tail() {
        let frames = 48_000 * 2;
        let mut signal = vec![0.0_f32; frames * 2];
        for frame in 0..frames {
            let t = frame as f64 / 48_000.0;
            let v = (2.0 * std::f64::consts::PI * 1000.0 * t).sin() * 0.3;
            signal[frame * 2] = v as f32;
            signal[frame * 2 + 1] = (v * 0.5) as f32;
        }
        // A stretch ending exactly on a frame boundary (0.5 s = frame 24000)
        // and another ending off the grid (1.25 s).
        for end in [0.5_f64, 1.25] {
            let eq = Equalizer {
                on: true,
                cut_rumble: true,
                bass: 6.0,
                mid: 0.0,
                treble: 4.0,
            };
            let spans = vec![(0.1, 0.1 + 0.4, eq), (0.5, end, eq)];
            let mut whole = signal.clone();
            let mut whole_filter = EqualizerFilter::new(2, RATE);
            whole_filter.process_spans(&mut whole, frames, 0.0, &spans);
            for chunk in [1usize, 100, 2400, 2401, 7777] {
                let mut streamed = signal.clone();
                let mut filter = EqualizerFilter::new(2, RATE);
                let mut at = 0usize;
                while at < frames {
                    let n = chunk.min(frames - at);
                    let slice = &mut streamed[at * 2..(at + n) * 2];
                    filter.process_spans(slice, n, at as f64 / RATE, &spans);
                    at += n;
                }
                assert_eq!(streamed.len(), whole.len());
                let diff = whole
                    .iter()
                    .zip(&streamed)
                    .position(|(a, b)| a.to_bits() != b.to_bits());
                assert!(
                    diff.is_none(),
                    "end {end} chunk {chunk}: first diff at frame {:?}",
                    diff.map(|i| i / 2)
                );
            }
            // After the last stretch's 50 ms tail the equalizer is done and
            // the sound passes untouched — also on a whole buffer.
            let tail_end = ((end + 0.05) * RATE) as usize + 48;
            let start = (tail_end).min(frames);
            assert!(
                whole[start * 2..]
                    .iter()
                    .zip(&signal[start * 2..])
                    .all(|(a, b)| a == b),
                "end {end}: samples after the tail must be untouched"
            );
        }
    }
}

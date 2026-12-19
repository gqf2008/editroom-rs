# editroom-audio

Pure-Rust, safe (`#![forbid(unsafe_code)]`) audio DSP for editroom-rs — the
cross-platform port of the original Editroom's audio engine
(`/Volumes/DataExt/GitHub/Editroom`, MIT): `Equalizer.swift`,
`EqualizerFilter.swift`, `Loudness.swift`, `Limiter.swift`, `Meters.swift`,
`AudioEnhancer.swift`, `AudioScrubber.swift` and the beat finder in
`MediaAnalyzer.swift`.

Only dependency: `rustfft = 6.4.1` (MIT, pinned exact) for the beat
detector's STFT and the voice enhancer's spectral mask.

## Modules

| module | what it does | reference |
| --- | --- | --- |
| `eq` | 3 bands (low shelf 150 Hz, bell 1 kHz, high shelf 5 kHz, Q 0.7) + 80 Hz low cut (Q 0.71), RBJ biquads, presets (`ClearerVoice`, `BackgroundMusic`, `PhoneCall`, `Fuller`, `Crisper`), per-sample parameter glide (~3 ms time constant) and 50 ms ring-out when switched off | `Model/Equalizer.swift`, `Engine/EqualizerFilter.swift` |
| `fade` | `FadeCurve` (linear, easeIn `x³`, easeOut `1−(1−x)³`, smooth `x²(3−2x)` — the original project-JSON values — plus audio-only `equalPower` `sin(xπ/2)` which `key()`/`from_key()` deliberately exclude from project JSON), clip fade gain, dB conversions | `Model/Project.swift` `FadeCurve`, `Clip.fadeGain` |
| `meter` | `MeterReading` / `MeterState`: level with falling release (4 dB/frame playing, 0.9 idle), peak held 0.5 s then falling (2 / 0.45 dB per frame), clip light ≥ −0.1 dBFS; RMS/peak helpers | `Engine/Meters.swift` |
| `limiter` | `TruePeakDetector`: 3× 16-tap Hann-windowed sinc at ¼, ½, ¾ sample gaps; `PeakLimiter`: 240-frame look-ahead, running minimum + moving average, 80 ms release, 248-frame latency; `limit_aligned`, `true_peak_db`; `AlignedLimiter` is the streaming form (`push`/`finish`, bit-identical to `limit_aligned` for any chunking) | `Engine/Limiter.swift` |
| `loudness` | ITU-R BS.1770 / EBU R128 at 48 kHz (K-weighting shelf + high-pass), 100 ms steps → 400 ms blocks (75 % overlap), −70 LUFS absolute gate and −10 LU relative gate, momentary/short-term curves, true peak, two-pass `normalize_plan` (≤ +40 dB, up to four limiting rounds) + `apply_normalization`; `LoudnessMeter` is the streaming measurement (`push`/`finish`, bit-identical to `measure`), `normalize_plan_with` plans the normalisation over a mix that is replayed (from a file or re-mixed) | `Engine/Loudness.swift`, `Exporter.swift` |
| `beat` | FFT 1024 / hop 512 onset flux (full + bass < 150 Hz), ±0.25 s detrend, autocorrelation 70–180 BPM weighted toward 120, grid phase, per-beat tracking, straight-grid fit, bar phase, beat energy; cut-to-beat helpers (`nearest_beat`, `snap_to_beat`, `beats_in_range`, `split_span_at_beats`, `cut_clip_at_beats`, `beat_grid`) | `Magic/MediaAnalyzer.swift` `beats` |
| `enhance` | **Voice Isolation replacement — denoising substitute, not Apple Voice Isolation.** Centre-band STFT spectral-subtraction denoise (32 quietest frames as noise profile, 1.6× oversubtraction, gain floor 0.08, bin + time smoothing), 100 Hz–9 kHz voice band, polish (approximate fixed 5-section EQ chain, light 3:1 compressor / 2× downward expander, −1 dBTP limiter); outputs `voice`, `polished`, `rest` (original − voice) and `voice_isolation_mix(amount)` | `Engine/AudioEnhancer.swift` |
| `scrub` | scrub buffer/player: 80 ms snippet at 32 kHz, 96-frame ease-in, 160-frame ease-out, `peak(time)` | `Engine/AudioScrubber.swift` |
| `mixer` | 48 kHz stereo multi-track mix: track/clip gain, fades with curves, EQ spans (glides between clips), mute/solo, duck-under (0.05 s activity steps > 0.03, 0.35 s gap merge, 0.15 s attack, 0.5 s release; a muted/unsoloed reference track lets the music back up to full level), linear-interpolation speed resampling (tape: pitch follows speed; exports state this in their notes), master gain + limiter; only audible tracks and duck targets allocate buffers. `StreamMixer` + `ClipPcmSource` is the streaming form: the clip PCM is pulled a window at a time (at most `MAX_PCM_READ_FRAMES` = 10 s of source per read whatever the clip's speed — a fast clip's chunk is rendered in pieces), each track keeps only its chunk plus the 0.4 s ducking look-ahead (`DUCK_LOOKAHEAD_FRAMES`), and the output is bit-identical to `mix_frames` on the same PCM and timeline | `CompositionBuilder.swift`, `EqualizedMix.swift`, `AudioLevels` |

## Reference numbers (from `cargo run -p editroom-audio --example dsp_report`)

- EBU Tech 3341 reference vector: 1 kHz sine at −23 dBFS in both channels →
  **−22.993 LUFS** (target −23.0 ± 0.1), sample peak −23.000 dBFS, true peak
  −23.000 dBTP.
- Mono 1 kHz at −23 dBFS reads ≈ −26.0 LUFS (3 dB lower than stereo).
- EQ measured on sine: bell +6 dB at 1 kHz → **+6.000 dB**; Phone Call
  preset at 1 kHz → **+3.954 dB**; 80 Hz low cut at 30 Hz → **−17.114 dB**.
  Frequency response at each band centre matches the RBJ design within
  0.5 dB (bass shelf half-gain +3 dB at 150 Hz, +6 dB at 30 Hz; treble
  shelf +3 dB at 5 kHz, +6 dB at 12 kHz).
- Limiter at −1 dBTP: a 997 Hz + 12 kHz mix with input true peak **+3.528
  dBTP** comes out at **−1.000 dBTP** (sample peak −2.892 dBFS), 48 000
  frames in → 48 000 frames out.
- Normalisation: 1 kHz sine at −30 dBFS → gain **+15.993 dB**, no limiter,
  **−14.000 LUFS** measured after.
- Beat detection on a synthetic 120 BPM track (60 Hz kick + 1 kHz tick,
  60 ms swell): **119.36 BPM**, 23 beats, mean spacing 0.5027 s; unit test
  with the same fixture requires |BPM − 120| < 1 and spacing within 5 ms.
- Fade curves at halfway: linear 0.5, ease-in 0.125, ease-out 0.875, smooth
  0.5, equal-power 0.7071.
- Mixer ducking (−12 dB under a 0.4 s A1 burst): A2 sits at 0.1256 during
  the burst (expected 0.5 × 10^(−12/20) = 0.1256), duck gain 0.6256 at
  0.25 s into the 0.5 s release, back to 0.5 after.

## Known limits

- Loudness measurement is 48 kHz only (mono or stereo) — the original mixes
  and measures everything at 48 kHz; callers resample first.
- Speed ≠ 1 in the mixer uses linear-interpolation resampling, so pitch
  follows speed (tape mode). The original uses pitch-preserving
  `.spectral`/`.timeDomain`; retimed-clip pitch preservation is not
  implemented here (noted in export plans).
- The enhancer is a signal-processing substitute for Apple's proprietary
  `AUSoundIsolation`, not an equivalent model; its polish EQ is an
  approximate fixed 5-section chain (the original's adaptive brightness
  taming is not modelled), while the downward expander does attenuate
  quiet passages below overall RMS −24 dB (ratio 2).
- `mixer::mix` / `mix_frames` hold the whole timeline mix in memory (one
  `f32` stereo buffer per audible track plus the master): 1 minute at
  48 kHz stereo is 23 MB per buffer. Long exports use `mixer::StreamMixer`
  with `editroom-export`'s windowed clip decoder instead (bounded memory;
  `crates/editroom-export/tests/streaming_audio.rs` proves the samples are
  bit-identical to `mix_frames`).
- `limit_aligned` handles buffers shorter than its 248-frame latency by
  taking the aligned tail of the limiter flush (tested at 1/100/247/248
  frames).
- Beat detection was verified on synthetic 120/90 BPM tracks only (no
  corpus of real recordings).

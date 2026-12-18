//! Prints the audio DSP's measured numbers as one JSON object (evidence for
//! `docs/evidence/p2/audio/REPORT.md`): EBU R128 reference vector, EQ band
//! gains, true-peak limiter ceiling, normalisation, beat detection on a
//! synthetic 120 BPM track, fade curves and ducking.
//!
//! ```text
//! cargo run -p editroom-audio --example dsp_report
//! ```

use std::f64::consts::PI;

use editroom_audio::beat::detect_beats;
use editroom_audio::fade::{FadeCurve, fade_gain};
use editroom_audio::limiter::{limit_aligned, true_peak_db};
use editroom_audio::loudness::{CEILING_LOSSY_DBTP, apply_normalization, measure, normalize_plan};
use editroom_audio::mixer::{MixClip, MixTimeline, MixTrack, activity_spans, duck_gain, mix};
use editroom_audio::{Equalizer, EqualizerFilter};

const RATE: f64 = 48_000.0;

fn sine(freq: f64, dbfs: f64, seconds: f64) -> Vec<f32> {
    let amplitude = 10.0_f64.powf(dbfs / 20.0);
    let frames = (seconds * RATE) as usize;
    let mut out = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let v = (2.0 * PI * freq * i as f64 / RATE).sin() * amplitude;
        out.push(v as f32);
        out.push(v as f32);
    }
    out
}

fn eq_gain_db(eq: Equalizer, hz: f64) -> f64 {
    let frames = 2 * RATE as usize;
    let input: Vec<f32> = (0..frames)
        .map(|i| (2.0 * PI * hz * i as f64 / RATE).sin() as f32 * 0.25)
        .collect();
    let mut output = input.clone();
    let mut filter = EqualizerFilter::new(1, RATE);
    filter.set(Some(eq));
    filter.process(&mut output, frames);
    let tail = frames - RATE as usize;
    let rms = |x: &[f32]| -> f64 {
        (x[tail..]
            .iter()
            .map(|v| f64::from(*v) * f64::from(*v))
            .sum::<f64>()
            / RATE)
            .sqrt()
    };
    20.0 * (rms(&output) / rms(&input)).max(1e-12).log10()
}

fn click_track(bpm: f64, offset: f64, seconds: f64) -> Vec<f32> {
    let rate = 22_050.0;
    let frames = (seconds * rate) as usize;
    let mut signal = vec![0.0_f32; frames];
    let period = 60.0 / bpm;
    let mut t = offset;
    while t < seconds {
        let start = (t * rate) as usize;
        let len = (0.4 * rate) as usize;
        for i in 0..len {
            if start + i >= frames {
                break;
            }
            let tau = i as f64 / rate;
            let swell = if tau < 0.06 {
                tau / 0.06
            } else {
                (-(tau - 0.06) / 0.2).exp()
            };
            let kick = (2.0 * PI * 60.0 * tau).sin() * swell * 0.55;
            let tick = (2.0 * PI * 1000.0 * tau).sin() * swell * 0.35;
            let body = (2.0 * PI * 180.0 * tau).sin() * swell * 0.25;
            signal[start + i] += (kick + tick + body) as f32;
        }
        t += period;
    }
    signal
}

fn main() {
    // EBU Tech 3341 reference vector: 1 kHz sine at −23 dBFS, both channels.
    let reference = sine(1000.0, -23.0, 3.0);
    let lufs = measure(&reference, 2, 48_000).expect("measurable");
    // EQ: bell +6 dB at 1 kHz, the Phone Call preset, and the 80 Hz low cut.
    let bell = eq_gain_db(Equalizer::new(0.0, 6.0, 0.0, false), 1000.0);
    let phone = eq_gain_db(editroom_audio::EqPreset::PhoneCall.equalizer(), 1000.0);
    let low_cut = eq_gain_db(Equalizer::new(0.0, 0.0, 0.0, true), 30.0);
    // Limiter: 12 kHz sine (inter-sample peak case) + 997 Hz at a −1 dBTP
    // ceiling.
    let frames = 48_000usize;
    let mut loud = Vec::with_capacity(frames * 2);
    let mut second = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f64 / RATE;
        loud.push((2.0 * PI * 997.0 * t).sin() as f32 * 0.5);
        loud.push((2.0 * PI * 997.0 * t).sin() as f32 * 0.5);
        let v = (2.0 * PI * 12_000.0 * t + PI / 4.0).sin() as f32;
        second.push(v);
        second.push(v);
    }
    for (a, b) in loud.iter_mut().zip(second) {
        *a += b;
    }
    let input_tp = true_peak_db(&loud, 2);
    let limited = limit_aligned(-1.0, &loud);
    let output_tp = true_peak_db(&limited, 2);
    let output_sample_peak = limited.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    // Normalisation: a quiet −30 dBFS 1 kHz sine to −14 LUFS.
    let quiet = sine(1000.0, -30.0, 4.0);
    let plan = normalize_plan(&quiet, 2, -14.0, CEILING_LOSSY_DBTP, false).expect("plan");
    let normalised = apply_normalization(&quiet, 2, &plan);
    let after = measure(&normalised, 2, 48_000).expect("measurable");
    // Beat detection on a synthetic 120 BPM track.
    let beats = detect_beats(&click_track(120.0, 0.2, 12.0), 22_050.0).expect("beats");
    let spacing = if beats.beats.len() > 1 {
        (beats.beats[beats.beats.len() - 1] - beats.beats[0]) / (beats.beats.len() - 1) as f64
    } else {
        0.0
    };
    // Ducking: a 0.4 s A1 burst under constant A2 music, −12 dB.
    let mut voice = MixClip::new(0.0, 1.0, vec![0.0; 2 * RATE as usize]);
    for frame in 0..(0.4 * RATE) as usize {
        voice.pcm[frame * 2] = 0.5;
        voice.pcm[frame * 2 + 1] = 0.5;
    }
    let mut a1 = MixTrack::default();
    a1.clips.push(voice);
    let mut music = MixTrack {
        duck_under: Some(0),
        duck_db: -12.0,
        ..MixTrack::default()
    };
    music
        .clips
        .push(MixClip::new(0.0, 1.5, vec![0.5; 3 * RATE as usize]));
    let timeline = MixTimeline {
        tracks: vec![a1, music],
        ..MixTimeline::default()
    };
    let mixed = mix(&timeline, 1.5);
    let during = f64::from(mixed[(0.2 * RATE) as usize * 2]);
    let after_release = f64::from(mixed[(1.2 * RATE) as usize * 2]);
    let low = 10.0_f64.powf(-12.0 / 20.0);
    let music_only = 0.5;
    let spans = activity_spans(&{
        let mut b = vec![0.0_f32; 2 * RATE as usize];
        for frame in 0..(0.4 * RATE) as usize {
            b[frame * 2] = 0.5;
            b[frame * 2 + 1] = 0.5;
        }
        b
    });
    let duck_mid = music_only * low;
    println!(
        "{{\n  \"lufs_1khz_minus23_dbfs\": {{\"integrated_lufs\": {:.4}, \"sample_peak_db\": {:.4}, \"true_peak_dbtp\": {:.4}, \"momentary_blocks\": {}, \"short_term_blocks\": {}}},\n  \"eq_measured_db\": {{\"bell_plus6_at_1khz\": {:.3}, \"phone_call_preset_at_1khz\": {:.3}, \"low_cut_at_30hz\": {:.3}}},\n  \"limiter\": {{\"ceiling_dbtp\": -1.0, \"input_true_peak_dbtp\": {:.4}, \"output_true_peak_dbtp\": {:.4}, \"output_sample_peak_dbfs\": {:.4}, \"frames_in\": {}, \"frames_out\": {}}},\n  \"normalize_quiet_to_minus14\": {{\"gain_db\": {:.4}, \"limit_db\": null, \"after_lufs\": {:.4}, \"after_true_peak_dbtp\": {:.4}}},\n  \"beat_detection_120bpm\": {{\"bpm\": {:.3}, \"beats\": {}, \"first_beat_secs\": {:.4}, \"mean_spacing_secs\": {:.5}, \"bar_phase\": {}}},\n  \"fade_curves_at_0_5\": {{\"linear\": {:.4}, \"easeIn\": {:.4}, \"easeOut\": {:.4}, \"smooth\": {:.4}, \"equalPower\": {:.4}}},\n  \"mixer_duck\": {{\"duck_db\": -12.0, \"spans\": {}, \"span_end_secs\": {:.3}, \"a2_during_duck\": {:.4}, \"a2_expected_low\": {:.4}, \"a2_after_release\": {:.4}, \"duck_gain_at_0_65\": {:.4}}},\n  \"fade_gain_mid_fade\": {:.4}\n}}",
        lufs.lufs,
        lufs.peak_db,
        lufs.true_peak_db,
        lufs.momentary_lufs.len(),
        lufs.short_term_lufs.len(),
        bell,
        phone,
        low_cut,
        input_tp,
        output_tp,
        20.0 * f64::from(output_sample_peak).log10(),
        loud.len() / 2,
        limited.len() / 2,
        plan.gain_db,
        after.lufs,
        after.true_peak_db,
        beats.bpm,
        beats.beats.len(),
        beats.beats.first().copied().unwrap_or(0.0),
        spacing,
        beats.bar_phase,
        FadeCurve::Linear.apply(0.5),
        FadeCurve::EaseIn.apply(0.5),
        FadeCurve::EaseOut.apply(0.5),
        FadeCurve::Smooth.apply(0.5),
        FadeCurve::EqualPower.apply(0.5),
        spans.len(),
        spans.first().map(|s| s.1).unwrap_or(0.0),
        during - 0.5,
        duck_mid,
        after_release,
        duck_gain(0.65, &spans, low),
        fade_gain(
            0.25,
            0.0,
            1.0,
            0.5,
            0.0,
            FadeCurve::Linear,
            FadeCurve::Linear
        ),
    );
}

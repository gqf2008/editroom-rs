//! Multi-track 48 kHz stereo f32 mixer.
//!
//! Inputs are PCM already decoded and resampled elsewhere (`editroom-media`
//! for playback; the media engine's decoder for exports) placed on a
//! timeline as [`MixClip`]s on [`MixTrack`]s. The mixer mirrors the
//! original's `CompositionBuilder` audio mix and `EqualizedMix`:
//!
//! - per-track gain, mute and solo (soloing any track silences the rest);
//! - per-clip gain and fade-in / fade-out with curves (`Clip.fadeGain`);
//! - per-clip EQ over the clip's stretch, gliding between settings
//!   (`EqualizedMix`'s `EqualizerFilter` spans);
//! - ducking under another track (`AudioLevels.activity` → 0.05 s steps,
//!   threshold 0.03, gaps under 0.35 s merged; `duckGain` with a 0.15 s
//!   attack and 0.5 s release down to `duck_db`);
//! - speed: `speed != 1` is resampled by linear interpolation, which
//!   changes pitch with speed ("tape" mode). The original preserves pitch
//!   for retimed clips (`.spectral` / `.timeDomain`); exports using this
//!   mixer are tape-style too (no pitch-preserving retime is applied), and
//!   `editroom-export` states that in its plan notes;
//! - an optional master gain and true-peak limiter (latency compensated).

use crate::eq::{Equalizer, EqualizerFilter};
use crate::fade::{FadeCurve, db_to_linear, fade_gain};
use crate::limiter::limit_aligned;

pub use crate::CHANNELS as MIX_CHANNELS;
pub use crate::SAMPLE_RATE as MIX_RATE;
const RATE: f64 = 48_000.0;
const CHANNELS: usize = 2;
/// Ducking activity step (0.05 s) and clip threshold (0.03) from
/// `AudioLevels.activity`, the merge gap (0.35 s), and attack/release.
pub const DUCK_ACTIVITY_STEP_SECS: f64 = 0.05;
pub const DUCK_ACTIVITY_THRESHOLD: f32 = 0.03;
pub const DUCK_MERGE_GAP_SECS: f64 = 0.35;
pub const DUCK_ATTACK_SECS: f64 = 0.15;
pub const DUCK_RELEASE_SECS: f64 = 0.5;

/// One clip on a mix track: decoded source PCM placed on the timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct MixClip {
    /// Timeline seconds where the clip's PCM starts.
    pub start: f64,
    /// Timeline seconds the PCM spans.
    pub duration: f64,
    /// The clip's own timeline start and duration, used to evaluate fades
    /// (equal to `start` / `duration` unless the export range trimmed the
    /// head of the clip).
    pub clip_start: f64,
    pub clip_duration: f64,
    /// Interleaved stereo f32 at 48 kHz, covering the source span
    /// `duration × speed` seconds.
    pub pcm: Vec<f32>,
    pub gain_db: f64,
    pub fade_in: f64,
    pub fade_out: f64,
    pub fade_in_curve: FadeCurve,
    pub fade_out_curve: FadeCurve,
    /// Playback speed: 1.0 normal; other values resample by linear
    /// interpolation (pitch shifts with speed).
    pub speed: f64,
    /// The clip's equalizer; off or flat filters are skipped.
    pub eq: Option<Equalizer>,
}

impl MixClip {
    /// A plain clip at `start` for `duration` timeline seconds playing
    /// `pcm` (stereo 48 kHz) at speed 1, unity gain, no fades or EQ.
    pub fn new(start: f64, duration: f64, pcm: Vec<f32>) -> MixClip {
        MixClip {
            start,
            duration,
            clip_start: start,
            clip_duration: duration,
            pcm,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            fade_in_curve: FadeCurve::Linear,
            fade_out_curve: FadeCurve::Linear,
            speed: 1.0,
            eq: None,
        }
    }
}

/// One track in the mix: track-level controls around its clips.
#[derive(Clone, Debug, PartialEq)]
pub struct MixTrack {
    pub gain_db: f64,
    pub muted: bool,
    pub solo: bool,
    /// Index into [`MixTimeline::tracks`] this track ducks under (e.g. 0
    /// for A1), if any.
    pub duck_under: Option<usize>,
    /// How far it ducks under the other track, in dB (original default −12).
    pub duck_db: f64,
    pub clips: Vec<MixClip>,
}

impl Default for MixTrack {
    fn default() -> Self {
        MixTrack {
            gain_db: 0.0,
            muted: false,
            solo: false,
            duck_under: None,
            duck_db: -12.0,
            clips: Vec::new(),
        }
    }
}

/// A whole mix: tracks, master gain and an optional master true-peak
/// limiter ceiling (dBTP).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MixTimeline {
    pub tracks: Vec<MixTrack>,
    pub master_gain_db: f64,
    pub limiter_ceiling_db: Option<f64>,
}

/// Mixes the timeline to interleaved stereo f32 at 48 kHz, `total_seconds`
/// long (rounded to the nearest frame).
pub fn mix(timeline: &MixTimeline, total_seconds: f64) -> Vec<f32> {
    let frames = if total_seconds.is_finite() && total_seconds > 0.0 {
        (total_seconds * RATE).round() as usize
    } else {
        0
    };
    mix_frames(timeline, frames)
}

/// Mixes the timeline to exactly `frames` stereo frames.
pub fn mix_frames(timeline: &MixTimeline, frames: usize) -> Vec<f32> {
    let mut master = vec![0.0_f32; frames * CHANNELS];
    if frames == 0 || timeline.tracks.is_empty() {
        return master;
    }
    let any_solo = timeline.tracks.iter().any(|track| track.solo);
    let audible: Vec<bool> = timeline
        .tracks
        .iter()
        .map(|track| !track.muted && (!any_solo || track.solo))
        .collect();
    // Only tracks that contribute sound — audible tracks, and audible
    // tracks another audible track ducks under (their activity must be
    // measured) — get a track buffer allocated.
    let mut needed: Vec<bool> = audible.clone();
    for (index, track) in timeline.tracks.iter().enumerate() {
        if !audible[index] {
            continue;
        }
        if let Some(target) = track.duck_under
            && target < timeline.tracks.len()
            && target != index
            && audible[target]
        {
            needed[target] = true;
        }
    }
    let mut base: Vec<Vec<f32>> = timeline
        .tracks
        .iter()
        .enumerate()
        .map(|(index, track)| {
            if needed[index] {
                render_clips(&track.clips, frames)
            } else {
                Vec::new()
            }
        })
        .collect();
    // Ducking activity comes from the duck target's own buffer, and only
    // when that target is itself audible (original
    // `CompositionBuilder.swift:276-279`: a muted or unsoloed reference
    // track lets the music back up to full level).
    let mut activity: Vec<Option<Vec<(f64, f64)>>> = vec![None; timeline.tracks.len()];
    for (index, track) in timeline.tracks.iter().enumerate() {
        if !audible[index] {
            continue;
        }
        if let Some(target) = track.duck_under
            && target < timeline.tracks.len()
            && target != index
            && audible[target]
            && activity[target].is_none()
        {
            activity[target] = Some(activity_spans(&base[target]));
        }
    }

    for (index, track) in timeline.tracks.iter().enumerate() {
        if !audible[index] {
            continue;
        }
        // Take the track buffer instead of cloning it: after this track is
        // summed into the master it is dropped, so peak memory is the
        // master plus the needed track buffers (one per audible track or
        // duck target), not twice that.
        let mut buffer = std::mem::take(&mut base[index]);
        if let Some(target) = track.duck_under
            && target < timeline.tracks.len()
            && target != index
            && audible[target]
            && let Some(spans) = activity[target].as_ref()
            && !spans.is_empty()
        {
            let low = db_to_linear(track.duck_db);
            for frame in 0..frames {
                let t = frame as f64 / RATE;
                let g = duck_gain(t, spans, low) as f32;
                if g != 1.0 {
                    buffer[frame * CHANNELS] *= g;
                    buffer[frame * CHANNELS + 1] *= g;
                }
            }
        }
        if track.gain_db != 0.0 {
            let g = db_to_linear(track.gain_db) as f32;
            for v in &mut buffer {
                *v *= g;
            }
        }
        let mut spans: Vec<(f64, f64, Equalizer)> = track
            .clips
            .iter()
            .filter_map(|clip| {
                clip.eq
                    .filter(|eq| eq.active())
                    .map(|eq| (clip.clip_start, clip.clip_start + clip.clip_duration, eq))
            })
            .collect();
        if !spans.is_empty() {
            spans.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            let mut filter = EqualizerFilter::new(CHANNELS, RATE);
            filter.process_spans(&mut buffer, frames, 0.0, &spans);
        }
        for (dst, src) in master.iter_mut().zip(&buffer) {
            *dst += src;
        }
    }

    if timeline.master_gain_db != 0.0 {
        let g = db_to_linear(timeline.master_gain_db) as f32;
        for v in &mut master {
            *v *= g;
        }
    }
    if let Some(ceiling) = timeline.limiter_ceiling_db {
        master = limit_aligned(ceiling, &master);
    }
    master
}

/// The placement and processing parameters of one clip, shared by the
/// whole-buffer mixer ([`MixClip`]) and the streaming one ([`StreamClip`]).
#[derive(Clone, Debug, PartialEq)]
struct ClipParams {
    start: f64,
    duration: f64,
    clip_start: f64,
    clip_duration: f64,
    gain_db: f64,
    fade_in: f64,
    fade_out: f64,
    fade_in_curve: FadeCurve,
    fade_out_curve: FadeCurve,
    speed: f64,
    eq: Option<Equalizer>,
}

impl ClipParams {
    fn start_frame(&self) -> i64 {
        (self.start * RATE).round() as i64
    }

    fn duration_frames(&self) -> i64 {
        (self.duration * RATE).round() as i64
    }

    fn speed(&self) -> f64 {
        if self.speed.is_finite() && self.speed > 0.0 {
            self.speed
        } else {
            1.0
        }
    }
}

/// Places every clip on a track into a zeroed buffer (clip gain and fades
/// applied; speed resampled by linear interpolation).
fn render_clips(clips: &[MixClip], frames: usize) -> Vec<f32> {
    let mut buffer = vec![0.0_f32; frames * CHANNELS];
    for clip in clips {
        if clip.duration.is_nan() || clip.duration <= 0.0 || clip.pcm.len() < CHANNELS {
            continue;
        }
        let params = clip.params();
        let start_frame = params.start_frame();
        let end_frame = start_frame + params.duration_frames();
        if end_frame <= start_frame {
            continue;
        }
        let first = start_frame.max(0);
        let last = end_frame.min(frames as i64);
        if last <= first {
            continue;
        }
        let (first, last) = (first as usize, last as usize);
        let out = &mut buffer[first * CHANNELS..last * CHANNELS];
        render_clip_range(&params, &clip.pcm, 0, first..last, out);
    }
    buffer
}

/// Adds one clip's frames `range` (absolute timeline frames, clipped to the
/// clip's span by the caller) into `out`, which holds timeline frames
/// `range.start .. range.end`. `pcm` is the clip's source PCM starting at
/// clip-local frame `pcm_base`; source indices outside it read as silence.
fn render_clip_range(
    params: &ClipParams,
    pcm: &[f32],
    pcm_base: usize,
    range: std::ops::Range<usize>,
    out: &mut [f32],
) {
    let start_frame = params.start_frame();
    let speed = params.speed();
    let gain = db_to_linear(params.gain_db);
    let pcm_frames = pcm.len() / CHANNELS;
    for frame in range.clone() {
        let offset = (frame as i64 - start_frame) as f64;
        let source_pos = offset * speed;
        let base = source_pos.floor();
        let frac = source_pos - base;
        let i0 = base as i64 - pcm_base as i64;
        let i1 = i0 + 1;
        let sample = |ch: usize| -> f64 {
            let a = if i0 >= 0 && (i0 as usize) < pcm_frames {
                f64::from(pcm[i0 as usize * CHANNELS + ch])
            } else {
                0.0
            };
            let b = if i1 >= 0 && (i1 as usize) < pcm_frames {
                f64::from(pcm[i1 as usize * CHANNELS + ch])
            } else {
                0.0
            };
            a + (b - a) * frac
        };
        let t = params.start + offset / RATE;
        let fade = fade_gain(
            t,
            params.clip_start,
            params.clip_duration,
            params.fade_in,
            params.fade_out,
            params.fade_in_curve,
            params.fade_out_curve,
        );
        let g = (gain * fade) as f32;
        if g == 0.0 {
            continue;
        }
        let index = (frame - range.start) * CHANNELS;
        out[index] += sample(0) as f32 * g;
        out[index + 1] += sample(1) as f32 * g;
    }
}

impl MixClip {
    fn params(&self) -> ClipParams {
        ClipParams {
            start: self.start,
            duration: self.duration,
            clip_start: self.clip_start,
            clip_duration: self.clip_duration,
            gain_db: self.gain_db,
            fade_in: self.fade_in,
            fade_out: self.fade_out,
            fade_in_curve: self.fade_in_curve,
            fade_out_curve: self.fade_out_curve,
            speed: self.speed,
            eq: self.eq,
        }
    }
}

/// Stretches where a track has sound, for ducking another track under it:
/// 0.05 s steps over the track's buffer, a step active when its peak
/// exceeds 0.03; gaps shorter than 0.35 s between active stretches are
/// merged (so short pauses between words do not let the music back up).
pub fn activity_spans(buffer: &[f32]) -> Vec<(f64, f64)> {
    let frames = buffer.len() / CHANNELS;
    if frames == 0 {
        return Vec::new();
    }
    let step = (DUCK_ACTIVITY_STEP_SECS * RATE).round() as usize;
    let step = step.max(1);
    let mut spans: Vec<(f64, f64)> = Vec::new();
    let mut open: Option<f64> = None;
    let mut start = 0usize;
    while start < frames {
        let end = (start + step).min(frames);
        let mut peak = 0.0_f32;
        for frame in start..end {
            peak = peak
                .max(buffer[frame * CHANNELS].abs())
                .max(buffer[frame * CHANNELS + 1].abs());
        }
        let active = peak > DUCK_ACTIVITY_THRESHOLD;
        let t0 = start as f64 / RATE;
        if active {
            if open.is_none() {
                open = Some(t0);
            }
        } else if let Some(begin) = open.take() {
            spans.push((begin, t0));
        }
        start = end;
    }
    if let Some(begin) = open {
        spans.push((begin, frames as f64 / RATE));
    }
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (start, end) in spans {
        if let Some(last) = merged.last_mut()
            && start - last.1 < DUCK_MERGE_GAP_SECS
        {
            last.1 = last.1.max(end);
        } else {
            merged.push((start, end));
        }
    }
    merged
}

/// The ducking gain at time `t`: down to `low` while there is activity,
/// easing down over 0.15 s before it starts and back up over 0.5 s after it
/// stops (`AudioLevels.duckGain`).
pub fn duck_gain(t: f64, spans: &[(f64, f64)], low: f64) -> f64 {
    let mut g = 1.0_f64;
    for (start, end) in spans {
        if t < start - DUCK_ATTACK_SECS || t > end + DUCK_RELEASE_SECS {
            continue;
        }
        let f = if t < *start {
            (start - t) / DUCK_ATTACK_SECS
        } else if t > *end {
            (t - end) / DUCK_RELEASE_SECS
        } else {
            0.0
        };
        g = g.min(low + (1.0 - low) * f);
    }
    g
}

/// One clip of a streaming mix: everything [`MixClip`] carries except the
/// PCM itself, which comes from the [`ClipPcmSource`] on demand.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamClip {
    pub start: f64,
    pub duration: f64,
    pub clip_start: f64,
    pub clip_duration: f64,
    pub gain_db: f64,
    pub fade_in: f64,
    pub fade_out: f64,
    pub fade_in_curve: FadeCurve,
    pub fade_out_curve: FadeCurve,
    pub speed: f64,
    pub eq: Option<Equalizer>,
}

impl StreamClip {
    fn params(&self) -> ClipParams {
        ClipParams {
            start: self.start,
            duration: self.duration,
            clip_start: self.clip_start,
            clip_duration: self.clip_duration,
            gain_db: self.gain_db,
            fade_in: self.fade_in,
            fade_out: self.fade_out,
            fade_in_curve: self.fade_in_curve,
            fade_out_curve: self.fade_out_curve,
            speed: self.speed,
            eq: self.eq,
        }
    }
}

/// One track of a streaming mix: the [`MixTrack`] controls and clips.
#[derive(Clone, Debug)]
pub struct StreamTrack {
    pub gain_db: f64,
    pub muted: bool,
    pub solo: bool,
    pub duck_under: Option<usize>,
    pub duck_db: f64,
    pub clips: Vec<StreamClip>,
}

/// Where a [`StreamMixer`] gets the decoded PCM of each clip: the clip's
/// stereo 48 kHz samples, addressed by clip-local frame index.
///
/// `track` and `clip` are indices into the timeline the mixer was built
/// from ([`StreamMixer::new`]). Implementations may decode lazily — the
/// mixer only asks for the frames a chunk needs (plus one sample for the
/// speed interpolation), so a long clip never has to be in memory at once.
pub trait ClipPcmSource {
    /// The clip's PCM length in stereo frames.
    fn clip_frames(&mut self, track: usize, clip: usize) -> usize;
    /// Copies frames `[from, from + frames)` of the clip's PCM into `out`
    /// (interleaved stereo, `frames * 2` floats); frames beyond the clip's
    /// end are silence.
    fn read_clip(&mut self, track: usize, clip: usize, from: usize, out: &mut [f32]);
}

/// The most source frames a streaming mix reads from a clip in one go:
/// 10 s at 48 kHz (a fast clip's chunk is split into pieces of at most
/// this source span, so `pcm_scratch` stays one 10 s window whatever the
/// clip's speed).
pub const MAX_PCM_READ_FRAMES: usize = 480_000;

/// The most source frames a forward mixer read can overlap the previous
/// read of the same clip, and so the tail a bounded decoder must retain
/// when it evicts its window between chunks (issue 44).
///
/// `StreamMixer::ensure_raw` reads a clip's source frames
/// `[lo, hi)` for each piece of timeline frames `[piece_first, piece_last)`
/// with (clip-local, `start_frame` the clip's timeline start):
///
/// ```text
/// lo = floor((piece_first - start_frame) * speed)
/// hi = ceil((piece_last  - start_frame) * speed) + 1
/// ```
///
/// Two adjacent pieces meet at the same boundary `b = (piece_last - start_frame) * speed`:
/// the previous read ended at `ceil(b) + 1` and the next read starts at
/// `floor(b)`, so the number of source frames read twice is
/// `ceil(b) + 1 - floor(b)` — 1 frame when `b` is a whole frame (speed 1,
/// or a speed whose chunk span lands on a frame boundary) and 2 otherwise.
/// The `+ 1` is the linear-interpolation lookahead past the piece's last
/// timeline frame; the extra frame is the fractional `ceil`/`floor` gap.
pub const MAX_CLIP_READ_OVERLAP_FRAMES: usize = 2;

/// Frames of a duck target's sound that must be rendered ahead of the
/// master chunk being mixed: a stretch's end is only known once the merge
/// gap (0.35 s) after it has been checked, plus one 0.05 s activity step to
/// complete the step that straddles the boundary.
pub const DUCK_LOOKAHEAD_FRAMES: usize =
    (DUCK_MERGE_GAP_SECS * RATE) as usize + (DUCK_ACTIVITY_STEP_SECS * RATE) as usize;

/// Incremental [`activity_spans`]: fed a duck target's rendered track
/// frames in order, it closes and merges the activity stretches exactly as
/// `activity_spans` does over the whole buffer, so a chunked mix ducks by
/// the same gains as a whole-buffer one.
///
/// A stretch that is still going is kept in the list with an open end
/// (`f64::INFINITY`) and merged into the stretch before it as soon as it
/// starts within the merge gap — so the ducks decided for a chunk agree
/// with what the whole-buffer pass would compute.
#[derive(Clone, Debug)]
struct ActivityTracker {
    step: usize,
    /// Frames counted into the current step and its peak.
    in_step: usize,
    step_peak: f32,
    /// Timeline frame the current step starts at.
    position: usize,
    /// A stretch is open (its span is the last one, and it is unbounded).
    open: bool,
    spans: Vec<(f64, f64)>,
}

impl ActivityTracker {
    fn new() -> ActivityTracker {
        ActivityTracker {
            step: ((DUCK_ACTIVITY_STEP_SECS * RATE).round() as usize).max(1),
            in_step: 0,
            step_peak: 0.0,
            position: 0,
            open: false,
            spans: Vec::new(),
        }
    }

    fn push(&mut self, samples: &[f32]) {
        for frame in samples.as_chunks::<CHANNELS>().0 {
            self.step_peak = self.step_peak.max(frame[0].abs()).max(frame[1].abs());
            self.in_step += 1;
            if self.in_step == self.step {
                self.close_step();
            }
        }
    }

    /// Decides the step just finished and starts the next one.
    fn close_step(&mut self) {
        let t0 = self.position as f64 / RATE;
        let active = self.step_peak > DUCK_ACTIVITY_THRESHOLD;
        if active {
            if !self.open {
                self.open_stretch(t0);
            }
        } else if self.open {
            self.close_stretch(t0);
        }
        self.position += self.step;
        self.in_step = 0;
        self.step_peak = 0.0;
    }

    /// A stretch begins at `begin`: merges into the last closed stretch when
    /// the gap is under `DUCK_MERGE_GAP_SECS` (the batch merge's fold),
    /// otherwise opens a new unbounded stretch.
    fn open_stretch(&mut self, begin: f64) {
        self.open = true;
        if let Some(last) = self.spans.last_mut()
            && begin - last.1 < DUCK_MERGE_GAP_SECS
        {
            last.1 = f64::INFINITY;
        } else {
            self.spans.push((begin, f64::INFINITY));
        }
    }

    /// The open stretch ends at `end`.
    fn close_stretch(&mut self, end: f64) {
        if let Some(last) = self.spans.last_mut() {
            last.1 = end;
        }
        self.open = false;
    }

    /// Ends the track at `total_frames`: the last partial step is decided
    /// and an open stretch runs to the end of the timeline, as
    /// `activity_spans` does over the whole buffer.
    fn finish(&mut self, total_frames: usize) {
        if self.in_step > 0 {
            self.close_step();
        }
        if self.open {
            self.close_stretch(total_frames as f64 / RATE);
        }
    }

    fn spans(&self) -> &[(f64, f64)] {
        &self.spans
    }
}

/// One needed track of a streaming mix: its clips' rendered frames (as far
/// as they have been rendered), its equalizer filter and, when another
/// audible track ducks under it, its activity tracker.
struct TrackStream {
    gain_db: f64,
    duck_under: Option<usize>,
    duck_db: f64,
    clips: Vec<StreamClip>,
    eq_spans: Vec<(f64, f64, Equalizer)>,
    filter: EqualizerFilter,
    /// Rendered clips (clip gain and fades applied; no track gain, ducking
    /// or equalizer yet) from timeline frame `raw_start` onward.
    raw: Vec<f32>,
    raw_start: usize,
    activity: Option<ActivityTracker>,
}

/// The streaming form of [`mix_frames`]: mixes the timeline chunk by chunk
/// with bounded memory — each track's rendered frames are kept only for the
/// chunk plus the ducking look-ahead, and the clips' PCM is pulled from a
/// [`ClipPcmSource`] a window at a time.
///
/// The samples are bit-identical to [`mix_frames`] on the same timeline and
/// PCM: clip placement, fades, speed interpolation, ducking gains (with the
/// activity look-ahead `DUCK_LOOKAHEAD_FRAMES`), track gain, equalizer
/// filters and summing run in the same order with the same arithmetic.
pub struct StreamMixer<'a, S: ClipPcmSource + ?Sized> {
    source: &'a mut S,
    total_frames: usize,
    produced: usize,
    master_gain_db: f64,
    audible: Vec<bool>,
    needed: Vec<bool>,
    tracks: Vec<Option<TrackStream>>,
    master_limiter: Option<crate::limiter::AlignedLimiter>,
    /// Scratch for a clip's PCM window and a track's chunk contribution.
    pcm_scratch: Vec<f32>,
}

impl<'a, S: ClipPcmSource + ?Sized> StreamMixer<'a, S> {
    /// Builds a mixer for the first `total_frames` timeline frames, with a
    /// master gain (dB) and an optional master limiter ceiling (dBTP — the
    /// export mixes leave the limiter to its own normalisation stage and
    /// pass `None`).
    pub fn new(
        stream_tracks: Vec<StreamTrack>,
        master_gain_db: f64,
        limiter_ceiling_db: Option<f64>,
        total_frames: usize,
        source: &'a mut S,
    ) -> StreamMixer<'a, S> {
        let any_solo = stream_tracks.iter().any(|track| track.solo);
        let audible: Vec<bool> = stream_tracks
            .iter()
            .map(|track| !track.muted && (!any_solo || track.solo))
            .collect();
        let mut needed = audible.clone();
        for (index, track) in stream_tracks.iter().enumerate() {
            if !audible[index] {
                continue;
            }
            if let Some(target) = track.duck_under
                && target < stream_tracks.len()
                && target != index
                && audible[target]
            {
                needed[target] = true;
            }
        }
        let mut is_duck_target = vec![false; stream_tracks.len()];
        for (index, track) in stream_tracks.iter().enumerate() {
            if audible[index]
                && let Some(target) = track.duck_under
                && target < stream_tracks.len()
                && target != index
                && audible[target]
            {
                is_duck_target[target] = true;
            }
        }
        let tracks: Vec<Option<TrackStream>> = stream_tracks
            .into_iter()
            .enumerate()
            .map(|(index, track)| {
                if !needed[index] {
                    return None;
                }
                let mut eq_spans: Vec<(f64, f64, Equalizer)> = track
                    .clips
                    .iter()
                    .filter_map(|clip| {
                        clip.eq
                            .filter(|eq| eq.active())
                            .map(|eq| (clip.clip_start, clip.clip_start + clip.clip_duration, eq))
                    })
                    .collect();
                eq_spans.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                Some(TrackStream {
                    gain_db: track.gain_db,
                    duck_under: track.duck_under,
                    duck_db: track.duck_db,
                    clips: track.clips,
                    eq_spans,
                    filter: EqualizerFilter::new(CHANNELS, RATE),
                    raw: Vec::new(),
                    raw_start: 0,
                    activity: if is_duck_target[index] {
                        Some(ActivityTracker::new())
                    } else {
                        None
                    },
                })
            })
            .collect();
        StreamMixer {
            source,
            total_frames,
            produced: 0,
            master_gain_db,
            audible,
            needed,
            tracks,
            master_limiter: limiter_ceiling_db.map(crate::limiter::AlignedLimiter::new),
            pcm_scratch: Vec::new(),
        }
    }

    /// Timeline frames mixed so far.
    pub fn produced(&self) -> usize {
        self.produced
    }

    /// Total timeline frames this mixer will produce.
    pub fn total_frames(&self) -> usize {
        self.total_frames
    }

    /// The PCM source, for a source that records errors or statistics while
    /// the mix runs.
    pub fn source_mut(&mut self) -> &mut S {
        self.source
    }

    /// Mixes the next `frames` timeline frames (at most what is left).
    pub fn next_chunk(&mut self, frames: usize) -> Vec<f32> {
        let n = frames.min(self.total_frames - self.produced);
        if n == 0 {
            return Vec::new();
        }
        let start = self.produced;
        // The duck targets' activity must be known through the end of this
        // chunk plus the merge-gap look-ahead.
        for index in 0..self.tracks.len() {
            if !self.needed[index] {
                continue;
            }
            let lookahead = match &self.tracks[index] {
                Some(track) if track.activity.is_some() => DUCK_LOOKAHEAD_FRAMES,
                _ => 0,
            };
            let through = (start + n + lookahead).min(self.total_frames);
            self.ensure_raw(index, through);
        }
        let mut master = vec![0.0_f32; n * CHANNELS];
        let mut contribution = vec![0.0_f32; n * CHANNELS];
        for index in 0..self.tracks.len() {
            if !self.audible[index] {
                continue;
            }
            // Ducking under another audible track's activity, read before
            // the track itself is borrowed mutably.
            let duck_spans: Option<Vec<(f64, f64)>> =
                self.tracks[index].as_ref().and_then(|track| {
                    track.duck_under.and_then(|target| {
                        if target < self.tracks.len() && target != index && self.audible[target] {
                            self.tracks[target]
                                .as_ref()
                                .and_then(|t| t.activity.as_ref())
                                .map(|activity| activity.spans().to_vec())
                        } else {
                            None
                        }
                    })
                });
            let Some(track) = self.tracks[index].as_mut() else {
                continue;
            };
            // This chunk's rendered frames, dropped from the track buffer.
            let take = n * CHANNELS;
            contribution.copy_from_slice(&track.raw[..take]);
            track.raw.drain(..take);
            track.raw_start += n;
            if let Some(spans) = duck_spans.as_deref()
                && !spans.is_empty()
            {
                let low = db_to_linear(track.duck_db);
                for frame in 0..n {
                    let t = (start + frame) as f64 / RATE;
                    let g = duck_gain(t, spans, low) as f32;
                    if g != 1.0 {
                        contribution[frame * CHANNELS] *= g;
                        contribution[frame * CHANNELS + 1] *= g;
                    }
                }
            }
            if track.gain_db != 0.0 {
                let g = db_to_linear(track.gain_db) as f32;
                for v in &mut contribution {
                    *v *= g;
                }
            }
            if !track.eq_spans.is_empty() {
                track.filter.process_spans(
                    &mut contribution,
                    n,
                    start as f64 / RATE,
                    &track.eq_spans,
                );
            }
            for (dst, src) in master.iter_mut().zip(&contribution) {
                *dst += src;
            }
        }
        if self.master_gain_db != 0.0 {
            let g = db_to_linear(self.master_gain_db) as f32;
            for v in &mut master {
                *v *= g;
            }
        }
        self.produced += n;
        if let Some(limiter) = self.master_limiter.as_mut() {
            limiter.push(&master)
        } else {
            master
        }
    }

    /// Ends the stream: flushes the master limiter if one is engaged (the
    /// export mix has none) and finishes the activity trackers, so the last
    /// open stretch ends at the timeline's end.
    pub fn finish(&mut self) -> Vec<f32> {
        for index in 0..self.tracks.len() {
            if let Some(track) = self.tracks[index].as_mut()
                && let Some(activity) = track.activity.as_mut()
            {
                activity.finish(self.total_frames);
            }
        }
        match self.master_limiter.as_mut() {
            Some(limiter) => limiter.finish(),
            None => Vec::new(),
        }
    }

    /// Renders track `index`'s raw frames up to `through` (timeline frames),
    /// clipping its clips into the track buffer and feeding the activity
    /// tracker when the track is a duck target.
    fn ensure_raw(&mut self, index: usize, through: usize) {
        let Some(track) = self.tracks[index].as_mut() else {
            return;
        };
        let have_end = track.raw_start + track.raw.len() / CHANNELS;
        if through <= have_end {
            return;
        }
        let from = have_end;
        let n = through - from;
        let mut chunk = vec![0.0_f32; n * CHANNELS];
        for (clip_index, clip) in track.clips.iter().enumerate() {
            if clip.duration.is_nan() || clip.duration <= 0.0 {
                continue;
            }
            let params = clip.params();
            let start_frame = params.start_frame();
            let end_frame = start_frame + params.duration_frames();
            if end_frame <= start_frame {
                continue;
            }
            let first = start_frame.max(from as i64).max(0);
            let last = end_frame.min(through as i64);
            if last <= first {
                continue;
            }
            let speed = params.speed();
            let clip_frames = self.source.clip_frames(index, clip_index);
            // A fast clip reads `speed` source frames per timeline frame; a
            // single chunk at speed 1000 would ask for 48M frames (384 MB)
            // in one `read_clip`. Render the range in pieces whose source
            // span stays under `MAX_PCM_READ_FRAMES` so the scratch buffer
            // (and each read) is bounded, whatever the speed.
            let piece_frames = ((MAX_PCM_READ_FRAMES as f64 / speed).floor() as usize).max(1);
            let mut piece_first = first as usize;
            let last = last as usize;
            while piece_first < last {
                let piece_last = (piece_first + piece_frames).min(last);
                // Clip-local source frames this piece reads: the
                // interpolation needs one frame past the last one.
                let lo = ((piece_first as i64 - start_frame) as f64 * speed).floor();
                let hi = ((piece_last as i64 - start_frame) as f64 * speed).ceil() + 1.0;
                let pcm_base = (lo.max(0.0) as i64).min(clip_frames as i64) as usize;
                let pcm_end = (hi.max(0.0) as i64).min(clip_frames as i64) as usize;
                let pcm_frames = pcm_end.saturating_sub(pcm_base);
                self.pcm_scratch.resize(pcm_frames * CHANNELS, 0.0);
                if pcm_frames > 0 {
                    self.source.read_clip(
                        index,
                        clip_index,
                        pcm_base,
                        &mut self.pcm_scratch[..pcm_frames * CHANNELS],
                    );
                }
                let out =
                    &mut chunk[(piece_first - from) * CHANNELS..(piece_last - from) * CHANNELS];
                render_clip_range(
                    &params,
                    &self.pcm_scratch,
                    pcm_base,
                    piece_first..piece_last,
                    out,
                );
                piece_first = piece_last;
            }
        }
        if let Some(activity) = track.activity.as_mut() {
            activity.push(&chunk);
        }
        track.raw.extend_from_slice(&chunk);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn close(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() <= eps
    }

    /// Stereo constant buffer (DC) of `seconds` at 48 kHz.
    fn constant(seconds: f64, value: f32) -> Vec<f32> {
        let frames = (seconds * RATE) as usize;
        vec![value; frames * 2]
    }

    fn sine_pcm(freq: f64, amplitude: f64, seconds: f64) -> Vec<f32> {
        let frames = (seconds * RATE) as usize;
        let mut out = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (2.0 * PI * freq * i as f64 / RATE).sin() * amplitude;
            out.push(v as f32);
            out.push(v as f32);
        }
        out
    }

    #[test]
    fn track_and_clip_gain_multiply_and_sum() {
        let mut timeline = MixTimeline::default();
        let mut first = MixTrack::default();
        let mut clip = MixClip::new(0.0, 0.5, constant(0.5, 0.25));
        clip.gain_db = -6.0206; // × 0.5
        first.clips.push(clip);
        timeline.tracks.push(first);
        let mut second = MixTrack {
            gain_db: -6.0206, // × 0.5
            ..MixTrack::default()
        };
        second
            .clips
            .push(MixClip::new(0.0, 1.0, constant(1.0, 0.25)));
        timeline.tracks.push(second);

        let mixed = mix(&timeline, 1.0);
        assert_eq!(mixed.len(), (RATE as usize) * 2);
        // 0.25 × clip 0.5 × track 1 (first) + 0.25 × clip 1 × track 0.5
        // (second) = 0.125 + 0.125 = 0.25. After the first clip ends:
        // only the second remains.
        assert!(close(mixed[1000 * 2], 0.25, 1e-3), "{}", mixed[1000 * 2]);
        let late = (0.75 * RATE) as usize * 2;
        assert!(close(mixed[late], 0.125, 1e-3), "{}", mixed[late]);
        // Mono result of a stereo sum: channels equal here.
        assert_eq!(mixed[1000 * 2], mixed[1000 * 2 + 1]);
        // After the timeline ends all is exact.
        let _ = mixed[RATE as usize * 2 - 1];
    }

    #[test]
    fn mute_and_solo_follow_the_original_rules() {
        let track = |value: f32, muted: bool, solo: bool| MixTrack {
            muted,
            solo,
            clips: vec![MixClip::new(0.0, 1.0, constant(1.0, value))],
            ..MixTrack::default()
        };
        // One muted track contributes nothing.
        let timeline = MixTimeline {
            tracks: vec![track(0.4, true, false), track(0.2, false, false)],
            ..MixTimeline::default()
        };
        assert!(close(mix(&timeline, 1.0)[0], 0.2, 1e-6));
        // With any track soloed, only soloed tracks are heard.
        let timeline = MixTimeline {
            tracks: vec![track(0.4, false, false), track(0.2, false, true)],
            ..MixTimeline::default()
        };
        assert!(close(mix(&timeline, 1.0)[0], 0.2, 1e-6));
        // A soloed track that is also muted stays silent.
        let timeline = MixTimeline {
            tracks: vec![
                track(0.4, false, false),
                track(0.2, true, true),
                track(0.1, false, true),
            ],
            ..MixTimeline::default()
        };
        assert!(close(mix(&timeline, 1.0)[0], 0.1, 1e-6));
    }

    #[test]
    fn fade_curves_shape_the_clip_edges() {
        let curve_at = |curve: FadeCurve, t: f64| -> f32 {
            let mut clip = MixClip::new(0.0, 1.0, constant(1.0, 1.0));
            clip.fade_in = 1.0;
            clip.fade_in_curve = curve;
            let mut timeline = MixTimeline::default();
            let mut track = MixTrack::default();
            track.clips.push(clip);
            timeline.tracks.push(track);
            let mixed = mix(&timeline, 1.0);
            mixed[(t * RATE) as usize * 2]
        };
        assert!(close(curve_at(FadeCurve::Linear, 0.25), 0.25, 1e-3));
        assert!(close(curve_at(FadeCurve::EaseIn, 0.5), 0.125, 2e-3));
        assert!(close(curve_at(FadeCurve::EaseOut, 0.5), 0.875, 2e-3));
        assert!(close(curve_at(FadeCurve::Smooth, 0.5), 0.5, 2e-3));
        assert!(close(
            curve_at(FadeCurve::EqualPower, 0.5),
            std::f32::consts::FRAC_1_SQRT_2,
            2e-3
        ));
        // Fade out on a clip: the end goes to zero.
        let mut clip = MixClip::new(0.0, 1.0, constant(1.0, 1.0));
        clip.fade_out = 0.5;
        clip.fade_out_curve = FadeCurve::Linear;
        let mut timeline = MixTimeline::default();
        let mut track = MixTrack::default();
        track.clips.push(clip);
        timeline.tracks.push(track);
        let mixed = mix(&timeline, 1.0);
        assert!(close(mixed[0], 1.0, 1e-6));
        let at = |t: f64| mixed[(t * RATE) as usize * 2 - 2];
        assert!(
            close(at(0.75), 0.5, 2e-3),
            "halfway through fade-out: {}",
            at(0.75)
        );
        assert!(mixed[RATE as usize * 2 - 1].abs() < 1e-3, "ends silent");
    }

    #[test]
    fn ducking_lowers_the_music_while_a1_speaks() {
        // Track 0 (A1): a 0.5 burst for 0.4 s then silence.
        let mut voice_clip = MixClip::new(0.0, 1.0, constant(1.0, 0.0));
        for frame in 0..(0.4 * RATE) as usize {
            voice_clip.pcm[frame * 2] = 0.5;
            voice_clip.pcm[frame * 2 + 1] = 0.5;
        }
        let mut a1 = MixTrack::default();
        a1.clips.push(voice_clip);
        // Track 1 (A2): constant music, ducked under A1 by −12 dB.
        let mut music = MixTrack {
            duck_under: Some(0),
            duck_db: -12.0,
            ..MixTrack::default()
        };
        music.clips.push(MixClip::new(0.0, 1.5, constant(1.5, 0.5)));
        let timeline = MixTimeline {
            tracks: vec![a1, music],
            ..MixTimeline::default()
        };
        let mixed = mix(&timeline, 1.5);
        // Mid-burst (0.2 s): A1's 0.5 + music at 0.5 × 10^(−12/20) ≈ 0.1256.
        let during = mixed[(0.2 * RATE) as usize * 2];
        let expected = 0.5 + 0.5 * 10.0_f32.powf(-12.0 / 20.0);
        assert!(
            close(during, expected, 2e-3),
            "during {during} vs {expected}"
        );
        // After A1 stops (0.4 s) the music releases over 0.5 s: at 0.65 s
        // (halfway) its gain is low + (1 − low)·0.5 ≈ 0.626.
        let low = 10.0_f64.powf(-12.0 / 20.0);
        let at_release = mixed[(0.65 * RATE) as usize * 2];
        let expected_release = (0.5 * (low + (1.0 - low) * 0.5)) as f32;
        assert!(
            close(at_release, expected_release, 0.02),
            "release {at_release} vs {expected_release}"
        );
        // Well after the release (1.2 s): full level again.
        let after = mixed[(1.2 * RATE) as usize * 2];
        assert!(close(after, 0.5, 1e-3), "after release {after}");
        // Activity spans: one merged span around the burst.
        let spans = activity_spans(&{
            let mut b = vec![0.0_f32; (RATE as usize) * 2];
            for frame in 0..(0.4 * RATE) as usize {
                b[frame * 2] = 0.5;
                b[frame * 2 + 1] = 0.5;
            }
            b
        });
        assert_eq!(spans.len(), 1);
        assert!(spans[0].0.abs() < 1e-6);
        assert!((spans[0].1 - 0.4).abs() < 0.06);
        assert_eq!(duck_gain(10.0, &spans, low), 1.0);
    }

    #[test]
    fn a_muted_or_unsoloed_duck_target_lets_the_music_back_up() {
        // A1 carries the 0.4 s burst, A2 the constant music ducked −12 dB.
        let music = |a1_muted: bool, a1_solo: bool, a2_solo: bool| -> MixTimeline {
            let mut voice = MixClip::new(0.0, 1.0, vec![0.0; 2 * RATE as usize]);
            for frame in 0..(0.4 * RATE) as usize {
                voice.pcm[frame * 2] = 0.5;
                voice.pcm[frame * 2 + 1] = 0.5;
            }
            let a1 = MixTrack {
                muted: a1_muted,
                solo: a1_solo,
                clips: vec![voice],
                ..MixTrack::default()
            };
            let a2 = MixTrack {
                solo: a2_solo,
                duck_under: Some(0),
                duck_db: -12.0,
                clips: vec![MixClip::new(0.0, 1.5, vec![0.5; 3 * RATE as usize])],
                ..MixTrack::default()
            };
            MixTimeline {
                tracks: vec![a1, a2],
                ..MixTimeline::default()
            }
        };
        // A1 muted: the reference track is not audible, so no ducking —
        // the music plays at full level throughout.
        let mixed = mix(&music(true, false, false), 1.5);
        let during = mixed[(0.2 * RATE) as usize * 2];
        assert!(
            close(during, 0.5, 1e-4),
            "muted reference still ducked: {during}"
        );
        // A2 soloed silences A1 (unsoloed = not audible): again no ducking.
        let mixed = mix(&music(false, false, true), 1.5);
        let during = mixed[(0.2 * RATE) as usize * 2];
        assert!(
            close(during, 0.5, 1e-4),
            "unsoloed reference still ducked: {during}"
        );
        // Sanity: with A1 audible the music is ducked as before.
        let mixed = mix(&music(false, false, false), 1.5);
        let during = mixed[(0.2 * RATE) as usize * 2];
        let expected = 0.5 + 0.5 * 10.0_f32.powf(-12.0 / 20.0);
        assert!(close(during, expected, 2e-3), "audible reference: {during}");
    }

    #[test]
    fn clip_eq_runs_over_the_clip_stretch() {
        // 2 s of 1 kHz at −14 dBFS, with a +6 dB bell at 1 kHz: the second
        // second should sit about 6 dB louder than the input.
        let clip = {
            let mut c = MixClip::new(0.0, 2.0, sine_pcm(1000.0, 0.2, 2.0));
            c.eq = Some(Equalizer::new(0.0, 6.0, 0.0, false));
            c
        };
        let mut track = MixTrack::default();
        track.clips.push(clip);
        let timeline = MixTimeline {
            tracks: vec![track],
            ..MixTimeline::default()
        };
        let mixed = mix(&timeline, 2.0);
        let rms = |data: &[f32], from: usize, to: usize| -> f64 {
            let slice = &data[from * 2..to * 2];
            let sum: f64 = slice.iter().map(|v| f64::from(*v) * f64::from(*v)).sum();
            (sum / slice.len() as f64).sqrt()
        };
        let input = sine_pcm(1000.0, 0.2, 2.0);
        let before = rms(&input, RATE as usize, 2 * RATE as usize);
        let after = rms(&mixed, RATE as usize, 2 * RATE as usize);
        let gained_db = 20.0 * (after / before).log10();
        assert!(
            (gained_db - 6.0).abs() < 0.6,
            "EQ in mixer measured {gained_db} dB"
        );
    }

    #[test]
    fn speed_resamples_by_linear_interpolation() {
        // A 440 Hz source clip played at 2×: half as long and 880 Hz.
        let clip = {
            let mut c = MixClip::new(0.0, 0.5, sine_pcm(440.0, 0.5, 1.0));
            c.speed = 2.0;
            c
        };
        let mut track = MixTrack::default();
        track.clips.push(clip);
        let timeline = MixTimeline {
            tracks: vec![track],
            ..MixTimeline::default()
        };
        let mixed = mix(&timeline, 1.0);
        // Count positive-going zero crossings over the first 0.4 s: 880 Hz → 0.4·880 = 352.
        let frames = (0.4 * RATE) as usize;
        let crossings = (1..frames)
            .filter(|f| mixed[(f - 1) * 2] <= 0.0 && mixed[f * 2] > 0.0)
            .count();
        assert!(
            (crossings as i64 - 352).abs() <= 6,
            "crossings {crossings} (expected ~352 for 880 Hz)"
        );
        // After 0.5 s (the clip's timeline duration) it is silent.
        let after = (0.6 * RATE) as usize * 2;
        assert!(mixed[after..].iter().all(|v| v.abs() < 1e-6));
    }

    #[test]
    fn master_limiter_holds_the_ceiling_and_master_gain_scales() {
        let make = |master_gain_db: f64, limiter: Option<f64>| {
            let mut track = MixTrack::default();
            track.clips.push(MixClip::new(0.0, 1.0, constant(1.0, 0.5)));
            let mut second = MixTrack::default();
            second
                .clips
                .push(MixClip::new(0.0, 1.0, constant(1.0, 0.5)));
            MixTimeline {
                tracks: vec![track, second],
                master_gain_db,
                limiter_ceiling_db: limiter,
            }
        };
        // Two 0.5 clips sum to 1.0; −6 dB master gain → 0.5.
        let gained = mix(&make(-6.0206, None), 1.0);
        assert!(close(gained[1000 * 2], 0.5, 1e-3));
        // With a −1 dBTP ceiling the steady output is at the ceiling.
        let ceiling_db = -1.0;
        let ceiling = 10.0_f64.powf(ceiling_db / 20.0) as f32;
        let limited = mix(&make(0.0, Some(ceiling_db)), 1.0);
        let peak = limited.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
        assert!(
            peak <= ceiling + 1e-4,
            "limited peak {peak} exceeds ceiling {ceiling}"
        );
        assert!(
            (f64::from(peak) - f64::from(ceiling)).abs() < 1e-3,
            "steady limiter output {peak} should sit at the ceiling {ceiling}"
        );
    }

    #[test]
    fn empty_timeline_is_silence_of_the_right_length() {
        let mixed = mix(&MixTimeline::default(), 0.5);
        assert_eq!(mixed.len(), (0.5 * RATE) as usize * 2);
        assert!(mixed.iter().all(|v| *v == 0.0));
        assert!(mix(&MixTimeline::default(), -1.0).is_empty());
        assert!(mix_frames(&MixTimeline::default(), 0).is_empty());
    }

    /// A [`ClipPcmSource`] over already-rendered PCM, indexed like the
    /// timeline's tracks and clips (the tests' stand-in for a decoder).
    struct PcmMap {
        clips: Vec<Vec<Vec<f32>>>,
        read_calls: usize,
        max_read: usize,
    }

    impl ClipPcmSource for PcmMap {
        fn clip_frames(&mut self, track: usize, clip: usize) -> usize {
            self.clips[track][clip].len() / CHANNELS
        }

        fn read_clip(&mut self, track: usize, clip: usize, from: usize, out: &mut [f32]) {
            self.read_calls += 1;
            self.max_read = self.max_read.max(out.len() / CHANNELS);
            let pcm = &self.clips[track][clip];
            let frames = pcm.len() / CHANNELS;
            for (i, dst) in out.as_chunks_mut::<CHANNELS>().0.iter_mut().enumerate() {
                let at = from + i;
                if at < frames {
                    dst[0] = pcm[at * CHANNELS];
                    dst[1] = pcm[at * CHANNELS + 1];
                } else {
                    dst[0] = 0.0;
                    dst[1] = 0.0;
                }
            }
        }
    }

    fn stream_clip_from(clip: &MixClip) -> StreamClip {
        StreamClip {
            start: clip.start,
            duration: clip.duration,
            clip_start: clip.clip_start,
            clip_duration: clip.clip_duration,
            gain_db: clip.gain_db,
            fade_in: clip.fade_in,
            fade_out: clip.fade_out,
            fade_in_curve: clip.fade_in_curve,
            fade_out_curve: clip.fade_out_curve,
            speed: clip.speed,
            eq: clip.eq,
        }
    }

    /// A timeline exercising every mixer feature: fades with curves, speed,
    /// per-clip EQ, track gains, ducking, a muted track and a solo-less mix.
    fn feature_timeline() -> MixTimeline {
        let eq = Some(Equalizer {
            on: true,
            cut_rumble: true,
            bass: 4.0,
            mid: -2.5,
            treble: 3.0,
        });
        let mut voice = MixClip::new(0.1, 1.3, sine_pcm(220.0, 0.6, 1.4));
        voice.gain_db = 2.0;
        voice.fade_in = 0.2;
        voice.fade_out = 0.15;
        voice.fade_in_curve = FadeCurve::EaseIn;
        voice.fade_out_curve = FadeCurve::Smooth;
        voice.eq = eq;
        let mut retimed = MixClip::new(1.7, 0.9, sine_pcm(330.0, 0.5, 1.6));
        retimed.speed = 1.6;
        retimed.fade_in = 0.05;
        retimed.clip_start = 1.5;
        retimed.clip_duration = 1.4;
        let mut music = MixClip::new(0.0, 3.0, sine_pcm(110.0, 0.35, 3.0));
        music.gain_db = -3.0;
        music.eq = Some(Equalizer {
            on: true,
            cut_rumble: false,
            bass: -4.0,
            mid: 0.0,
            treble: 1.5,
        });
        let mut quiet = MixClip::new(0.0, 2.0, sine_pcm(440.0, 0.2, 2.0));
        quiet.gain_db = 1.5;
        MixTimeline {
            tracks: vec![
                MixTrack {
                    gain_db: 1.0,
                    muted: false,
                    solo: false,
                    duck_under: None,
                    duck_db: -12.0,
                    clips: vec![voice, retimed],
                },
                MixTrack {
                    gain_db: -1.5,
                    muted: false,
                    solo: false,
                    duck_under: Some(0),
                    duck_db: -9.0,
                    clips: vec![music],
                },
                MixTrack {
                    gain_db: 0.0,
                    muted: true,
                    solo: false,
                    duck_under: None,
                    duck_db: -12.0,
                    clips: vec![quiet],
                },
            ],
            master_gain_db: -0.7,
            limiter_ceiling_db: None,
        }
    }

    fn stream_tracks(timeline: &MixTimeline) -> Vec<StreamTrack> {
        timeline
            .tracks
            .iter()
            .map(|track| StreamTrack {
                gain_db: track.gain_db,
                muted: track.muted,
                solo: track.solo,
                duck_under: track.duck_under,
                duck_db: track.duck_db,
                clips: track.clips.iter().map(stream_clip_from).collect(),
            })
            .collect()
    }

    #[test]
    fn streaming_mix_is_bit_identical_to_the_whole_buffer_mix() {
        let timeline = feature_timeline();
        let frames = (3.0 * RATE) as usize;
        let whole = mix_frames(&timeline, frames);
        for chunk in [1usize, 977, 2400, 2401, 48000, 33333] {
            let mut source = PcmMap {
                clips: timeline
                    .tracks
                    .iter()
                    .map(|t| t.clips.iter().map(|c| c.pcm.clone()).collect())
                    .collect(),
                read_calls: 0,
                max_read: 0,
            };
            let tracks = stream_tracks(&timeline);
            let mut mixer = StreamMixer::new(
                tracks,
                timeline.master_gain_db,
                timeline.limiter_ceiling_db,
                frames,
                &mut source,
            );
            let mut out = Vec::with_capacity(frames * 2);
            loop {
                let piece = mixer.next_chunk(chunk);
                if piece.is_empty() {
                    break;
                }
                out.extend_from_slice(&piece);
            }
            out.extend_from_slice(&mixer.finish());
            assert_eq!(mixer.produced(), frames, "chunk {chunk}");
            assert_eq!(out.len(), whole.len(), "chunk {chunk}");
            let first_diff = out
                .iter()
                .zip(&whole)
                .position(|(a, b)| a.to_bits() != b.to_bits());
            assert!(
                first_diff.is_none(),
                "chunk {chunk}: sample {first_diff:?} differs ({:?} vs {:?})",
                first_diff.map(|i| out[i]),
                first_diff.map(|i| whole[i])
            );
            assert!(
                source.max_read < frames,
                "the streaming mixer must read the clips a window at a time, not whole (read {} of {frames} frames)",
                source.max_read
            );
        }
    }

    #[test]
    fn streaming_mix_matches_with_ducking_lookahead_across_chunk_edges() {
        // Ducking spans that end just before a chunk edge, resume after a
        // gap shorter than the merge gap, and stop near the timeline end:
        // the look-ahead must give the chunked mix the same gains as the
        // whole-buffer one.
        let mut voice_pcm = vec![0.0_f32; (2.0 * RATE) as usize * 2];
        // Stretches: 0.20–0.30 s, 0.40–0.50 s (gap 0.10 < 0.35 merges),
        // 0.90–0.95 s, and 1.60 s–end (cut by the timeline end).
        let stretches: [(f64, f64); 4] = [(0.20, 0.30), (0.40, 0.50), (0.90, 0.95), (1.60, 2.5)];
        for (from, to) in stretches {
            let a = (from * RATE) as usize;
            let b = ((to.min(2.0)) * RATE) as usize;
            for frame in a..b {
                voice_pcm[frame * 2] = 0.25;
                voice_pcm[frame * 2 + 1] = -0.25;
            }
        }
        let voice = MixClip::new(0.0, 2.0, voice_pcm);
        let music = MixClip::new(0.0, 2.0, sine_pcm(150.0, 0.4, 2.0));
        let timeline = MixTimeline {
            tracks: vec![
                MixTrack {
                    duck_under: None,
                    clips: vec![voice],
                    ..MixTrack::default()
                },
                MixTrack {
                    duck_under: Some(0),
                    duck_db: -12.0,
                    clips: vec![music],
                    ..MixTrack::default()
                },
            ],
            master_gain_db: 0.0,
            limiter_ceiling_db: None,
        };
        let frames = (2.0 * RATE) as usize;
        let whole = mix_frames(&timeline, frames);
        for chunk in [2400usize, 2401, 4800, 19200, 19201, 7200] {
            let mut source = PcmMap {
                clips: timeline
                    .tracks
                    .iter()
                    .map(|t| t.clips.iter().map(|c| c.pcm.clone()).collect())
                    .collect(),
                read_calls: 0,
                max_read: 0,
            };
            let tracks = stream_tracks(&timeline);
            let mut mixer = StreamMixer::new(
                tracks,
                timeline.master_gain_db,
                timeline.limiter_ceiling_db,
                frames,
                &mut source,
            );
            let mut out = Vec::new();
            loop {
                let piece = mixer.next_chunk(chunk);
                if piece.is_empty() {
                    break;
                }
                out.extend_from_slice(&piece);
            }
            assert_eq!(out, whole, "chunk {chunk}");
        }
    }

    #[test]
    fn streaming_mix_matches_with_the_master_limiter_and_short_timelines() {
        let mut timeline = feature_timeline();
        timeline.limiter_ceiling_db = Some(-3.0);
        for seconds in [2.0_f64, 0.003] {
            let frames = (seconds * RATE) as usize;
            let whole = mix_frames(&timeline, frames);
            for chunk in [512usize, 48000] {
                let mut source = PcmMap {
                    clips: timeline
                        .tracks
                        .iter()
                        .map(|t| t.clips.iter().map(|c| c.pcm.clone()).collect())
                        .collect(),
                    read_calls: 0,
                    max_read: 0,
                };
                let tracks = stream_tracks(&timeline);
                let mut mixer = StreamMixer::new(
                    tracks,
                    timeline.master_gain_db,
                    timeline.limiter_ceiling_db,
                    frames,
                    &mut source,
                );
                let mut out = Vec::new();
                loop {
                    let piece = mixer.next_chunk(chunk);
                    if piece.is_empty() {
                        break;
                    }
                    out.extend_from_slice(&piece);
                }
                out.extend_from_slice(&mixer.finish());
                assert_eq!(out.len(), whole.len(), "{seconds} s / chunk {chunk}");
                let diff = out
                    .iter()
                    .zip(&whole)
                    .position(|(a, b)| a.to_bits() != b.to_bits());
                assert!(
                    diff.is_none(),
                    "{seconds} s / chunk {chunk}: first diff at frame {:?}: {:?} vs {:?}",
                    diff.map(|i| i / 2),
                    diff.map(|i| out[i]),
                    diff.map(|i| whole[i])
                );
            }
        }
    }

    #[test]
    fn streaming_mix_matches_with_a_high_speed_clip() {
        // A clip at speed 16.0: one 48 kHz chunk reads 16 x 48000 = 768000
        // source frames (more than one 10 s read piece of the streaming
        // mixer), so the piece splitting and the interpolation across
        // pieces must give exactly the whole-buffer result.
        let source = sine_pcm(220.0, 0.5, 16.0);
        let mut fast = MixClip::new(0.05, 0.95, source);
        fast.speed = 16.0;
        fast.gain_db = -1.0;
        fast.fade_in = 0.02;
        fast.fade_out = 0.03;
        let mut tail = MixClip::new(0.3, 0.7, sine_pcm(330.0, 0.3, 0.7));
        tail.gain_db = 2.0;
        let timeline = MixTimeline {
            tracks: vec![
                MixTrack {
                    clips: vec![fast],
                    ..MixTrack::default()
                },
                MixTrack {
                    clips: vec![tail],
                    ..MixTrack::default()
                },
            ],
            master_gain_db: -0.5,
            limiter_ceiling_db: None,
        };
        let frames = 48_000usize;
        let whole = mix_frames(&timeline, frames);
        for chunk in [48000usize, 2401, 977, 33333] {
            let mut source = PcmMap {
                clips: timeline
                    .tracks
                    .iter()
                    .map(|t| t.clips.iter().map(|c| c.pcm.clone()).collect())
                    .collect(),
                read_calls: 0,
                max_read: 0,
            };
            let tracks = stream_tracks(&timeline);
            let mut mixer = StreamMixer::new(
                tracks,
                timeline.master_gain_db,
                timeline.limiter_ceiling_db,
                frames,
                &mut source,
            );
            let mut out = Vec::new();
            loop {
                let piece = mixer.next_chunk(chunk);
                if piece.is_empty() {
                    break;
                }
                out.extend_from_slice(&piece);
            }
            out.extend_from_slice(&mixer.finish());
            assert_eq!(out.len(), whole.len(), "chunk {chunk}");
            assert_eq!(out, whole, "chunk {chunk}");
            // The mixer asks for at most MAX_PCM_READ_FRAMES of source at a
            // time (plus the interpolation neighbour), whatever the speed.
            assert!(
                source.max_read <= MAX_PCM_READ_FRAMES + 2,
                "chunk {chunk}: read {} source frames at once (cap {MAX_PCM_READ_FRAMES})",
                source.max_read
            );
        }
    }

    #[test]
    fn activity_tracker_matches_activity_spans_over_the_whole_buffer() {
        // Steps of 0.05 s; activity patterns around gaps of 0.30 and 0.40 s
        // (just inside and just outside the merge gap) and a tail.
        let frames = 96000usize; // 2 s
        let mut buffer = vec![0.0_f32; frames * 2];
        let step = (DUCK_ACTIVITY_STEP_SECS * RATE) as usize;
        for (first_step, last_step) in [(1, 3), (9, 11), (19, 20), (27, 29), (35, 40)] {
            for frame in first_step * step..last_step * step {
                buffer[frame * 2] = 0.2;
            }
        }
        let expected = activity_spans(&buffer);
        for chunk in [1usize, 100, 2400, 2399, 4801] {
            let mut tracker = ActivityTracker::new();
            for piece in buffer.chunks(chunk * 2) {
                tracker.push(piece);
            }
            tracker.finish(frames);
            assert_eq!(tracker.spans(), expected.as_slice(), "chunk {chunk}");
        }
    }
}

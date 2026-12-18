//! The render IR: a project compiled into plain data a renderer, exporter or
//! player can consume frame by frame. Pure data and pure functions — no
//! decoding, no GPU, no audio device.
//!
//! [`RenderPlan::compile`] lays out every video layer with its source time
//! mapping (speed, ramp, reverse, freeze), grade and LUT reference, effects,
//! transition factors and text draw instruction, plus the audio mix plan
//! (per-clip source span, gain, fades, equalizer, ducking and the export's
//! loudness target). [`RenderPlan::frame_at`] resolves what is drawn at one
//! output time.

use std::collections::BTreeMap;

use crate::captions::CaptionStyle;
use crate::effects::{
    ChromaKey, ClipBlend, ClipMask, ClipTransform, Equalizer, FilmGrain, HueSaturation,
    LevelsAdjust, VoiceIsolation,
};
use crate::export::ExportSettings;
use crate::grade::ColorGrade;
use crate::model::{Clip, ClipKind, MediaAsset, Track};
use crate::ramp::{SourceClock, SpeedRamp};
use crate::text::{Rgba, TextShadow, TextStyle};
use crate::transition::{AudioCrossfade, TransitionEdge, TransitionKind, TransitionPlan};
use crate::{AssetId, ClipId, Project, TrackId};

/// Where a layer's picture comes from.
#[derive(Debug, Clone, PartialEq)]
pub enum LayerSource {
    /// A video file (possibly a freeze frame, which reads one frame).
    Media {
        asset_id: AssetId,
        path: String,
        file_length: Option<f64>,
    },
    /// A still image file.
    Still { asset_id: AssetId, path: String },
    /// A solid colour (alpha included).
    Solid { color: Rgba },
    /// A title; the text and style are in [`RenderLayerPlan::text`].
    Text,
}

/// The resolved colour-grade reference for one clip: the grade parameters
/// and, when the look names a `.cube` file, the LUT path and strength.
#[derive(Debug, Clone, PartialEq)]
pub struct GradePlan {
    pub grade: ColorGrade,
    /// The `.cube` file when the look is a file rather than a built-in look.
    pub lut: Option<LutRef>,
    /// A Log clip with this grade keeps its Log image for the LUT.
    pub keeps_log: bool,
}

/// A `.cube` look reference (original `ColorGrade.look` when it is a path).
#[derive(Debug, Clone, PartialEq)]
pub struct LutRef {
    pub path: String,
    pub intensity: f64,
    pub is_log: bool,
}

/// The visual effects a layer carries, switched-on ones only.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayerEffects {
    pub mask: Option<ClipMask>,
    pub green_screen: Option<ChromaKey>,
    pub grain: Option<FilmGrain>,
    pub blend: Option<ClipBlend>,
    pub drop_shadow: Option<TextShadow>,
    pub hue_saturation: Option<HueSaturation>,
    pub levels: Option<LevelsAdjust>,
}

/// The text drawing instruction of a title layer (sizes scaled to the
/// output frame's height, as the original's `TextRenderer` does).
#[derive(Debug, Clone, PartialEq)]
pub struct TextDraw {
    pub style: TextStyle,
    /// Font size in output pixels: `style.size * output_height / 1080`.
    pub font_px: f64,
    /// Outline width in output pixels (0 when no outline).
    pub outline_px: f64,
    /// Shadow blur and distance in output pixels (0 when no shadow).
    pub shadow_blur_px: f64,
    pub shadow_distance_px: f64,
}

/// How transitions change the way one layer is drawn (original
/// `TransitionPlan`, resolved per clip).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RenderTransition {
    pub lead_in: f64,
    pub tail_out: f64,
    pub reveal: Option<TransitionEdge>,
    pub conceal: Option<TransitionEdge>,
}

/// One video layer of the plan.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderLayerPlan {
    pub clip_id: ClipId,
    pub track_id: TrackId,
    /// Stacking order: 0 is drawn first (bottom), later ones cover it.
    pub z: usize,
    pub kind: ClipKind,
    /// The clip's own time range.
    pub clip_start: f64,
    pub clip_end: f64,
    /// When the layer is drawn, including transition lead-in/tail-out.
    pub start: f64,
    pub end: f64,
    pub source: LayerSource,
    /// Source↔timeline mapping (freeze frames hold their frame; ramps map
    /// through their curve; reversed clips read the file from the end).
    pub clock: Option<SourceClock>,
    pub reversed: bool,
    pub freeze: bool,
    /// The transition into this clip, and the resolved span plan.
    pub transition_in: Option<TransitionKind>,
    pub transition: RenderTransition,
    pub fade_in: f64,
    pub fade_out: f64,
    pub fade_in_curve: crate::effects::FadeCurve,
    pub fade_out_curve: crate::effects::FadeCurve,
    pub transform: Option<ClipTransform>,
    pub grade: Option<GradePlan>,
    pub effects: LayerEffects,
    pub text: Option<TextDraw>,
}

impl RenderLayerPlan {
    /// The clip's own fade level at time `t` (original `RenderLayer.opacity`'s
    /// fade part).
    fn fade_level(&self, t: f64) -> f64 {
        let mut o = 1.0_f64;
        let ft = t.clamp(self.clip_start, self.clip_end);
        if self.fade_in > 0.0 {
            o = o.min(
                self.fade_in_curve
                    .apply((ft - self.clip_start) / self.fade_in),
            );
        }
        if self.fade_out > 0.0 {
            o = o.min(
                self.fade_out_curve
                    .apply((self.clip_end - ft) / self.fade_out),
            );
        }
        o.clamp(0.0, 1.0)
    }

    /// Slowest and fastest the layer plays.
    pub fn speed_range(&self) -> (f64, f64) {
        match &self.clock {
            Some(clock) => match &clock.ramp {
                Some(ramp) => ramp.extremes(clock.speed),
                None => (clock.speed, clock.speed),
            },
            None => (1.0, 1.0),
        }
    }

    /// Whether the layer is drawn at time `t` (original compositor's filter:
    /// `t >= start && t < end`).
    fn covers(&self, t: f64) -> bool {
        t >= self.start && t < self.end
    }

    /// Resolves this layer as drawn at output time `t`.
    pub fn frame_layer(&self, t: f64) -> FrameLayer {
        let (source_time, file_time) = match (&self.clock, &self.source) {
            (Some(clock), LayerSource::Media { file_length, .. }) => {
                let s = clock.source_at(t);
                let file = match (self.reversed, file_length) {
                    (true, Some(length)) => (length - s).clamp(0.0, *length),
                    _ => s,
                };
                (Some(s), Some(file))
            }
            _ => (None, None),
        };
        let transform = self
            .transform
            .as_ref()
            .and_then(|tf| tf.at(t - self.clip_start));
        let fade = self.fade_level(t);
        let mut opacity = fade;
        let mut reveal_progress = None;
        let mut conceal_progress = None;
        if let Some(r) = self.transition.reveal {
            reveal_progress = Some(r.progress(t));
            if r.kind != TransitionKind::Wipe {
                opacity *= r.progress(t);
            }
        }
        if let Some(c) = self.transition.conceal {
            conceal_progress = Some(c.progress(t));
            opacity *= 1.0 - c.progress(t);
        }
        if let Some(blend) = &self.effects.blend {
            opacity *= blend.opacity / 100.0;
        }
        let opacity = opacity.clamp(0.0, 1.0);
        let wipe = self.transition.reveal.and_then(|r| {
            if r.kind == TransitionKind::Wipe && t < r.end {
                let p = r.progress(t);
                Some(p * p * (3.0 - 2.0 * p))
            } else {
                None
            }
        });
        FrameLayer {
            clip_id: self.clip_id,
            track_id: self.track_id,
            z: self.z,
            kind: self.kind,
            source: self.source.clone(),
            reversed: self.reversed,
            freeze: self.freeze,
            source_time,
            file_time,
            transform,
            opacity,
            fade_opacity: fade,
            reveal: self.transition.reveal.map(|e| (e.kind, e.progress(t))),
            conceal: self.transition.conceal.map(|e| (e.kind, e.progress(t))),
            reveal_progress,
            conceal_progress,
            wipe,
            grade: self.grade.clone(),
            effects: self.effects.clone(),
            text: self.text.clone(),
        }
    }
}

/// One layer as drawn in a single output frame.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameLayer {
    pub clip_id: ClipId,
    pub track_id: TrackId,
    pub z: usize,
    pub kind: ClipKind,
    pub source: LayerSource,
    pub reversed: bool,
    pub freeze: bool,
    /// Source time in the clip's own coordinate space (timeline `t` mapped
    /// through speed/ramp/freeze).
    pub source_time: Option<f64>,
    /// Time in the media file itself, after reversed and freeze handling.
    pub file_time: Option<f64>,
    /// Transform resolved at this time (zoom/move curves applied), `None`
    /// for the plain full frame.
    pub transform: Option<ClipTransform>,
    /// Combined opacity: clips fades, transition reveal/conceal and blend
    /// opacity.
    pub opacity: f64,
    /// The clip's own fade level only.
    pub fade_opacity: f64,
    /// Transition into this layer: kind and progress at `t`.
    pub reveal: Option<(TransitionKind, f64)>,
    /// Transition out of this layer: kind and progress at `t`.
    pub conceal: Option<(TransitionKind, f64)>,
    pub reveal_progress: Option<f64>,
    pub conceal_progress: Option<f64>,
    /// Wipe amount (0...1 from the left) while a wipe reveal is running.
    pub wipe: Option<f64>,
    pub grade: Option<GradePlan>,
    pub effects: LayerEffects,
    pub text: Option<TextDraw>,
}

/// What is drawn at one output time.
#[derive(Debug, Clone, PartialEq)]
pub struct FramePlan {
    /// Frame number (`round(t * fps)`).
    pub frame: u64,
    pub time: f64,
    /// Layers drawn at this time, bottom to top.
    pub layers: Vec<FrameLayer>,
}

/// Ducking rule of an audio track (original `Track.duckUnder` / `duckDB`).
#[derive(Debug, Clone, PartialEq)]
pub struct DuckSpec {
    /// The track whose sound turns this one down.
    pub under_track: TrackId,
    /// How far down, in dB (negative).
    pub amount_db: f64,
    /// Seconds to ease down just before the voice starts.
    pub attack: f64,
    /// Seconds to release after the voice stops.
    pub release: f64,
}

impl DuckSpec {
    pub const ATTACK: f64 = 0.15;
    pub const RELEASE: f64 = 0.5;

    /// The ducking gain at time `t` given the voice track's activity spans
    /// (original `AudioLevels.duckGain`).
    pub fn gain_at(&self, t: f64, spans: &[(f64, f64)]) -> f64 {
        let low = 10f64.powf(self.amount_db / 20.0);
        let mut g = 1.0_f64;
        for &(start, end) in spans {
            if t < start - self.attack || t > end + self.release {
                continue;
            }
            let f = if t < start {
                (start - t) / self.attack
            } else if t > end {
                (t - end) / self.release
            } else {
                0.0
            };
            g = g.min(low + (1.0 - low) * f);
        }
        g
    }
}

/// One audio track's mixing parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioTrackPlan {
    pub track_id: TrackId,
    /// Position in `audio_tracks` (0 = A1).
    pub index: usize,
    pub name: Option<String>,
    pub gain_db: f64,
    pub muted: bool,
    pub solo: bool,
    pub locked: bool,
    /// Whether the track is heard: not muted, and soloed when any track is.
    pub audible: bool,
    pub duck: Option<DuckSpec>,
}

/// One audio clip's mixing instructions.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioClipPlan {
    pub clip_id: ClipId,
    pub track_id: TrackId,
    pub asset_id: Option<AssetId>,
    pub path: Option<String>,
    /// The asset's full length in seconds (for reversed mapping and bounds).
    pub file_length: Option<f64>,
    /// Timeline range of the clip itself (before any transition crossfade;
    /// see [`AudioClipPlan::playback_window`]).
    pub start: f64,
    pub duration: f64,
    pub source_start: f64,
    /// End of the source span (`source_start + source_length`).
    pub source_end: f64,
    pub speed: f64,
    pub ramp: Option<SpeedRamp>,
    pub speed_range: (f64, f64),
    pub reversed: bool,
    pub freeze: bool,
    /// The clip's own gain and its track's gain, in dB.
    pub gain_db: f64,
    pub track_gain_db: f64,
    pub audible: bool,
    pub fade_in: f64,
    pub fade_out: f64,
    pub fade_in_curve: crate::effects::FadeCurve,
    pub fade_out_curve: crate::effects::FadeCurve,
    pub eq: Option<Equalizer>,
    pub voice_isolation: Option<VoiceIsolation>,
    /// Crossfades under transitions (original `audioCrossfade`). A
    /// crossfade extends the sound past its own edges: `lead_in` seconds
    /// before `start` and `tail_out` seconds after `start + duration`,
    /// which [`AudioClipPlan::playback_window`] folds into the playback
    /// span; [`AudioClipPlan::gain_at`] already includes the crossfade gain.
    pub crossfade: AudioCrossfade,
    /// Ducking under another track's sound (only on an audible audio track
    /// whose voice track is also audible).
    pub duck: Option<DuckSpec>,
}

impl AudioClipPlan {
    /// The source time (in the clip's source coordinate space, before
    /// reversed mapping) at timeline time `t`, through its speed/ramp.
    pub fn source_at(&self, t: f64) -> f64 {
        SourceClock {
            start: self.start,
            source_start: self.source_start,
            speed: self.speed,
            ramp: self.ramp.clone(),
        }
        .source_at(t)
    }

    /// The timeline span and source span an audio renderer should read,
    /// with the transition crossfade's lead-in and tail-out folded in:
    /// `(play_start, play_end, source_at(play_start), source_at(play_end))`.
    /// The clip's sound plays from `play_start` to `play_end`; the crossfade
    /// gain itself is in [`AudioClipPlan::gain_at`].
    pub fn playback_window(&self) -> (f64, f64, f64, f64) {
        let play_start = self.start - self.crossfade.lead_in;
        let play_end = self.start + self.duration + self.crossfade.tail_out;
        (
            play_start,
            play_end,
            self.source_at(play_start),
            self.source_at(play_end),
        )
    }

    /// Linear gain at timeline time `t`, without ducking: the clip and
    /// track gains, the clip's fades (with curves) and any transition
    /// crossfade.
    pub fn gain_at(&self, t: f64) -> f64 {
        if !self.audible {
            return 0.0;
        }
        let base = 10f64.powf((self.gain_db + self.track_gain_db) / 20.0);
        let fades = fade_gain(
            t,
            self.start,
            self.start + self.duration,
            self.fade_in,
            self.fade_out,
            self.fade_in_curve,
            self.fade_out_curve,
        );
        base * fades * self.crossfade.gain_at(t)
    }
}

/// Shared fade envelope used by the audio plan (original `Clip.fadeGain`).
pub fn fade_gain(
    t: f64,
    start: f64,
    end: f64,
    fade_in: f64,
    fade_out: f64,
    in_curve: crate::effects::FadeCurve,
    out_curve: crate::effects::FadeCurve,
) -> f64 {
    let mut g = 1.0_f64;
    if fade_in > 0.0 {
        g = g.min(in_curve.apply((t - start) / fade_in));
    }
    if fade_out > 0.0 {
        g = g.min(out_curve.apply((end - t) / fade_out));
    }
    g.clamp(0.0, 1.0)
}

/// The loudness stage the export applies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoudnessPlan {
    /// Target integrated loudness in LUFS (`None` leaves levels alone).
    pub target_lufs: Option<f64>,
    /// True-peak ceiling in dBTP the limiter uses.
    pub true_peak_db: f64,
}

/// The whole audio mix description.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioPlan {
    pub tracks: Vec<AudioTrackPlan>,
    pub clips: Vec<AudioClipPlan>,
    pub loudness: LoudnessPlan,
}

/// The output frame description: size, crop window and frame rate.
#[derive(Debug, Clone, PartialEq)]
pub struct OutputSpec {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub hdr: bool,
    /// The sequence frame size the project was authored at.
    pub sequence_width: u32,
    pub sequence_height: u32,
    /// The sequence canvas the layers and text are laid out on before the
    /// output crop: the output size itself, or the project-aspect box the
    /// crop window is taken from (original `CompositionBuilder`'s `canvas`).
    pub canvas_width: u32,
    pub canvas_height: u32,
    /// Normalized crop of the sequence the output shows.
    pub crop: crate::export::NormalizedCrop,
    /// Whether the output crops the sequence.
    pub crops: bool,
}

/// The compiled render plan for one project and export configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderPlan {
    pub output: OutputSpec,
    /// When the last clip ends.
    pub duration: f64,
    /// Total output frames.
    pub frame_count: u64,
    pub layers: Vec<RenderLayerPlan>,
    pub audio: AudioPlan,
    /// The caption track's style, when the project has a caption track.
    /// Caption blocks need the file transcripts and are laid out by the
    /// consumer with `CaptionLayout::blocks(project, transcript)` (or
    /// `caption_style`/`captions_hidden` alone when no words are wanted).
    pub caption_style: Option<CaptionStyle>,
    pub captions_hidden: bool,
}

impl RenderPlan {
    /// Compiles a project with the given export settings.
    pub fn compile(project: &Project, settings: &ExportSettings) -> RenderPlan {
        let duration = project.duration();
        let (out_w, out_h) = settings.render_size(project.width, project.height);
        let crops = settings.crops(project.width, project.height);
        let crop = if crops {
            settings.crop_window(project.width, project.height)
        } else {
            crate::export::NormalizedCrop {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            }
        };
        // The canvas the sequence is laid out on before the crop: the
        // output's own size, or the project-aspect box a crop window is
        // taken from (original `CompositionBuilder.build` `canvas`).
        let (canvas_w, canvas_h) = if crops && project.width > 0 && project.height > 0 {
            let pa = f64::from(project.width) / f64::from(project.height);
            let oa = f64::from(out_w) / f64::from(out_h.max(1));
            if (pa - oa).abs() <= 0.001 {
                (out_w, out_h)
            } else if pa > oa {
                (((f64::from(out_h) * pa).round()) as u32, out_h)
            } else {
                (out_w, ((f64::from(out_w) / pa).round()) as u32)
            }
        } else {
            (out_w, out_h)
        };
        let output = OutputSpec {
            width: out_w,
            height: out_h,
            fps: project.fps,
            hdr: project.hdr == Some(true),
            sequence_width: project.width,
            sequence_height: project.height,
            canvas_width: canvas_w,
            canvas_height: canvas_h,
            crop,
            crops,
        };
        let layers = compile_video_layers(project, &output);
        let audio = compile_audio(project, settings);
        let frame_count = if project.fps > 0.0 && duration > 0.0 {
            (duration * project.fps).round().max(1.0) as u64
        } else {
            0
        };
        RenderPlan {
            output,
            duration,
            frame_count,
            layers,
            audio,
            caption_style: project.captions.as_ref().map(|c| c.style.clone()),
            captions_hidden: project.captions.as_ref().is_some_and(|c| c.hidden),
        }
    }

    /// What is drawn at output time `t` (seconds): the layers whose drawn
    /// window covers `t`, bottom to top, with their per-frame state resolved.
    pub fn frame_at(&self, t: f64) -> FramePlan {
        let frame = if self.output.fps > 0.0 {
            (t.max(0.0) * self.output.fps).round() as u64
        } else {
            0
        };
        let layers = self
            .layers
            .iter()
            .filter(|layer| layer.covers(t))
            .map(|layer| layer.frame_layer(t))
            .collect();
        FramePlan {
            frame,
            time: t,
            layers,
        }
    }

    /// What is drawn at output frame `index` (`index / fps` seconds).
    pub fn frame_index(&self, index: u64) -> FramePlan {
        let fps = self.output.fps;
        let t = if fps > 0.0 { index as f64 / fps } else { 0.0 };
        self.frame_at(t)
    }
}

fn compile_video_layers(project: &Project, output: &OutputSpec) -> Vec<RenderLayerPlan> {
    let tol = 0.5 / project.fps;
    let has_transitions = project.clips.iter().any(|c| c.transition_in.is_some());
    let mut per_track: BTreeMap<TrackId, Vec<&Clip>> = BTreeMap::new();
    for track in &project.video_tracks {
        let mut clips: Vec<&Clip> = project
            .clips
            .iter()
            .filter(|c| c.track_id == track.id && c.kind != ClipKind::Audio)
            .collect();
        clips.sort_by(|a, b| a.start.total_cmp(&b.start));
        per_track.insert(track.id, clips);
    }
    let mut layers = Vec::new();
    for track in &project.video_tracks {
        if track.hidden {
            continue;
        }
        let Some(clips) = per_track.get(&track.id) else {
            continue;
        };
        for (index, clip) in clips.iter().enumerate() {
            let plan: TransitionPlan = if has_transitions && clip.kind != ClipKind::Audio {
                let prev = if index > 0
                    && clips[index - 1].kind != ClipKind::Audio
                    && (clips[index - 1].end() - clip.start).abs() <= tol
                {
                    Some(clips[index - 1])
                } else {
                    None
                };
                let next = if index + 1 < clips.len()
                    && clips[index + 1].kind != ClipKind::Audio
                    && (clips[index + 1].start - clip.end()).abs() <= tol
                {
                    Some(clips[index + 1])
                } else {
                    None
                };
                project.transition_plan_between(clip, prev, next)
            } else {
                TransitionPlan::default()
            };
            if let Some(layer) = build_layer(project, clip, &plan, layers.len(), output) {
                layers.push(layer);
            }
        }
    }
    layers
}

fn build_layer(
    project: &Project,
    clip: &Clip,
    plan: &TransitionPlan,
    z: usize,
    output: &OutputSpec,
) -> Option<RenderLayerPlan> {
    let asset: Option<&MediaAsset> = clip.asset_id.and_then(|id| project.asset(id));
    let source = match clip.kind {
        ClipKind::Video => {
            let asset = asset?;
            LayerSource::Media {
                asset_id: asset.id,
                path: asset.url().to_owned(),
                file_length: Some(asset.duration),
            }
        }
        ClipKind::Image => {
            let asset = asset?;
            LayerSource::Still {
                asset_id: asset.id,
                path: asset.url().to_owned(),
            }
        }
        ClipKind::Solid => LayerSource::Solid { color: clip.color },
        ClipKind::Text => LayerSource::Text,
        ClipKind::Audio => return None,
    };
    // The shown clip includes a transition's lead-in/tail-out: its start
    // moves back and its source in point follows, as in the original's
    // RenderLayer construction.
    let mut shown = clip.clone();
    shown.start -= plan.lead_in;
    if !clip.is_freeze() && clip.plays_source() {
        shown.source_start = clip.source_time_at(shown.start);
    }
    shown.duration += plan.lead_in + plan.tail_out;
    let clock = match source {
        LayerSource::Media { .. } | LayerSource::Still { .. } => {
            Some(SourceClock::from_clip(&shown))
        }
        _ => None,
    };
    let footage = matches!(clip.kind, ClipKind::Video | ClipKind::Image);
    // As in the original's `GradeBaker.cube(for:)`, only footage is graded
    // (solids and titles are not), and a neutral or switched-off grade
    // bakes no colour change at all.
    let grade = if footage {
        clip.grade
            .as_ref()
            .filter(|g| g.is_graded())
            .map(|g| GradePlan {
                lut: if g.has_cube_look() {
                    g.look.as_ref().map(|path| LutRef {
                        path: path.clone(),
                        intensity: g.look_intensity,
                        is_log: g.look_is_log == Some(true),
                    })
                } else {
                    None
                },
                keeps_log: g.keeps_log(),
                grade: g.clone(),
            })
    } else {
        None
    };
    let effects_allowed = matches!(
        clip.kind,
        ClipKind::Video | ClipKind::Image | ClipKind::Solid
    );
    let mask = if effects_allowed {
        clip.mask.as_ref().filter(|m| m.on).cloned()
    } else {
        None
    };
    let drop_shadow = if effects_allowed {
        mask.as_ref()
            .and_then(ClipMask::drop_shadow)
            .or_else(|| clip.drop_shadow.as_ref().filter(|s| s.on).cloned())
    } else {
        None
    };
    let effects = LayerEffects {
        mask: mask.clone(),
        green_screen: if effects_allowed {
            clip.green_screen.as_ref().filter(|k| k.on).cloned()
        } else {
            None
        },
        grain: if effects_allowed {
            clip.grain
                .as_ref()
                .filter(|g| g.on && g.amount > 0.0)
                .cloned()
        } else {
            None
        },
        blend: if effects_allowed {
            clip.blend
                .as_ref()
                .filter(|b| b.on && !b.is_neutral())
                .cloned()
        } else {
            None
        },
        drop_shadow,
        hue_saturation: if footage {
            clip.hue_saturation.as_ref().filter(|h| h.on).cloned()
        } else {
            None
        },
        levels: if footage {
            clip.levels.as_ref().filter(|l| l.on).cloned()
        } else {
            None
        },
    };
    let text = if clip.kind == ClipKind::Text {
        let style = clip.text.clone();
        // Titles are sized against the sequence canvas's height (original
        // `TextRenderer.image(style, renderSize: canvas)`), not the cropped
        // output's height.
        let k = f64::from(output.canvas_height) / 1080.0;
        Some(TextDraw {
            font_px: style.size * k,
            outline_px: if style.shows_outline() {
                style.outline.as_ref().map(|o| o.width).unwrap_or(0.0) * k
            } else {
                0.0
            },
            shadow_blur_px: if style.shows_shadow() {
                style.shadow.as_ref().map(|s| s.blur).unwrap_or(0.0) * k
            } else {
                0.0
            },
            shadow_distance_px: if style.shows_shadow() {
                style.shadow.as_ref().map(|s| s.distance).unwrap_or(0.0) * k
            } else {
                0.0
            },
            style,
        })
    } else {
        None
    };
    Some(RenderLayerPlan {
        clip_id: clip.id,
        track_id: clip.track_id,
        z,
        kind: clip.kind,
        clip_start: clip.start,
        clip_end: clip.end(),
        start: clip.start - plan.lead_in,
        end: clip.end() + plan.tail_out,
        source,
        clock,
        reversed: clip.plays_backwards(),
        freeze: clip.is_freeze(),
        transition_in: clip.transition_in.as_ref().map(|t| t.kind),
        transition: RenderTransition {
            lead_in: plan.lead_in,
            tail_out: plan.tail_out,
            reveal: plan.reveal,
            conceal: plan.conceal,
        },
        fade_in: clip.fade_in,
        fade_out: clip.fade_out,
        fade_in_curve: clip.in_curve(),
        fade_out_curve: clip.out_curve(),
        transform: clip
            .transform
            .as_ref()
            .filter(|t| !t.is_identity())
            .cloned(),
        grade,
        effects,
        text,
    })
}

fn compile_audio(project: &Project, settings: &ExportSettings) -> AudioPlan {
    let mut tracks = Vec::with_capacity(project.audio_tracks.len());
    let mut duck_specs: BTreeMap<TrackId, DuckSpec> = BTreeMap::new();
    for (index, track) in project.audio_tracks.iter().enumerate() {
        let audible = project.is_audible(track);
        // Ducking only applies to an audible track under an audible audio
        // track's sound (original `CompositionBuilder` checks
        // `project.isAudible(v)` on the audio tracks).
        let duck = if audible {
            track.duck_under.and_then(|voice| {
                project
                    .audio_tracks
                    .iter()
                    .find(|v| v.id == voice && project.is_audible(v))
                    .map(|_| DuckSpec {
                        under_track: voice,
                        amount_db: track.duck_db,
                        attack: DuckSpec::ATTACK,
                        release: DuckSpec::RELEASE,
                    })
            })
        } else {
            None
        };
        if let Some(spec) = &duck {
            duck_specs.insert(track.id, spec.clone());
        }
        tracks.push(audio_track_plan(track, index, audible, duck));
    }
    let has_transitions = project.clips.iter().any(|c| c.transition_in.is_some());
    let mut clips = Vec::new();
    for track in &project.audio_tracks {
        let track_plan = tracks
            .iter()
            .find(|t| t.track_id == track.id)
            .expect("one plan per track");
        let mut on_track: Vec<&Clip> = project
            .clips
            .iter()
            .filter(|c| c.track_id == track.id && c.kind == ClipKind::Audio)
            .collect();
        on_track.sort_by(|a, b| a.start.total_cmp(&b.start));
        for clip in on_track {
            let asset = clip.asset_id.and_then(|id| project.asset(id));
            let crossfade = if has_transitions {
                project.audio_crossfade(clip)
            } else {
                AudioCrossfade::default()
            };
            let source_end = if clip.plays_source() {
                clip.source_start + clip.source_length()
            } else {
                clip.source_start
            };
            clips.push(AudioClipPlan {
                clip_id: clip.id,
                track_id: clip.track_id,
                asset_id: clip.asset_id,
                path: asset.map(|a| a.url().to_owned()),
                file_length: asset.map(|a| a.duration),
                start: clip.start,
                duration: clip.duration,
                source_start: clip.source_start,
                source_end,
                speed: clip.speed,
                ramp: clip.ramp.clone(),
                speed_range: clip.speed_range(),
                reversed: clip.plays_backwards(),
                freeze: clip.is_freeze(),
                gain_db: clip.gain_db,
                track_gain_db: track_plan.gain_db,
                audible: track_plan.audible,
                fade_in: clip.fade_in,
                fade_out: clip.fade_out,
                fade_in_curve: clip.in_curve(),
                fade_out_curve: clip.out_curve(),
                eq: clip.eq.as_ref().filter(|e| e.active()).cloned(),
                voice_isolation: clip.voice_isolation.clone(),
                crossfade,
                duck: duck_specs.get(&track.id).cloned(),
            });
        }
    }
    AudioPlan {
        tracks,
        clips,
        loudness: LoudnessPlan {
            target_lufs: settings.loudness,
            true_peak_db: settings.ceiling_db(),
        },
    }
}

fn audio_track_plan(
    track: &Track,
    index: usize,
    audible: bool,
    duck: Option<DuckSpec>,
) -> AudioTrackPlan {
    AudioTrackPlan {
        track_id: track.id,
        index,
        name: track.name.clone(),
        gain_db: track.gain_db,
        muted: track.muted,
        solo: track.solo,
        locked: track.locked,
        audible,
        duck,
    }
}

/// Builds a render plan with default export settings (the sequence's own
/// size, no loudness target).
pub fn render_plan(project: &Project) -> RenderPlan {
    RenderPlan::compile(project, &ExportSettings::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::{EqualizerPreset, FadeCurve, ZoomMode};
    use crate::export::ExportShape;
    use crate::model::MediaKind;
    use crate::text::Rgba;
    use crate::transition::Transition;

    fn asset(id: AssetId, kind: MediaKind, duration: f64) -> MediaAsset {
        MediaAsset {
            id,
            path: format!("/media/{}.mov", id),
            relative_path: None,
            playable_path: None,
            name: "media".into(),
            kind,
            duration,
            width: 1920,
            height: 1080,
            fps: 30.0,
            has_audio: kind != MediaKind::Image,
            bookmark: None,
            other: BTreeMap::new(),
        }
    }

    fn base_clip(
        track: TrackId,
        kind: ClipKind,
        asset: Option<AssetId>,
        start: f64,
        duration: f64,
    ) -> Clip {
        Clip {
            id: uuid::Uuid::new_v4(),
            track_id: track,
            kind,
            asset_id: asset,
            start,
            duration,
            ..Clip::default()
        }
    }

    fn project_with_video() -> (Project, TrackId, TrackId) {
        let p = Project::new(1920, 1080, 30.0);
        let v1 = p.video_tracks[0].id;
        let a1 = p.audio_tracks[0].id;
        (p, v1, a1)
    }

    #[test]
    fn speed_ramp_mapping_reaches_the_render_layer() {
        let (mut p, v1, _) = project_with_video();
        let id = AssetId::new_v4();
        p.assets.push(asset(id, MediaKind::Video, 20.0));
        let mut clip = base_clip(v1, ClipKind::Video, Some(id), 10.0, 8.0);
        clip.source_start = 1.0;
        clip.speed = 1.0;
        clip.ramp = Some(SpeedRamp {
            in_from: 1.0,
            in_to: 3.0,
            out_from: 7.0,
            out_to: 9.0,
            start_speed: 4.0,
            end_speed: 0.5,
            other: BTreeMap::new(),
        });
        let cid = clip.id;
        p.clips.push(clip);
        let plan = render_plan(&p);
        let layer = plan
            .layers
            .iter()
            .find(|l| l.clip_id == cid)
            .expect("layer");
        let clock = layer.clock.as_ref().expect("clock");
        assert!(clock.ramp.is_some());
        let frame = plan.frame_at(11.0);
        assert_eq!(frame.layers.len(), 1);
        let expected_src = clock.source_at(11.0);
        assert!((frame.layers[0].source_time.expect("source") - expected_src).abs() < 1e-12);
        assert!(!frame.layers[0].freeze);
        assert_eq!(layer.speed_range(), (0.5, 4.0));
        // Before and after the layer there is nothing.
        assert!(plan.frame_at(9.9).layers.is_empty());
        assert!(plan.frame_at(18.0).layers.is_empty());
    }

    #[test]
    fn freeze_frame_holds_its_source_time() {
        let (mut p, v1, _) = project_with_video();
        let id = AssetId::new_v4();
        p.assets.push(asset(id, MediaKind::Video, 10.0));
        let mut clip = base_clip(v1, ClipKind::Video, Some(id), 0.0, 2.0);
        clip.freeze = Some(true);
        clip.source_start = 4.0;
        let cid = clip.id;
        p.clips.push(clip);
        let plan = render_plan(&p);
        let layer = plan
            .layers
            .iter()
            .find(|l| l.clip_id == cid)
            .expect("layer");
        assert!(layer.freeze);
        let a = plan.frame_at(0.5);
        let b = plan.frame_at(1.5);
        assert_eq!(a.layers.len(), 1);
        assert_eq!(b.layers.len(), 1);
        assert_eq!(a.layers[0].source_time, Some(4.0));
        assert_eq!(b.layers[0].source_time, Some(4.0));
        assert_eq!(a.layers[0].file_time, Some(4.0));
    }

    #[test]
    fn reversed_layer_maps_file_time_from_the_end() {
        let (mut p, v1, _) = project_with_video();
        let id = AssetId::new_v4();
        p.assets.push(asset(id, MediaKind::Video, 10.0));
        let mut clip = base_clip(v1, ClipKind::Video, Some(id), 0.0, 4.0);
        clip.source_start = 2.0;
        clip.reversed = Some(true);
        p.clips.push(clip);
        let plan = render_plan(&p);
        let frame = plan.frame_at(1.0);
        assert_eq!(frame.layers[0].source_time, Some(3.0));
        assert_eq!(frame.layers[0].file_time, Some(7.0));
    }

    #[test]
    fn transition_boundaries_show_both_layers_with_factors() {
        let (mut p, v1, _) = project_with_video();
        let id = AssetId::new_v4();
        p.assets.push(asset(id, MediaKind::Video, 5.0));
        let mut a = base_clip(v1, ClipKind::Video, Some(id), 0.0, 4.0);
        a.source_start = 1.0;
        let mut b = base_clip(v1, ClipKind::Video, Some(id), 4.0, 4.0);
        b.source_start = 1.0;
        b.transition_in = Some(Transition {
            kind: TransitionKind::Dissolve,
            duration: 1.0,
            other: BTreeMap::new(),
        });
        let (aid, bid) = (a.id, b.id);
        p.clips.push(a);
        p.clips.push(b);
        let plan = render_plan(&p);
        // a reaches the end of its file (tail room 0); b has 1 s of head room,
        // so the dissolve uses b's unused media before its in point.
        let la = plan.layers.iter().find(|l| l.clip_id == aid).expect("a");
        let lb = plan.layers.iter().find(|l| l.clip_id == bid).expect("b");
        assert!((la.end - 4.0).abs() < 1e-9);
        assert_eq!(
            lb.transition.reveal.map(|e| e.kind),
            Some(TransitionKind::Dissolve)
        );
        let reveal = lb.transition.reveal.expect("reveal");
        assert!((reveal.start - 3.0).abs() < 1e-9);
        assert!((reveal.end - 4.0).abs() < 1e-9);
        assert!((lb.transition.lead_in - 1.0).abs() < 1e-9);
        assert!((lb.start - 3.0).abs() < 1e-9);
        // At the start of the lead-in b already shows the first frame before
        // its in point; at the middle of the dissolve both are drawn, b half
        // revealed.
        let lead_start = plan.frame_at(3.0);
        let b0 = lead_start
            .layers
            .iter()
            .find(|l| l.clip_id == bid)
            .expect("b at 3.0");
        assert!((b0.source_time.expect("source") - 0.0).abs() < 1e-9);
        let mid = plan.frame_at(3.5);
        assert_eq!(mid.layers.len(), 2, "both clips drawn during the dissolve");
        let fb = mid.layers.iter().find(|l| l.clip_id == bid).expect("b");
        let (kind, progress) = fb.reveal.expect("reveal");
        assert_eq!(kind, TransitionKind::Dissolve);
        assert!((progress - 0.5).abs() < 1e-9);
        assert!((fb.opacity - 0.5).abs() < 1e-9);
        assert!((fb.source_time.expect("source") - 0.5).abs() < 1e-9);
        // After the cut only b is drawn, fully.
        let after = plan.frame_at(4.5);
        assert_eq!(after.layers.len(), 1);
        assert!((after.layers[0].opacity - 1.0).abs() < 1e-9);
    }

    #[test]
    fn wipe_and_dip_to_black_factors() {
        let (mut p, v1, _) = project_with_video();
        let id = AssetId::new_v4();
        p.assets.push(asset(id, MediaKind::Video, 12.0));
        let a = base_clip(v1, ClipKind::Video, Some(id), 0.0, 4.0);
        let mut b = base_clip(v1, ClipKind::Video, Some(id), 4.0, 4.0);
        b.transition_in = Some(Transition {
            kind: TransitionKind::DipToBlack,
            duration: 1.0,
            other: BTreeMap::new(),
        });
        let (aid, bid) = (a.id, b.id);
        p.clips.push(a);
        p.clips.push(b);
        let plan = render_plan(&p);
        let lb = plan.layers.iter().find(|l| l.clip_id == bid).expect("b");
        assert!((lb.start - 4.0).abs() < 1e-9, "a dip needs no lead-in");
        let reveal = lb.transition.reveal.expect("reveal");
        assert!((reveal.start - 4.0).abs() < 1e-9);
        assert!((reveal.end - 4.5).abs() < 1e-9);
        let la = plan.layers.iter().find(|l| l.clip_id == aid).expect("a");
        let conceal = la.transition.conceal.expect("conceal");
        assert!((conceal.start - 3.5).abs() < 1e-9);
        assert!((conceal.end - 4.0).abs() < 1e-9);
        let before_cut = plan.frame_at(3.8);
        let fa = before_cut
            .layers
            .iter()
            .find(|l| l.clip_id == aid)
            .expect("a");
        let (_, cp) = fa.conceal.expect("conceal");
        assert!((cp - 0.6).abs() < 1e-9);
        assert!((fa.opacity - 0.4).abs() < 1e-9);
        let at_cut = plan.frame_at(4.2);
        let fb = at_cut.layers.iter().find(|l| l.clip_id == bid).expect("b");
        let (_, p0) = fb.reveal.expect("reveal");
        assert!((p0 - 0.4).abs() < 1e-9);
        assert!((fb.opacity - p0).abs() < 1e-9);

        // A wipe: opacity stays 1, wipe amount rises smoothly.
        let mut p2 = p.clone();
        p2.clips[1].transition_in.as_mut().expect("transition").kind = TransitionKind::Wipe;
        let plan2 = render_plan(&p2);
        let wiped = plan2.frame_at(4.5);
        let fb = wiped.layers.iter().find(|l| l.clip_id == bid).expect("b");
        let w = fb.wipe.expect("wipe");
        assert!((w - 0.5).abs() < 1e-9, "smoothstep at p=0.5");
        assert!((fb.opacity - 1.0).abs() < 1e-9);
        assert_eq!(fb.reveal.map(|(k, _)| k), Some(TransitionKind::Wipe));
    }

    #[test]
    fn overlay_stack_order_opacity_and_transform() {
        let (mut p, v1, _) = project_with_video();
        let v2 = p.video_tracks[1].id;
        let id = AssetId::new_v4();
        p.assets.push(asset(id, MediaKind::Video, 10.0));
        let mut bottom = base_clip(v1, ClipKind::Video, Some(id), 0.0, 4.0);
        bottom.fade_in = 1.0;
        let mut top = base_clip(v2, ClipKind::Video, Some(id), 0.0, 4.0);
        top.blend = Some(ClipBlend {
            on: true,
            mode: crate::effects::BlendMode::Screen,
            opacity: 50.0,
            other: BTreeMap::new(),
        });
        let mut transform = ClipTransform {
            scale: 2.0,
            ..Default::default()
        };
        transform.zoom = Some(crate::effects::ZoomMove::starter(ZoomMode::ZoomIn, 4.0));
        top.transform = Some(transform);
        let (bid, tid) = (bottom.id, top.id);
        p.clips.push(bottom);
        p.clips.push(top);
        let plan = render_plan(&p);
        let frame = plan.frame_at(1.0);
        assert_eq!(frame.layers.len(), 2);
        assert_eq!(frame.layers[0].clip_id, bid, "V1 below V2");
        assert_eq!(frame.layers[1].clip_id, tid);
        // V1 fades in over 1 s: fully in at 1.0.
        assert!((frame.layers[0].fade_opacity - 1.0).abs() < 1e-9);
        // V2's blend opacity is 50%.
        assert!((frame.layers[1].opacity - 0.5).abs() < 1e-9);
        // Transform resolves its zoom: at 1 s it is all the way in (scale 2),
        // halfway in at 0.5 s (scale 1.5).
        let tf = frame.layers[1].transform.as_ref().expect("transform");
        assert!((tf.scale - 2.0).abs() < 1e-9, "{}", tf.scale);
        let half = plan.frame_at(0.5);
        let tf_half = half.layers[1].transform.as_ref().expect("transform at 0.5");
        assert!((tf_half.scale - 1.5).abs() < 1e-9, "{}", tf_half.scale);
        // Hidden track drops its layers.
        let mut p2 = p.clone();
        p2.video_tracks[1].hidden = true;
        let plan2 = render_plan(&p2);
        assert_eq!(plan2.frame_at(1.0).layers.len(), 1);
    }

    #[test]
    fn text_layer_carries_style_and_scaled_metrics() {
        let (mut p, v1, _) = project_with_video();
        let mut title = base_clip(v1, ClipKind::Text, None, 1.0, 3.0);
        title.text = TextStyle {
            string: "Hello".into(),
            size: 100.0,
            color: Rgba::WHITE,
            ..Default::default()
        };
        title.text.outline = Some(crate::text::TextOutline {
            width: 6.0,
            ..Default::default()
        });
        title.text.shadow = Some(TextShadow {
            blur: 12.0,
            distance: 4.0,
            ..Default::default()
        });
        let cid = title.id;
        p.clips.push(title);
        let settings = ExportSettings {
            height: Some(540),
            ..Default::default()
        };
        let plan = RenderPlan::compile(&p, &settings);
        let layer = plan
            .layers
            .iter()
            .find(|l| l.clip_id == cid)
            .expect("text layer");
        let text = layer.text.as_ref().expect("text draw");
        assert_eq!(text.style.string, "Hello");
        assert!(
            (text.font_px - 50.0).abs() < 1e-9,
            "size scales with output height"
        );
        assert!((text.outline_px - 3.0).abs() < 1e-9);
        assert!((text.shadow_blur_px - 6.0).abs() < 1e-9);
        assert!((text.shadow_distance_px - 2.0).abs() < 1e-9);
        assert_eq!(layer.source, LayerSource::Text);
        let frame = plan.frame_at(2.0);
        assert_eq!(
            frame.layers[0].text.as_ref().expect("text").style.string,
            "Hello"
        );
        assert_eq!(plan.output.height, 540);
        assert_eq!(
            plan.output.canvas_height, 540,
            "uncropped: canvas is the output"
        );
        assert!((frame.layers[0].text.as_ref().expect("text").font_px - 50.0).abs() < 1e-9);
    }

    #[test]
    fn cropped_output_scales_text_by_the_sequence_canvas_not_the_output() {
        // A portrait sequence (1080x1920) in a landscape 1920x1080 output:
        // the sequence canvas is 1920 x 3413 and titles scale against 3413.
        let mut p = Project::new(1080, 1920, 30.0);
        let v1 = p.video_tracks[0].id;
        let mut title = base_clip(v1, ClipKind::Text, None, 0.0, 2.0);
        title.text.size = 100.0;
        let cid = title.id;
        p.clips.push(title);
        let settings = ExportSettings {
            custom_size: Some((1920, 1080)),
            ..Default::default()
        };
        let plan = RenderPlan::compile(&p, &settings);
        assert_eq!((plan.output.width, plan.output.height), (1920, 1080));
        assert!(plan.output.crops);
        assert_eq!(plan.output.canvas_width, 1920);
        assert_eq!(plan.output.canvas_height, 3413, "round(1920 / (1080/1920))");
        let text = plan
            .layers
            .iter()
            .find(|l| l.clip_id == cid)
            .and_then(|l| l.text.as_ref())
            .expect("text draw");
        let expected = 100.0 * 3413.0 / 1080.0;
        assert!(
            (text.font_px - expected).abs() < 1e-9,
            "font_px {} != canvas-scaled {expected}",
            text.font_px
        );
        assert!(
            (text.font_px - 100.0).abs() > 1.0,
            "not scaled by the 1080 output height"
        );
    }

    #[test]
    fn grade_and_lut_reference_travel_to_the_frame() {
        let (mut p, v1, _) = project_with_video();
        let id = AssetId::new_v4();
        p.assets.push(asset(id, MediaKind::Video, 10.0));
        let mut clip = base_clip(v1, ClipKind::Video, Some(id), 0.0, 4.0);
        clip.grade = Some(ColorGrade {
            look: Some("/luts/film.cube".into()),
            look_intensity: 0.8,
            look_is_log: Some(true),
            exposure: 0.5,
            ..Default::default()
        });
        clip.hue_saturation = Some(HueSaturation::default());
        clip.levels = Some(LevelsAdjust {
            black: 5.0,
            ..Default::default()
        });
        clip.mask = Some(ClipMask::default());
        clip.blend = Some(ClipBlend {
            on: true,
            mode: crate::effects::BlendMode::Multiply,
            opacity: 80.0,
            other: BTreeMap::new(),
        });
        let cid = clip.id;
        p.clips.push(clip);
        let plan = render_plan(&p);
        let frame = plan.frame_at(1.0);
        let layer = frame
            .layers
            .iter()
            .find(|l| l.clip_id == cid)
            .expect("layer");
        let grade = layer.grade.as_ref().expect("grade");
        assert_eq!(grade.grade.exposure, 0.5);
        let lut = grade.lut.as_ref().expect("lut reference");
        assert_eq!(lut.path, "/luts/film.cube");
        assert_eq!(lut.intensity, 0.8);
        assert!(lut.is_log);
        assert!(grade.keeps_log);
        assert!(layer.effects.mask.is_some());
        assert!(layer.effects.hue_saturation.is_some());
        assert_eq!(layer.effects.levels.as_ref().expect("levels").black, 5.0);
        assert_eq!(
            layer.effects.blend.as_ref().expect("blend").mode,
            crate::effects::BlendMode::Multiply
        );
        // A built-in look has no LUT reference.
        let mut p2 = p.clone();
        p2.clips[0].grade.as_mut().expect("grade").look = Some("Mono".into());
        let plan2 = render_plan(&p2);
        let g2 = plan2.frame_at(1.0).layers[0].grade.clone().expect("grade");
        assert!(g2.lut.is_none());
        // Neutral or switched-off grades, and non-footage clips, carry no
        // grade plan at all (original GradeBaker.cube returns nil).
        let mut p3 = p.clone();
        p3.clips[0].grade = Some(crate::ColorGrade::default());
        assert!(render_plan(&p3).frame_at(1.0).layers[0].grade.is_none());
        let mut p4 = p.clone();
        let g = p4.clips[0].grade.as_mut().expect("grade");
        g.off = true;
        assert!(render_plan(&p4).frame_at(1.0).layers[0].grade.is_none());
        let mut p5 = p.clone();
        p5.clips.push({
            let mut solid = base_clip(v1, ClipKind::Solid, None, 0.0, 2.0);
            solid.grade = Some(ColorGrade {
                exposure: 1.0,
                ..Default::default()
            });
            solid
        });
        let solid_plan = render_plan(&p5);
        let solid_layer = solid_plan
            .layers
            .iter()
            .find(|l| l.kind == ClipKind::Solid)
            .expect("solid layer");
        assert!(solid_layer.grade.is_none(), "solids are not graded");
    }

    #[test]
    fn audio_plan_carries_gain_fades_eq_duck_and_loudness() {
        let (mut p, _, a1) = project_with_video();
        let a2 = p.audio_tracks[1].id;
        let id = AssetId::new_v4();
        p.assets.push(asset(id, MediaKind::Audio, 10.0));
        p.audio_tracks[0].gain_db = -3.0;
        p.audio_tracks[1].duck_under = Some(a1);
        p.audio_tracks[1].duck_db = -15.0;
        let mut voice = base_clip(a1, ClipKind::Audio, Some(id), 1.0, 4.0);
        voice.fade_in = 0.5;
        voice.fade_in_curve = Some(FadeCurve::EaseIn);
        voice.gain_db = 2.0;
        voice.eq = Some(Equalizer::new(-2.0, 1.5, 2.5, true));
        let mut music = base_clip(a2, ClipKind::Audio, Some(id), 0.0, 8.0);
        music.speed = 2.0;
        let (vid, mid) = (voice.id, music.id);
        p.clips.push(voice);
        p.clips.push(music);
        let settings = ExportSettings {
            loudness: Some(-14.0),
            format: crate::export::ExportFormat::Wav,
            shape: ExportShape::Vertical,
            ..Default::default()
        };
        let plan = RenderPlan::compile(&p, &settings);
        assert_eq!(plan.audio.tracks.len(), 2);
        assert_eq!(plan.audio.tracks[0].index, 0);
        assert_eq!(plan.audio.tracks[0].gain_db, -3.0);
        let v = plan
            .audio
            .clips
            .iter()
            .find(|c| c.clip_id == vid)
            .expect("voice");
        assert_eq!(v.source_start, 0.0);
        assert_eq!(v.source_end, 4.0);
        assert_eq!(v.gain_db, 2.0);
        assert_eq!(v.track_gain_db, -3.0);
        assert_eq!(v.fade_in, 0.5);
        assert_eq!(v.fade_in_curve, FadeCurve::EaseIn);
        assert_eq!(
            v.eq.as_ref().expect("eq").preset(),
            Some(EqualizerPreset::ClearerVoice)
        );
        assert!(v.duck.is_none());
        let m = plan
            .audio
            .clips
            .iter()
            .find(|c| c.clip_id == mid)
            .expect("music");
        assert_eq!(m.source_end, 16.0, "2x speed covers 16 s of source");
        assert_eq!(m.speed_range, (2.0, 2.0));
        let duck = m.duck.as_ref().expect("duck");
        assert_eq!(duck.under_track, a1);
        assert_eq!(duck.amount_db, -15.0);
        let low = 10f64.powf(-15.0 / 20.0);
        assert!((duck.gain_at(2.0, &[(1.0, 4.0)]) - low).abs() < 1e-9);
        assert!((duck.gain_at(0.0, &[(1.0, 4.0)]) - 1.0).abs() < 1e-9);
        assert_eq!(plan.audio.loudness.target_lufs, Some(-14.0));
        assert!(
            (plan.audio.loudness.true_peak_db - (-1.1)).abs() < 1e-9,
            "WAV's own ceiling is -1.1 dBTP: {}",
            plan.audio.loudness.true_peak_db
        );
        assert_eq!(m.file_length, Some(10.0));
        // Voice at 0.25 s into a 0.5 s cubic fade: gain = base * 0.125.
        let g = v.gain_at(1.25);
        let base = 10f64.powf((2.0 - 3.0) / 20.0);
        assert!((g - base * 0.125).abs() < 1e-9, "{g}");
        assert_eq!(plan.output.width, 1080, "vertical output geometry");
        assert_eq!(plan.output.height, 1920);
        assert!(plan.output.crops);
    }

    #[test]
    fn inaudible_or_silent_voice_track_does_not_duck() {
        let (mut p, _, a1) = project_with_video();
        let a2 = p.audio_tracks[1].id;
        let id = AssetId::new_v4();
        p.assets.push(asset(id, MediaKind::Audio, 10.0));
        p.audio_tracks[1].duck_under = Some(a1);
        p.audio_tracks[1].duck_db = -15.0;
        p.clips
            .push(base_clip(a2, ClipKind::Audio, Some(id), 0.0, 4.0));
        // The voice track is muted: no ducking.
        p.audio_tracks[0].muted = true;
        let plan = render_plan(&p);
        let m = &plan.audio.clips[0];
        assert_eq!(m.track_id, a2);
        assert!(m.duck.is_none());
        assert!(plan.audio.tracks[0].duck.is_none());
        // A video track's id as the "voice" never ducks either.
        let mut p2 = p.clone();
        p2.audio_tracks[0].muted = false;
        let v1 = p2.video_tracks[0].id;
        p2.audio_tracks[1].duck_under = Some(v1);
        let plan2 = render_plan(&p2);
        assert!(plan2.audio.clips[0].duck.is_none());
        // With the voice audible again, ducking returns.
        p2.audio_tracks[1].duck_under = Some(a1);
        let plan3 = render_plan(&p2);
        assert!(plan3.audio.clips[0].duck.is_some());
    }

    #[test]
    fn reversed_audio_and_crossfade_playback_window() {
        let mut p = Project::new(1920, 1080, 30.0);
        let v1 = p.video_tracks[0].id;
        let a1 = p.audio_tracks[0].id;
        let id = AssetId::new_v4();
        p.assets.push(asset(id, MediaKind::Video, 12.0));
        let mut a = base_clip(v1, ClipKind::Video, Some(id), 0.0, 4.0);
        let mut b = base_clip(v1, ClipKind::Video, Some(id), 4.0, 4.0);
        b.transition_in = Some(Transition {
            kind: TransitionKind::Dissolve,
            duration: 1.0,
            other: BTreeMap::new(),
        });
        let link_a = uuid::Uuid::new_v4();
        let link_b = uuid::Uuid::new_v4();
        a.link_id = Some(link_a);
        b.link_id = Some(link_b);
        let mut a_audio = base_clip(a1, ClipKind::Audio, Some(id), 0.0, 4.0);
        a_audio.link_id = Some(link_a);
        let mut b_audio = base_clip(a1, ClipKind::Audio, Some(id), 4.0, 4.0);
        b_audio.link_id = Some(link_b);
        let aid = a_audio.id;
        p.clips.extend([a, b, a_audio, b_audio]);
        let plan = render_plan(&p);
        let ap = plan
            .audio
            .clips
            .iter()
            .find(|c| c.clip_id == aid)
            .expect("audio plan");
        assert_eq!(ap.file_length, Some(12.0));
        // a has tail room; the dissolve starts at the cut and adds a 1 s
        // tail-out to a's sound.
        assert!((ap.crossfade.tail_out - 1.0).abs() < 1e-9);
        let (play_start, play_end, src_start, src_end) = ap.playback_window();
        assert!((play_start - 0.0).abs() < 1e-9);
        assert!((play_end - 5.0).abs() < 1e-9, "clip end + tail out");
        assert!((src_start - 0.0).abs() < 1e-9);
        assert!((src_end - 5.0).abs() < 1e-9);
        assert!(ap.gain_at(4.5) < 1.0, "crossfade fading a's tail");

        // A reversed audio clip plans from the file's end: file_length is
        // present and reversed is flagged.
        let mut r = Project::new(1920, 1080, 30.0);
        let a1 = r.audio_tracks[0].id;
        let id2 = AssetId::new_v4();
        r.assets.push(asset(id2, MediaKind::Audio, 10.0));
        let mut rev = base_clip(a1, ClipKind::Audio, Some(id2), 0.0, 2.0);
        rev.source_start = 1.0;
        rev.reversed = Some(true);
        let rid = rev.id;
        r.clips.push(rev);
        let plan2 = render_plan(&r);
        let rp = plan2
            .audio
            .clips
            .iter()
            .find(|c| c.clip_id == rid)
            .expect("rev");
        assert!(rp.reversed);
        assert_eq!(rp.file_length, Some(10.0));
        assert_eq!(rp.source_at(0.0), 1.0);
        assert_eq!(rp.source_at(1.0), 2.0);
        assert_eq!(
            rp.path.as_deref(),
            Some(asset(id2, MediaKind::Audio, 10.0).path.as_str())
        );
    }

    #[test]
    fn sequence_settings_and_crop_geometry() {
        let (mut p, v1, _) = project_with_video();
        let id = AssetId::new_v4();
        p.assets.push(asset(id, MediaKind::Video, 10.0));
        p.clips
            .push(base_clip(v1, ClipKind::Video, Some(id), 0.0, 2.0));
        let settings = ExportSettings {
            custom_size: Some((1080, 1080)),
            reframe: (0.5, 0.5),
            ..Default::default()
        };
        let plan = RenderPlan::compile(&p, &settings);
        assert_eq!((plan.output.width, plan.output.height), (1080, 1080));
        assert!(plan.output.crops);
        assert!((plan.output.crop.width - 0.5625).abs() < 1e-9);
        assert!((plan.output.crop.height - 1.0).abs() < 1e-9);
        assert_eq!(plan.frame_count, 60);
        assert_eq!(plan.frame_index(15).frame, 15);
        assert_eq!(plan.frame_index(15).time, 0.5);
    }
}

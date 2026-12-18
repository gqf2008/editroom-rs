//! The compositor's input structures: a [`RenderSpec`] is the whole timeline
//! picture plan (output shape, layers bottom-to-top, transitions), each
//! [`RenderLayer`] carries its timing, source, grade, transform, blend and
//! fades. The original model fields are `editroom-project`'s; this crate
//! defines its own types so the compositor stays stable while the project
//! model grows, and [`crate::project::render_spec_from_project`] adapts the
//! current `Project` (including the unmodelled pass-through fields).

use std::path::PathBuf;

use crate::blend::BlendMode;
use crate::color::GradeParams;
use crate::frame::Rgba;
use crate::reframe::FitMode;
use crate::source::SpeedRamp;
use crate::text::TextSpec;
use crate::transition::TransitionSpec;

/// How one visual layer gets its picture.
#[derive(Clone, Debug, PartialEq)]
pub enum LayerSource {
    /// A video or image file on disk (image files decode through FFmpeg too).
    Media {
        /// Path to the media file.
        path: String,
    },
    /// A solid colour fill of the whole canvas.
    Solid {
        /// The fill colour (alpha allowed).
        color: Rgba,
    },
    /// Rasterised text.
    Text(TextSpec),
}

impl LayerSource {
    pub fn is_media(&self) -> bool {
        matches!(self, LayerSource::Media { .. })
    }
}

/// Position, scale, rotation and opacity of a layer on the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransformSpec {
    /// Horizontal offset of the layer's centre from the canvas centre, as a
    /// fraction of canvas width (positive right).
    pub x: f32,
    /// Vertical offset, as a fraction of canvas height (positive down).
    pub y: f32,
    /// Scale around the canvas centre; 1 is fitted to the canvas.
    pub scale: f32,
    /// Rotation in degrees clockwise around the canvas centre.
    pub rotation: f32,
    /// Layer opacity 0...1 (multiplied with fades, transitions and colour alpha).
    pub opacity: f32,
}

impl Default for TransformSpec {
    fn default() -> Self {
        TransformSpec {
            x: 0.0,
            y: 0.0,
            scale: 1.0,
            rotation: 0.0,
            opacity: 1.0,
        }
    }
}

/// One layer of the composition, placed on the timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderLayer {
    /// Stable id used by transitions to name their outgoing/incoming layers.
    pub id: String,
    /// Index of the track the layer sits on (for grouping; z-order is the
    /// position in [`RenderSpec::layers`], bottom first).
    pub track: u32,
    /// Timeline start of the clip in seconds.
    pub start: f64,
    /// Timeline length of the clip in seconds.
    pub duration: f64,
    pub source: LayerSource,
    /// Footage position at `start`, in source seconds.
    pub source_start: f64,
    /// Nominal speed (1 = normal).
    pub speed: f64,
    /// Optional speed ramp across the footage (`SpeedRamp`).
    pub ramp: Option<SpeedRamp>,
    /// Freeze frame: shows `source_start` for the whole clip.
    pub freeze: bool,
    /// Plays the source backwards (needs `source_length`).
    pub reversed: bool,
    /// File length in source seconds; needed to mirror time when `reversed`.
    pub source_length: Option<f64>,
    /// Colour grade applied to the source before compositing (ignored for text).
    /// A `grade.look` naming a `.cube` file is loaded by the compositor.
    pub grade: GradeParams,
    /// Position, scale, rotation and opacity of the layer.
    pub transform: TransformSpec,
    pub blend: BlendMode,
    /// Per-layer framing override; `None` uses [`RenderSpec::fit`].
    pub fit: Option<FitMode>,
    /// Fade in/out measured from the clip's own bounds, seconds.
    pub fade_in: f64,
    pub fade_out: f64,
    pub fade_in_curve: crate::transition::FadeCurve,
    pub fade_out_curve: crate::transition::FadeCurve,
}

impl RenderLayer {
    /// Timeline end of the clip (`start + duration`).
    pub fn end(&self) -> f64 {
        self.start + self.duration
    }

    /// A minimal media layer at timeline 0 for the given duration.
    pub fn media(
        id: impl Into<String>,
        path: impl Into<String>,
        start: f64,
        duration: f64,
    ) -> RenderLayer {
        RenderLayer {
            id: id.into(),
            track: 0,
            start,
            duration,
            source: LayerSource::Media { path: path.into() },
            source_start: 0.0,
            speed: 1.0,
            ramp: None,
            freeze: false,
            reversed: false,
            source_length: None,
            grade: GradeParams::default(),
            transform: TransformSpec::default(),
            blend: BlendMode::Normal,
            fit: None,
            fade_in: 0.0,
            fade_out: 0.0,
            fade_in_curve: crate::transition::FadeCurve::Linear,
            fade_out_curve: crate::transition::FadeCurve::Linear,
        }
    }

    /// A solid colour layer at timeline 0 for the given duration.
    pub fn solid(id: impl Into<String>, color: Rgba, start: f64, duration: f64) -> RenderLayer {
        RenderLayer {
            source: LayerSource::Solid { color },
            ..RenderLayer::media(id, String::new(), start, duration)
        }
    }

    /// A text layer at timeline 0 for the given duration.
    pub fn text(id: impl Into<String>, spec: TextSpec, start: f64, duration: f64) -> RenderLayer {
        RenderLayer {
            source: LayerSource::Text(spec),
            ..RenderLayer::media(id, String::new(), start, duration)
        }
    }
}

/// A transition between two layers over a resolved timeline interval
/// (`start...end` seconds). Dissolve and wipe reveal `to` over `from`;
/// dip-to-black fades `from` out before `to.start` (the cut) and `to` in
/// after it, with black (the background) showing at the cut.
#[derive(Clone, Debug, PartialEq)]
pub struct TransitionInstance {
    /// Outgoing layer id.
    pub from: String,
    /// Incoming layer id.
    pub to: String,
    /// Transition start on the timeline.
    pub start: f64,
    /// Transition end on the timeline.
    pub end: f64,
    pub spec: TransitionSpec,
}

/// The whole composition plan.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderSpec {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    /// Canvas background (opaque black by default).
    pub background: Rgba,
    /// Default framing of media layers in the canvas.
    pub fit: FitMode,
    /// Layers bottom first.
    pub layers: Vec<RenderLayer>,
    /// Transitions on the timeline.
    pub transitions: Vec<TransitionInstance>,
    /// Total timeline duration; 0 means "use the furthest layer/transition end".
    pub duration: f64,
}

impl RenderSpec {
    /// An empty black project-shaped composition at the given size and fps.
    pub fn new(width: u32, height: u32, fps: f64) -> RenderSpec {
        RenderSpec {
            width,
            height,
            fps,
            background: Rgba::BLACK,
            fit: FitMode::Letterbox,
            layers: Vec::new(),
            transitions: Vec::new(),
            duration: 0.0,
        }
    }

    /// Total duration: the explicit `duration` when positive, otherwise the
    /// furthest end among layers and transitions.
    pub fn duration(&self) -> f64 {
        if self.duration > 0.0 {
            return self.duration;
        }
        let mut end = 0.0f64;
        for layer in &self.layers {
            end = end.max(layer.end());
        }
        for tr in &self.transitions {
            end = end.max(tr.end);
        }
        end
    }

    /// Number of frames at `fps` for the whole composition (at least 1).
    pub fn total_frames(&self) -> u64 {
        let fps = if self.fps > 0.0 { self.fps } else { 30.0 };
        ((self.duration() * fps).round() as u64).max(1)
    }

    /// Looks up a layer by id.
    pub fn layer(&self, id: &str) -> Option<&RenderLayer> {
        self.layers.iter().find(|layer| layer.id == id)
    }
}

/// Options for a composed export.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportOptions {
    /// Explicit ffmpeg path; `None` uses [`editroom_export::locate_ffmpeg`].
    pub ffmpeg: Option<PathBuf>,
    /// Explicit video encoder name (e.g. `h264_videotoolbox`); `None` picks
    /// the best available one (VideoToolbox → OpenH264 → libx264).
    pub encoder: Option<String>,
    /// Container extension: `mp4` or `mov`.
    pub container: Container,
}

impl Default for ExportOptions {
    fn default() -> Self {
        ExportOptions {
            ffmpeg: None,
            encoder: None,
            container: Container::Mp4,
        }
    }
}

/// Output container for a composed export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Container {
    #[default]
    Mp4,
    Mov,
}

impl Container {
    pub fn extension(self) -> &'static str {
        match self {
            Container::Mp4 => "mp4",
            Container::Mov => "mov",
        }
    }
}

/// Progress of one composed export step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExportProgress {
    /// Frames composed and written so far.
    pub frame: u64,
    /// Frames in the whole export.
    pub total_frames: u64,
    /// Output time of the last frame written, seconds.
    pub time: f64,
}

/// What an export produced.
#[derive(Clone, Debug)]
pub struct ExportReport {
    pub output: PathBuf,
    pub frames: u64,
    pub duration: f64,
    pub fps: f64,
    pub width: u32,
    pub height: u32,
    /// The encoder ffmpeg ran (e.g. `h264_videotoolbox`).
    pub encoder: String,
    /// Output file size in bytes.
    pub bytes: u64,
    /// Wall time of the whole export.
    pub elapsed_ms: f64,
}

//! The compositor's input structures: a [`RenderSpec`] is the whole timeline
//! picture plan (output shape, layers bottom-to-top, transitions), each
//! [`RenderLayer`] carries its timing, source, grade, transform, blend and
//! fades. The original model fields are `editroom-project`'s; this crate
//! defines its own types so the compositor stays stable while the project
//! model grows, and [`crate::project::render_spec_from_project`] adapts the
//! current `Project` (including the unmodelled pass-through fields).

use std::path::PathBuf;

use crate::blend::BlendMode;
use crate::captions::CaptionOverlay;
use crate::color::GradeParams;
use crate::error::{RenderError, Result};
use crate::frame::{MAX_DIMENSION, Rgba, checked_bgra_len};
use crate::reframe::FitMode;
use crate::source::SpeedRamp;
use crate::source_color::SourceColor;
use crate::text::TextSpec;
use crate::transition::TransitionSpec;

/// How one visual layer gets its picture.
// `TextSpec` is the public text style and boxing it would break the spec
// API; the enum is matched in place by the compositor, not stored in bulk.
#[allow(clippy::large_enum_variant)]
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

/// The effects a clip has added (the project's `mask`, `greenScreen`,
/// `dropShadow`, `hueSaturation`, `levels` and `grain`), drawn by the
/// compositor in the original's order (`Engine/ClipEffects.swift`,
/// `TimelineCompositor.swift:381–425`): green screen → mask → transform →
/// grain → grade → Hue/Saturation + Levels → drop shadow. Each is `None`
/// when the clip has none; the accessors also treat a switched-off effect
/// (`on == false`) as absent, as the original's `RenderLayer.init` does.
/// Titles have no effects; solids get neither Hue/Saturation nor Levels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipEffects {
    pub mask: Option<editroom_project::ClipMask>,
    pub green_screen: Option<editroom_project::ChromaKey>,
    pub grain: Option<editroom_project::FilmGrain>,
    pub hue_saturation: Option<editroom_project::HueSaturation>,
    pub levels: Option<editroom_project::LevelsAdjust>,
    pub drop_shadow: Option<editroom_project::TextShadow>,
}

impl ClipEffects {
    /// The mask, when it is on.
    pub fn active_mask(&self) -> Option<&editroom_project::ClipMask> {
        self.mask.as_ref().filter(|mask| mask.on)
    }

    /// The green screen, when it is on.
    pub fn active_green_screen(&self) -> Option<&editroom_project::ChromaKey> {
        self.green_screen.as_ref().filter(|key| key.on)
    }

    /// The film grain, when it is on with some amount.
    pub fn active_grain(&self) -> Option<&editroom_project::FilmGrain> {
        self.grain
            .as_ref()
            .filter(|grain| grain.on && grain.amount > 0.0)
    }

    /// The drop shadow, when it is on.
    pub fn active_drop_shadow(&self) -> Option<&editroom_project::TextShadow> {
        self.drop_shadow.as_ref().filter(|shadow| shadow.on)
    }

    /// Hue/Saturation and Levels, each when it is on and changes something.
    pub fn active_adjust(
        &self,
    ) -> (
        Option<&editroom_project::HueSaturation>,
        Option<&editroom_project::LevelsAdjust>,
    ) {
        (
            self.hue_saturation
                .as_ref()
                .filter(|hs| hs.on && !hs.is_neutral()),
            self.levels
                .as_ref()
                .filter(|levels| levels.on && !levels.is_neutral()),
        )
    }

    /// Whether any effect is switched on.
    pub fn is_empty(&self) -> bool {
        self.active_mask().is_none()
            && self.active_green_screen().is_none()
            && self.active_grain().is_none()
            && self.active_drop_shadow().is_none()
            && self.active_adjust() == (None, None)
    }

    /// Whether the effects need the clip's picture materialised on the
    /// canvas (the mask and key are cut in it before it is moved, grain and
    /// the shadow are drawn where it ends up); Hue/Saturation and Levels do
    /// not — they are a colour pass like the grade.
    pub fn needs_layer_image(&self) -> bool {
        self.active_mask().is_some()
            || self.active_green_screen().is_some()
            || self.active_grain().is_some()
            || self.active_drop_shadow().is_some()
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
    /// How the media file's picture is encoded (Rec.709 vs HLG / PQ HDR).
    /// `None` means "not specified and not probed yet" (treated as Standard
    /// by the compositor); `probe_source_colors` fills only `None` layers, so
    /// an explicit value (for example from `other.sourceColor`) wins over
    /// probing. HLG and PQ are converted to SDR Rec.709 before the grade;
    /// ignored for solids and text.
    pub source_color: Option<SourceColor>,
    /// Colour grade applied to the source before compositing (ignored for text).
    /// A `grade.look` naming a `.cube` file is loaded by the compositor.
    pub grade: GradeParams,
    /// Position, scale, rotation and opacity of the layer.
    pub transform: TransformSpec,
    /// The project's typed transform with zoom / X / Y animation
    /// (`ClipTransform::at(t - start)`), evaluated per frame; `None` uses
    /// `transform` unchanged. Text layers ignore transforms.
    pub animation: Option<editroom_project::ClipTransform>,
    pub blend: BlendMode,
    /// Added effects (mask, green screen, grain, Hue/Saturation, Levels,
    /// drop shadow); ignored for text layers.
    pub effects: ClipEffects,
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
            source_color: None,
            grade: GradeParams::default(),
            transform: TransformSpec::default(),
            animation: None,
            blend: BlendMode::Normal,
            effects: ClipEffects::default(),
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
    /// Output shape/crop for a reframed export or preview: the compositor
    /// lays every layer out on the aspect-preserving cover canvas (see
    /// [`crate::reframe::cover_canvas`]) and crops the output-sized window
    /// around the crop centre, the original `CompositionBuilder.build`
    /// reframe semantics. `None` composes directly at `width × height`.
    pub reframe: Option<ReframeOutput>,
    /// Captions drawn over the picture at each frame's timeline time, on the
    /// output frame after any reframe crop (the original `CaptionRenderer`:
    /// captions stay whole and in place on a vertical or square export).
    /// `None` (the default) draws no captions and leaves the composition
    /// byte-for-byte unchanged.
    pub captions: Option<CaptionOverlay>,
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
            reframe: None,
            captions: None,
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

    /// Number of frames at `fps` for the whole composition. An empty
    /// timeline (duration <= 0) yields 0 frames; a positive duration yields
    /// at least one frame.
    pub fn total_frames(&self) -> u64 {
        let duration = self.duration();
        if !(duration.is_finite() && duration > 0.0) {
            return 0;
        }
        let fps = if self.fps > 0.0 && self.fps.is_finite() {
            self.fps
        } else {
            return 0;
        };
        let frames = (duration * fps).round();
        if !frames.is_finite() {
            return 0;
        }
        if frames >= 1.0 { frames as u64 } else { 1 }
    }

    /// Looks up a layer by id.
    pub fn layer(&self, id: &str) -> Option<&RenderLayer> {
        self.layers.iter().find(|layer| layer.id == id)
    }
}

/// Validates a [`RenderSpec`] before rendering/exporting: finite times,
/// `start <= end`, non-negative fades, finite transforms, and output
/// dimensions within the 16384 px / 64 MP frame limits.
pub fn validate_render_spec(spec: &RenderSpec) -> Result<()> {
    if checked_bgra_len(spec.width, spec.height).is_none() {
        return Err(RenderError::InvalidSpec(format!(
            "output size {}x{} is outside 1..={MAX_DIMENSION} and the {} MP limit",
            spec.width, spec.height, 64
        )));
    }
    if let Some(rf) = &spec.reframe {
        if !rf.center_x.is_finite() || !rf.center_y.is_finite() {
            return Err(RenderError::InvalidSpec(format!(
                "reframe centre ({}, {}) is not finite",
                rf.center_x, rf.center_y
            )));
        }
        if checked_bgra_len(rf.width, rf.height).is_none() {
            return Err(RenderError::InvalidSpec(format!(
                "reframe output size {}x{} exceeds the frame limits",
                rf.width, rf.height
            )));
        }
        let (cw, ch, _, _) = crate::reframe::cover_canvas(
            spec.width,
            spec.height,
            rf.width,
            rf.height,
            rf.center_x,
            rf.center_y,
        );
        if checked_bgra_len(cw, ch).is_none() {
            return Err(RenderError::InvalidSpec(format!(
                "reframe cover canvas {cw}x{ch} exceeds the frame limits"
            )));
        }
    }
    if let Some(captions) = &spec.captions {
        let style = &captions.style;
        for (name, value) in [
            ("size", style.size),
            ("y", style.y),
            ("textColor.r", style.text_color.r),
            ("textColor.g", style.text_color.g),
            ("textColor.b", style.text_color.b),
            ("textColor.a", style.text_color.a),
            ("highlightColor.r", style.highlight_color.r),
            ("highlightColor.g", style.highlight_color.g),
            ("highlightColor.b", style.highlight_color.b),
            ("highlightColor.a", style.highlight_color.a),
            ("outlineColor.r", style.outline_color.r),
            ("outlineColor.g", style.outline_color.g),
            ("outlineColor.b", style.outline_color.b),
            ("outlineColor.a", style.outline_color.a),
        ] {
            if !value.is_finite() {
                return Err(RenderError::InvalidSpec(format!(
                    "caption style {name} is not a finite number: {value}"
                )));
            }
        }
        for (name, value) in [("tracking", style.tracking), ("x", style.x)]
            .into_iter()
            .filter_map(|(name, value)| value.map(|v| (name, v)))
        {
            if !value.is_finite() {
                return Err(RenderError::InvalidSpec(format!(
                    "caption style {name} is not a finite number: {value}"
                )));
            }
        }
        if let Some(shadow) = &style.shadow {
            for (name, value) in [
                ("shadow.opacity", shadow.opacity),
                ("shadow.blur", shadow.blur),
                ("shadow.distance", shadow.distance),
            ] {
                if !value.is_finite() {
                    return Err(RenderError::InvalidSpec(format!(
                        "caption style {name} is not a finite number: {value}"
                    )));
                }
            }
        }
        for block in &captions.blocks {
            if !(block.start.is_finite() && block.end.is_finite()) || block.start > block.end {
                return Err(RenderError::InvalidSpec(format!(
                    "caption block has an invalid time range {}..{}",
                    block.start, block.end
                )));
            }
            for word in &block.words {
                if !(word.start.is_finite() && word.end.is_finite()) || word.start > word.end {
                    return Err(RenderError::InvalidSpec(format!(
                        "caption word has an invalid time range {}..{}",
                        word.start, word.end
                    )));
                }
            }
        }
    }
    if !(spec.fps > 0.0 && spec.fps.is_finite()) {
        return Err(RenderError::InvalidSpec(format!("fps is {}", spec.fps)));
    }
    if !(spec.duration.is_finite() && spec.duration >= 0.0) {
        return Err(RenderError::InvalidSpec(format!(
            "duration is {}",
            spec.duration
        )));
    }
    if !(spec.background.r.is_finite()
        && spec.background.g.is_finite()
        && spec.background.b.is_finite()
        && spec.background.a.is_finite())
    {
        return Err(RenderError::InvalidSpec(
            "background colour has a non-finite channel".into(),
        ));
    }
    let finite = |name: &str, value: f64, layer: &RenderLayer| -> Result<()> {
        if value.is_finite() {
            Ok(())
        } else {
            Err(RenderError::InvalidSpec(format!(
                "layer {} has non-finite {name}: {value}",
                layer.id
            )))
        }
    };
    for layer in &spec.layers {
        finite("start", layer.start, layer)?;
        finite("duration", layer.duration, layer)?;
        finite("source_start", layer.source_start, layer)?;
        finite("speed", layer.speed, layer)?;
        finite("fade_in", layer.fade_in, layer)?;
        finite("fade_out", layer.fade_out, layer)?;
        if layer.duration < 0.0 {
            return Err(RenderError::InvalidSpec(format!(
                "layer {} has negative duration {}",
                layer.id, layer.duration
            )));
        }
        let end = layer.start + layer.duration;
        if !end.is_finite() || end < layer.start {
            return Err(RenderError::InvalidSpec(format!(
                "layer {} has invalid range {}..{}",
                layer.id, layer.start, end
            )));
        }
        if layer.fade_in < 0.0 || layer.fade_out < 0.0 {
            return Err(RenderError::InvalidSpec(format!(
                "layer {} has a negative fade",
                layer.id
            )));
        }
        if layer.speed < 0.0 {
            return Err(RenderError::InvalidSpec(format!(
                "layer {} has negative speed {}",
                layer.id, layer.speed
            )));
        }
        if let Some(ramp) = &layer.ramp {
            for (name, value) in [
                ("ramp.in_from", ramp.in_from),
                ("ramp.in_to", ramp.in_to),
                ("ramp.out_from", ramp.out_from),
                ("ramp.out_to", ramp.out_to),
                ("ramp.start_speed", ramp.start_speed),
                ("ramp.end_speed", ramp.end_speed),
            ] {
                if !value.is_finite() {
                    return Err(RenderError::InvalidSpec(format!(
                        "layer {} has non-finite {name}",
                        layer.id
                    )));
                }
            }
            if ramp.start_speed <= 0.0 || ramp.end_speed <= 0.0 {
                return Err(RenderError::InvalidSpec(format!(
                    "layer {} has a non-positive ramp speed",
                    layer.id
                )));
            }
        }
        if layer.reversed {
            match layer.source_length {
                Some(length) if length.is_finite() && length > 0.0 => {}
                Some(length) => {
                    return Err(RenderError::InvalidSpec(format!(
                        "layer {} is reversed with invalid source_length {length}",
                        layer.id
                    )));
                }
                None => {}
            }
        }
        let tf = layer.transform;
        for (name, value) in [
            ("transform.x", tf.x),
            ("transform.y", tf.y),
            ("transform.scale", tf.scale),
            ("transform.rotation", tf.rotation),
            ("transform.opacity", tf.opacity),
        ] {
            if !value.is_finite() {
                return Err(RenderError::InvalidSpec(format!(
                    "layer {} has non-finite {name}",
                    layer.id
                )));
            }
        }
        validate_effects(layer, &layer.effects)?;
        if let LayerSource::Text(text) = &layer.source {
            if !(text.size.is_finite() && text.size > 0.0)
                || !text.x.is_finite()
                || !text.y.is_finite()
                || !text.tracking.is_finite()
            {
                return Err(RenderError::InvalidSpec(format!(
                    "layer {} has invalid text layout values",
                    layer.id
                )));
            }
            if let Some(outline) = &text.outline
                && (!outline.width.is_finite() || outline.width < 0.0)
            {
                return Err(RenderError::InvalidSpec(format!(
                    "layer {} has invalid text outline width",
                    layer.id
                )));
            }
        }
    }
    for tr in &spec.transitions {
        if !tr.start.is_finite() || !tr.end.is_finite() || !tr.spec.duration.is_finite() {
            return Err(RenderError::InvalidSpec(
                "transition has a non-finite time or duration".into(),
            ));
        }
        if tr.start > tr.end {
            return Err(RenderError::InvalidSpec(format!(
                "transition {} -> {} has start {} after end {}",
                tr.from, tr.to, tr.start, tr.end
            )));
        }
        if !tr.spec.wipe.softness.is_finite() || tr.spec.duration < 0.0 {
            return Err(RenderError::InvalidSpec(
                "transition has an invalid duration or wipe softness".into(),
            ));
        }
    }
    Ok(())
}

/// Every number in a layer's effects must be finite (a NaN mask position
/// or grain amount would poison every pixel of the layer).
fn validate_effects(layer: &RenderLayer, effects: &ClipEffects) -> Result<()> {
    let bad = |what: &str| -> Result<()> {
        Err(RenderError::InvalidSpec(format!(
            "layer {} has a non-finite {what} in its effects",
            layer.id
        )))
    };
    if let Some(mask) = &effects.mask {
        for value in [
            mask.x,
            mask.y,
            mask.width,
            mask.height,
            mask.rotation,
            mask.feather,
            mask.corners,
        ] {
            if !value.is_finite() {
                return bad("mask value");
            }
        }
        if mask.shadow.is_some_and(|shadow| !shadow.is_finite()) {
            return bad("mask shadow");
        }
    }
    if let Some(key) = &effects.green_screen
        && (!key.threshold.is_finite() || !key.feather.is_finite())
    {
        return bad("green screen value");
    }
    if let Some(grain) = &effects.grain {
        let chroma_finite = grain.chroma.is_none_or(|chroma| chroma.is_finite());
        if !grain.amount.is_finite()
            || !grain.size.is_finite()
            || !grain.roughness.is_finite()
            || !chroma_finite
        {
            return bad("grain value");
        }
    }
    if let Some(hs) = &effects.hue_saturation {
        for shift in hs.shifts.values() {
            if !shift.hue.is_finite()
                || !shift.saturation.is_finite()
                || !shift.lightness.is_finite()
            {
                return bad("hue/saturation shift");
            }
        }
    }
    if let Some(levels) = &effects.levels
        && (!levels.black.is_finite()
            || !levels.white.is_finite()
            || levels
                .midtones
                .is_some_and(|midtones| !midtones.is_finite()))
    {
        return bad("levels value");
    }
    if let Some(shadow) = &effects.drop_shadow {
        let colour = shadow.color;
        if !(colour.r.is_finite()
            && colour.g.is_finite()
            && colour.b.is_finite()
            && colour.a.is_finite())
            || !shadow.opacity.is_finite()
            || !shadow.blur.is_finite()
            || !shadow.distance.is_finite()
            || shadow.angle.is_some_and(|angle| !angle.is_finite())
        {
            return bad("drop shadow value");
        }
    }
    Ok(())
}

/// Output size and crop centre applied to each composed frame before it is
/// encoded (the export sheet's reframing: scale the sequence canvas to cover
/// the output, then take the output-sized window around `(center_x, center_y)`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReframeOutput {
    pub width: u32,
    pub height: u32,
    pub center_x: f64,
    pub center_y: f64,
}

/// Options for a composed export.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportOptions {
    /// Explicit ffmpeg path; `None` uses [`editroom_export::locate_ffmpeg`].
    pub ffmpeg: Option<PathBuf>,
    /// Explicit video encoder name (e.g. `h264_videotoolbox`); `None` picks
    /// the best available one for the container (VideoToolbox → OpenH264 for
    /// mp4/mov/mkv; libvpx-vp9 → libvpx for webm). GPL encoders are never
    /// selected.
    pub encoder: Option<String>,
    /// Explicit audio encoder name; `None` picks aac for mp4/mov/mkv and
    /// libopus → opus → libvorbis → vorbis for webm.
    pub audio_encoder: Option<String>,
    /// Container: `mp4`, `mov`, `mkv` or `webm`.
    pub container: Container,
    /// Optional 32-bit float WAV mixed beforehand (by `editroom-export`'s DSP
    /// audio stage) to mux as the output's audio stream. `None` writes a
    /// silent (video-only) file.
    pub audio: Option<PathBuf>,
    /// Timeline range `(start, end)` in seconds to export; `None` exports the
    /// whole composition. Times outside the composition render as its
    /// background.
    pub range: Option<(f64, f64)>,
    /// Optional post-compose output size and crop centre.
    pub reframe: Option<ReframeOutput>,
    /// Replace an existing destination file. `false` (the default) refuses
    /// to overwrite and leaves the existing file untouched.
    pub overwrite: bool,
    /// Extra paths that must never be written over (for example the project
    /// file, or source media). Media-layer paths are always protected
    /// automatically.
    pub protected_paths: Vec<PathBuf>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        ExportOptions {
            ffmpeg: None,
            encoder: None,
            audio_encoder: None,
            container: Container::Mp4,
            audio: None,
            range: None,
            reframe: None,
            overwrite: false,
            protected_paths: Vec::new(),
        }
    }
}

/// Output container for a composed export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Container {
    #[default]
    Mp4,
    Mov,
    Mkv,
    Webm,
}

impl Container {
    pub fn extension(self) -> &'static str {
        match self {
            Container::Mp4 => "mp4",
            Container::Mov => "mov",
            Container::Mkv => "mkv",
            Container::Webm => "webm",
        }
    }

    /// Whether the container uses VP8/VP9 video and Opus/Vorbis audio.
    pub fn is_webm(self) -> bool {
        self == Container::Webm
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
    /// The ffmpeg argument list that was run (without the program name;
    /// the last entry is the temporary output path that was renamed).
    pub command: Vec<String>,
}

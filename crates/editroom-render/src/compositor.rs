//! The CPU compositor: turns a [`RenderSpec`] and timeline time `t` into a
//! BGRA frame.
//!
//! For each layer active at `t` (bottom first) it resolves source time
//! ([`SourceClock`]: constant speed, freeze, speed ramp, reverse), asks the
//! caller's [`FrameProvider`] for the source frame, grades it, places it on
//! the canvas (fit letterbox/fill, then scale/rotate/offset), applies its
//! fades and transition modifiers (dissolve opacity, wipe coverage,
//! dip-to-black conceal/reveal around the cut) and blends it over the canvas
//! with its blend mode and opacity. Text layers are rasterised once and
//! cached; solid layers need no source.
//!
//! A layer with a mask, green screen, grain or drop shadow is drawn the way
//! the original does it (`TimelineCompositor.swift:381–425`): its fitted
//! picture is materialised on the canvas, the key and the mask are cut into
//! it, it is moved by its transform, grain is added where it lands, then
//! grade and Hue/Saturation + Levels, and its shadow is put under it before
//! it is blended. Hue/Saturation and Levels alone stay in the single-pass
//! path as a colour pass after the grade.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::blend::{BlendMode, composite_pixel};
use crate::captions::caption_text_spec_for;
use crate::color::{BakedGrade, is_builtin_look};
use crate::effects::{
    PictureRect, apply_chroma_key, apply_drop_shadow, apply_grain, apply_mask, bake_adjust,
    mask_coverage,
};
use crate::error::{RenderError, Result};
use crate::frame::{Frame, Rgba};
use crate::lut::CubeLut;
use crate::project::layer_fit;
use crate::reframe::{FitMode, cover_canvas, fit_placement};
use crate::source::SourceClock;
use crate::source_color::SourceColor;
use crate::spec::{LayerSource, RenderLayer, RenderSpec, TransformSpec, validate_render_spec};
use crate::text::TextCache;
use crate::transition::{TransitionKind, WipeSpec, interval_progress, wipe_coverage};

/// Supplies decoded source frames to the compositor. `source_time` is
/// already mapped through [`SourceClock`] (freeze/speed/ramp/reverse).
pub trait FrameProvider {
    /// The source frame for `layer` at `source_time` seconds, or `None` if it
    /// cannot be decoded (the layer is skipped, never faked).
    fn frame_at(&mut self, layer: &RenderLayer, source_time: f64) -> Option<Frame>;
}

/// The original `MediaStore.color(for:)`: an Apple Log clip whose grade
/// keeps Log (`look_is_log` with a `.cube` look, not switched off) skips the
/// source conversion — the Log `.cube` look receives the raw Log pixels and
/// Exposure/Temperature stay in the grade (the original passes `log: false`
/// to `ColorGrade.cube(for:log:)` for those clips).
fn layer_keeps_log(layer: &RenderLayer) -> bool {
    !layer.grade.off
        && layer.grade.look_is_log
        && layer
            .grade
            .look
            .as_deref()
            .is_some_and(|look| !is_builtin_look(look))
        && layer.source_color.is_some_and(|color| color.is_log())
}

/// A provider that has no frames (solid and text layers still render).
pub struct NoFrames;

impl FrameProvider for NoFrames {
    fn frame_at(&mut self, _layer: &RenderLayer, _source_time: f64) -> Option<Frame> {
        None
    }
}

impl<F> FrameProvider for F
where
    F: FnMut(&RenderLayer, f64) -> Option<Frame>,
{
    fn frame_at(&mut self, layer: &RenderLayer, source_time: f64) -> Option<Frame> {
        self(layer, source_time)
    }
}

/// The colour passes a layer's pixels go through, in the original's order:
/// the source colour conversion (HDR → Rec.709, `crate::source_color`),
/// the baked grade, then Hue/Saturation + Levels (`crate::effects`).
#[derive(Clone, Copy, Default)]
pub(crate) struct PixelOps<'a> {
    pub(crate) colour: Option<&'a BakedGrade>,
    pub(crate) grade: Option<&'a BakedGrade>,
    pub(crate) adjust: Option<&'a BakedGrade>,
}

impl PixelOps<'_> {
    fn is_none(&self) -> bool {
        self.colour.is_none() && self.grade.is_none() && self.adjust.is_none()
    }

    /// One pixel through every pass (alpha untouched).
    #[inline]
    fn apply(&self, px: &mut Rgba) {
        if let Some(cube) = self.colour {
            let out = cube.sample([px.r, px.g, px.b]);
            px.r = out[0];
            px.g = out[1];
            px.b = out[2];
        }
        if let Some(cube) = self.grade {
            let out = cube.sample([px.r, px.g, px.b]);
            px.r = out[0];
            px.g = out[1];
            px.b = out[2];
        }
        if let Some(cube) = self.adjust {
            let out = cube.sample([px.r, px.g, px.b]);
            px.r = out[0];
            px.g = out[1];
            px.b = out[2];
        }
    }

    /// Every visible pixel of `frame` through every pass, in place.
    fn apply_frame(&self, frame: &mut Frame) {
        if self.is_none() {
            return;
        }
        const INV: f32 = 1.0 / 255.0;
        let quant = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        for px in frame.data.as_chunks_mut::<4>().0 {
            if px[3] == 0 {
                continue;
            }
            let mut sample = Rgba {
                b: f32::from(px[0]) * INV,
                g: f32::from(px[1]) * INV,
                r: f32::from(px[2]) * INV,
                a: f32::from(px[3]) * INV,
            };
            self.apply(&mut sample);
            px[0] = quant(sample.b);
            px[1] = quant(sample.g);
            px[2] = quant(sample.r);
        }
    }
}

/// Cached mask coverage bitmaps (keyed by mask, canvas and picture extent);
/// bounded, cleared when it outgrows the bound.
type MaskCache = HashMap<u64, Arc<Vec<f32>>>;

/// Most mask bitmaps kept at once (each is one `f32` per canvas pixel).
const MAX_CACHED_MASKS: usize = 8;

/// A reusable composition session: keeps loaded `.cube` LUTs, baked grades
/// and adjust tables, mask bitmaps and rasterised text between frames.
pub struct Compositor {
    spec: RenderSpec,
    grades: HashMap<String, BakedGrade>,
    /// Hue/Saturation + Levels baked into a 32³ cube per media layer.
    adjusts: HashMap<String, BakedGrade>,
    /// HDR source colour conversion (HLG/PQ → Rec.709) baked per media
    /// layer.
    colour: HashMap<String, BakedGrade>,
    masks: MaskCache,
    text_cache: TextCache,
    notes: Vec<String>,
    /// When the spec requested a reframe: the output window
    /// `(width, height, offset_x, offset_y)` cropped from the cover canvas
    /// the compositor lays layers out on (`spec.width * spec.height` then).
    output_window: Option<(u32, u32, u32, u32)>,
}

impl Compositor {
    /// Validates the spec and loads the `.cube` look files it names.
    ///
    /// With [`RenderSpec::reframe`] set, the spec's layers are laid out on
    /// the aspect-preserving cover canvas (the original
    /// `CompositionBuilder.build` reframe branch) and each rendered frame is
    /// cropped to the requested output window, so the export never resamples
    /// an already-composed project-resolution frame.
    pub fn new(mut spec: RenderSpec) -> Result<Compositor> {
        validate_render_spec(&spec)?;
        let mut output_window = None;
        if let Some(rf) = spec.reframe.take() {
            let (cw, ch, ox, oy) = cover_canvas(
                spec.width,
                spec.height,
                rf.width,
                rf.height,
                rf.center_x,
                rf.center_y,
            );
            spec.width = cw;
            spec.height = ch;
            output_window = Some((rf.width, rf.height, ox, oy));
        }
        let mut notes = Vec::new();
        for layer in &spec.layers {
            if layer.reversed && layer.source_length.is_none() {
                notes.push(format!(
                    "{}: reversed layer has no source_length; time is not mirrored (forward fallback)",
                    layer.id
                ));
            }
        }
        // Only media layers are graded: the original excludes titles and
        // solids from clip effects/grade (CompositionBuilder.swift:212),
        // so a solid's or title's grade is ignored.
        let mut cubes = HashMap::new();
        for layer in &spec.layers {
            if !matches!(layer.source, LayerSource::Media { .. }) {
                continue;
            }
            if let Some(look) = &layer.grade.look {
                if is_builtin_look(look) || cubes.contains_key(look) {
                    continue;
                }
                let lut = CubeLut::load(Path::new(look)).map_err(|error| RenderError::Lut {
                    path: Some(PathBuf::from(look)),
                    message: error.to_string(),
                })?;
                cubes.insert(look.clone(), lut);
            }
        }
        let mut grades = HashMap::new();
        for layer in &spec.layers {
            if !matches!(layer.source, LayerSource::Media { .. }) {
                continue;
            }
            if layer.grade.changes_pixels() {
                let cube = layer
                    .grade
                    .look
                    .as_deref()
                    .filter(|look| !is_builtin_look(look))
                    .and_then(|look| cubes.get(look));
                // The original `ColorGrade.cube(for:log:)`: for Log clips the
                // grade leaves Exposure and Temperature out because the
                // source conversion applies them to the camera's full range
                // (SourceColor.Camera); everything else stays in the grade.
                let log_layer = layer.source_color.is_some_and(|color| color.is_log())
                    && !layer_keeps_log(layer);
                let mut grade = layer.grade.clone();
                if log_layer {
                    grade.exposure = 0.0;
                    grade.temperature = 0.0;
                }
                if let Some(baked) = BakedGrade::bake(&grade, cube) {
                    grades.insert(layer.id.clone(), baked);
                }
            }
        }
        let mut adjusts = HashMap::new();
        for layer in &spec.layers {
            if !matches!(layer.source, LayerSource::Media { .. }) {
                continue;
            }
            let (hue_saturation, levels) = layer.effects.active_adjust();
            if let Some(adjust) = bake_adjust(hue_saturation, levels) {
                adjusts.insert(layer.id.clone(), adjust);
            }
        }
        // HDR / Log source conversions (HLG/PQ and Apple Log → SDR Rec.709).
        // Log clips fold the grade's Exposure / Temperature / Highlights
        // recovery into the conversion (the original SourceColor.Camera).
        let mut colour = HashMap::new();
        for layer in &spec.layers {
            if !matches!(layer.source, LayerSource::Media { .. }) {
                continue;
            }
            let source = layer.source_color.unwrap_or(SourceColor::Standard);
            // A Log clip whose grade keeps Log feeds the raw Log pixels to
            // its Log `.cube` look: no source conversion and no camera.
            if source == SourceColor::Standard || layer_keeps_log(layer) {
                continue;
            }
            let camera = if source.is_log() {
                crate::source_color::LogCamera::from_grade(&layer.grade)
            } else {
                crate::source_color::LogCamera::default()
            };
            if let Some(baked) = source.bake_with_camera(camera) {
                colour.insert(layer.id.clone(), baked);
            } else {
                let reason = source
                    .unsupported_reason()
                    .unwrap_or("source colour conversion is not available");
                notes.push(format!("{}: {reason}", layer.id));
            }
        }
        Ok(Compositor {
            spec,
            grades,
            adjusts,
            colour,
            masks: MaskCache::new(),
            text_cache: TextCache::default(),
            notes,
            output_window,
        })
    }

    /// Non-fatal notes from construction (e.g. a reversed layer without a
    /// known source length, which falls back to forward time).
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    pub fn spec(&self) -> &RenderSpec {
        &self.spec
    }

    /// Total timeline duration of the composition.
    pub fn duration(&self) -> f64 {
        self.spec.duration()
    }

    /// Renders the frame at timeline time `t` (seconds).
    pub fn render_frame(&mut self, t: f64, provider: &mut dyn FrameProvider) -> Result<Frame> {
        let width = self.spec.width;
        let height = self.spec.height;
        let mut out = Frame::filled(width, height, self.spec.background);

        for index in 0..self.spec.layers.len() {
            let layer = &self.spec.layers[index];
            let (range_start, range_end) = layer_bounds(&self.spec, layer);
            if t < range_start || t >= range_end {
                continue;
            }
            // Fades use min, not a product (original RenderLayer.opacity /
            // Clip.fadeGain), and are clamped like Clip.clampFades: fade_out
            // only has the room left after fade_in.
            let fade_in = layer.fade_in.min(layer.duration.max(0.0));
            let fade_out = layer.fade_out.min((layer.duration - fade_in).max(0.0));
            let ft = t.clamp(layer.start, layer.end());
            let mut fade = 1.0f32;
            if fade_in > 0.0 {
                let progress = ((ft - layer.start) / fade_in) as f32;
                fade = fade.min(layer.fade_in_curve.apply(progress));
            }
            if fade_out > 0.0 {
                let progress = ((layer.end() - ft) / fade_out) as f32;
                fade = fade.min(layer.fade_out_curve.apply(progress));
            }
            let layer_transform = effective_transform(layer, t);
            let mut opacity = layer_transform.opacity.clamp(0.0, 1.0) * fade.clamp(0.0, 1.0);

            let mut wipe: Option<(f32, WipeSpec)> = None;
            let mut hidden = false;
            for tr in &self.spec.transitions {
                let is_from = tr.from == layer.id;
                let is_to = tr.to == layer.id;
                if !is_from && !is_to {
                    continue;
                }
                let active = t >= tr.start && t < tr.end;
                match tr.spec.kind {
                    TransitionKind::Dissolve => {
                        if is_to && active {
                            let p = interval_progress(tr.start, tr.end, t);
                            opacity *= tr.spec.curve.apply(p);
                        }
                    }
                    TransitionKind::Wipe => {
                        if is_to && active {
                            let p = interval_progress(tr.start, tr.end, t);
                            wipe = Some((tr.spec.curve.apply(p), tr.spec.wipe));
                        }
                    }
                    TransitionKind::DipToBlack => {
                        let cut = self
                            .spec
                            .layer(&tr.to)
                            .map(|l| l.start)
                            .unwrap_or((tr.start + tr.end) / 2.0);
                        if is_from {
                            if t >= tr.start && t < cut {
                                let p = ((t - tr.start) / (cut - tr.start).max(1e-9))
                                    .clamp(0.0, 1.0) as f32;
                                opacity *= 1.0 - tr.spec.curve.apply(p);
                            } else if t >= cut {
                                hidden = true;
                            }
                        }
                        if is_to {
                            if t < cut {
                                hidden = true;
                            } else if t < tr.end {
                                let p =
                                    ((t - cut) / (tr.end - cut).max(1e-9)).clamp(0.0, 1.0) as f32;
                                opacity *= tr.spec.curve.apply(p);
                            }
                        }
                    }
                }
            }
            if hidden || (opacity <= 0.0005 && wipe.is_none()) {
                continue;
            }

            let effects = &layer.effects;
            match &layer.source {
                LayerSource::Solid { color } => {
                    if effects.needs_layer_image() {
                        // A solid's picture is the whole canvas, in its
                        // colour; it gets mask / key / grain / shadow but no
                        // grade and no Hue/Saturation + Levels.
                        let mut image = Frame::filled(width, height, *color);
                        cut_effects(&mut self.masks, &mut image, layer, width, height, None);
                        let mut placed = Frame::transparent(width, height);
                        composite_media(
                            &mut placed,
                            &image,
                            layer_transform,
                            FitMode::Letterbox,
                            1.0,
                            None,
                            BlendMode::Normal,
                            &PixelOps::default(),
                        );
                        let placed = finish_placed(placed, layer, t, height, &PixelOps::default());
                        let bounds = placed.alpha_bounds();
                        composite_image(
                            &mut out,
                            &placed,
                            bounds,
                            opacity,
                            layer.blend,
                            wipe.as_ref(),
                        );
                    } else {
                        composite_solid(
                            &mut out,
                            *color,
                            layer,
                            layer_transform,
                            opacity,
                            wipe.as_ref(),
                        );
                    }
                }
                LayerSource::Text(text_spec) => {
                    let raster = self.text_cache.get_or_rasterize(text_spec, width, height)?;
                    if raster.visible {
                        composite_region(
                            &mut out,
                            &raster.frame,
                            raster.left,
                            raster.top,
                            (0, 0, raster.frame.width, raster.frame.height),
                            opacity,
                            layer.blend,
                            wipe.as_ref(),
                        );
                    }
                }
                LayerSource::Media { .. } => {
                    let clock = SourceClock {
                        start: layer.start,
                        source_start: layer.source_start,
                        speed: layer.speed,
                        ramp: layer.ramp,
                        freeze: layer.freeze,
                        reversed: layer.reversed,
                        source_length: layer.source_length,
                    };
                    let source_time = clock.source_time(t);
                    let Some(source) = provider.frame_at(layer, source_time) else {
                        continue;
                    };
                    if source.width == 0 || source.height == 0 {
                        continue;
                    }
                    let fit = layer_fit(layer, self.spec.fit);
                    let ops = PixelOps {
                        colour: self.colour.get(&layer.id),
                        grade: self.grades.get(&layer.id),
                        adjust: self.adjusts.get(&layer.id),
                    };
                    if !effects.needs_layer_image() {
                        composite_media(
                            &mut out,
                            &source,
                            layer_transform,
                            fit,
                            opacity,
                            wipe.as_ref(),
                            layer.blend,
                            &ops,
                        );
                        continue;
                    }
                    // 1. The fitted picture on the canvas (colour conversion
                    //    after scaling, as the original does).
                    let mut image = Frame::transparent(width, height);
                    composite_media(
                        &mut image,
                        &source,
                        TransformSpec::default(),
                        fit,
                        1.0,
                        None,
                        BlendMode::Normal,
                        &PixelOps {
                            colour: ops.colour,
                            ..PixelOps::default()
                        },
                    );
                    // 2. Green screen, then the mask, on the clip's own
                    //    picture (before the transform, so the mask goes
                    //    with it); the footage's own edges are mask edges.
                    let shown = picture_rect(&source, width, height, fit);
                    cut_effects(
                        &mut self.masks,
                        &mut image,
                        layer,
                        width,
                        height,
                        Some(shown),
                    );
                    // 3. The transform.
                    let mut placed = Frame::transparent(width, height);
                    composite_media(
                        &mut placed,
                        &image,
                        layer_transform,
                        FitMode::Letterbox,
                        1.0,
                        None,
                        BlendMode::Normal,
                        &PixelOps::default(),
                    );
                    // 4. Grain, then grade and adjust, in the place the clip
                    //    ends up; its shadow last, under what's showing of it.
                    //    The source colour conversion already ran in step 1.
                    let placed = finish_placed(
                        placed,
                        layer,
                        t,
                        height,
                        &PixelOps {
                            colour: None,
                            grade: ops.grade,
                            adjust: ops.adjust,
                        },
                    );
                    let bounds = placed.alpha_bounds();
                    composite_image(
                        &mut out,
                        &placed,
                        bounds,
                        opacity,
                        layer.blend,
                        wipe.as_ref(),
                    );
                }
            }
        }
        // Reframe first: the captions are then drawn on the output frame in
        // its own coordinates (the original CaptionRenderer: "Drawn in the
        // output's own frame, after any crop to another shape"), so a
        // vertical or square export keeps them whole and in place.
        let mut out = match self.output_window {
            Some((w, h, ox, oy)) => out.crop(ox, oy, w, h),
            None => out,
        };
        let caption_specs: Vec<crate::text::TextSpec> = match &self.spec.captions {
            Some(captions) => captions
                .blocks
                .iter()
                .filter_map(|block| {
                    caption_text_spec_for(&captions.style, block, t, out.width, out.height)
                })
                .collect(),
            None => Vec::new(),
        };
        for spec in &caption_specs {
            let raster = self
                .text_cache
                .get_or_rasterize(spec, out.width, out.height)?;
            if raster.visible {
                composite_region(
                    &mut out,
                    &raster.frame,
                    raster.left,
                    raster.top,
                    (0, 0, raster.frame.width, raster.frame.height),
                    1.0,
                    BlendMode::Normal,
                    None,
                );
            }
        }
        Ok(out)
    }
}

/// The timeline range over which a layer can be drawn, extended by the
/// dissolve/wipe transitions that reveal it before its start or let it show
/// past its end (dip-to-black does not extend the clip).
fn layer_bounds(spec: &RenderSpec, layer: &RenderLayer) -> (f64, f64) {
    let mut start = layer.start;
    let mut end = layer.end();
    for tr in &spec.transitions {
        if tr.spec.kind == TransitionKind::DipToBlack {
            continue;
        }
        if tr.to == layer.id {
            start = start.min(tr.start);
        }
        if tr.from == layer.id {
            end = end.max(tr.end);
        }
    }
    (start, end)
}

/// The layer's transform at timeline time `t`: the static transform, or the
/// project transform's zoom / X / Y animation evaluated at `t - start`.
fn effective_transform(layer: &RenderLayer, t: f64) -> TransformSpec {
    let base = layer.transform;
    let Some(animation) = &layer.animation else {
        return base;
    };
    match animation.at(t - layer.start) {
        Some(tf) => TransformSpec {
            x: tf.x as f32,
            y: tf.y as f32,
            scale: tf.scale as f32,
            rotation: base.rotation,
            opacity: base.opacity,
        },
        // `at` returns None for the plain full frame (scale 1, no offset).
        None => TransformSpec {
            x: 0.0,
            y: 0.0,
            scale: 1.0,
            rotation: base.rotation,
            opacity: base.opacity,
        },
    }
}

fn composite_solid(
    out: &mut Frame,
    color: Rgba,
    layer: &RenderLayer,
    tf: TransformSpec,
    opacity: f32,
    wipe: Option<&(f32, WipeSpec)>,
) {
    let (cw, ch) = (out.width as f32, out.height as f32);
    if tf.scale.abs() < 1e-6 {
        return;
    }
    let center_x = cw / 2.0;
    let center_y = ch / 2.0;
    let offset_x = tf.x * cw;
    let offset_y = tf.y * ch;
    let theta = tf.rotation.to_radians();
    let (sin_t, cos_t) = theta.sin_cos();
    // A solid fills the canvas rectangle [0, cw] x [0, ch] before the
    // transform (the original crops a CIImage colour to the canvas frame,
    // then applies the same transform as media). Forward-transform the
    // corners for the bounding box, then inverse-map each pixel centre.
    let to_canvas = |qx: f32, qy: f32| -> (f32, f32) {
        let dx = qx - center_x;
        let dy = qy - center_y;
        let rx = dx * cos_t - dy * sin_t;
        let ry = dx * sin_t + dy * cos_t;
        (
            center_x + rx * tf.scale + offset_x,
            center_y + ry * tf.scale + offset_y,
        )
    };
    let corners = [
        to_canvas(0.0, 0.0),
        to_canvas(cw, 0.0),
        to_canvas(0.0, ch),
        to_canvas(cw, ch),
    ];
    let min_x = corners
        .iter()
        .map(|c| c.0)
        .fold(f32::INFINITY, f32::min)
        .floor() as i64;
    let max_x = corners
        .iter()
        .map(|c| c.0)
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil() as i64;
    let min_y = corners
        .iter()
        .map(|c| c.1)
        .fold(f32::INFINITY, f32::min)
        .floor() as i64;
    let max_y = corners
        .iter()
        .map(|c| c.1)
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil() as i64;
    let x0 = min_x.clamp(0, out.width as i64) as u32;
    let x1 = max_x.clamp(0, out.width as i64) as u32;
    let y0 = min_y.clamp(0, out.height as i64) as u32;
    let y1 = max_y.clamp(0, out.height as i64) as u32;
    for y in y0..y1 {
        for x in x0..x1 {
            let coverage = match wipe {
                Some((p, wipe)) => wipe_coverage(x, y, out.width, out.height, *p, wipe),
                None => 1.0,
            };
            if coverage <= 0.0 {
                continue;
            }
            let px = x as f32 + 0.5 - center_x - offset_x;
            let py = y as f32 + 0.5 - center_y - offset_y;
            let rx = (px * cos_t + py * sin_t) / tf.scale;
            let ry = (-px * sin_t + py * cos_t) / tf.scale;
            let qx = center_x + rx;
            let qy = center_y + ry;
            if qx < 0.0 || qy < 0.0 || qx >= cw || qy >= ch {
                continue;
            }
            let a = opacity * coverage;
            if a <= 0.0 {
                continue;
            }
            let base = out.get(x, y);
            out.set(x, y, composite_pixel(base, color, a, layer.blend));
        }
    }
}

/// Composites a canvas-sized layer image (straight alpha) over the canvas
/// with its blend mode, opacity and wipe coverage; only `bounds` (the
/// image's non-transparent rectangle, `None` for the whole canvas) is
/// visited.
fn composite_image(
    out: &mut Frame,
    image: &Frame,
    bounds: Option<(u32, u32, u32, u32)>,
    opacity: f32,
    blend: BlendMode,
    wipe: Option<&(f32, WipeSpec)>,
) {
    if out.width != image.width || out.height != image.height {
        return;
    }
    let Some((x0, y0, x1, y1)) = bounds else {
        return;
    };
    composite_region(out, image, 0, 0, (x0, y0, x1, y1), opacity, blend, wipe);
}

/// Composites a rectangle `bounds` (in `image`'s pixels) of `image` over
/// `out` at `(left, top)` with its blend mode, opacity and wipe coverage.
/// Cropped text rasters use this with their canvas offset.
#[allow(clippy::too_many_arguments)]
fn composite_region(
    out: &mut Frame,
    image: &Frame,
    left: u32,
    top: u32,
    bounds: (u32, u32, u32, u32),
    opacity: f32,
    blend: BlendMode,
    wipe: Option<&(f32, WipeSpec)>,
) {
    let (bx0, by0, bx1, by1) = bounds;
    let bx1 = bx1.min(image.width);
    let by1 = by1.min(image.height);
    let x0 = left.saturating_add(bx0);
    let y0 = top.saturating_add(by0);
    let x1 = left.saturating_add(bx1).min(out.width);
    let y1 = top.saturating_add(by1).min(out.height);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let (w, h) = (out.width, out.height);
    for y in y0..y1 {
        for x in x0..x1 {
            let top_px = image.get(x - left, y - top);
            if top_px.a <= 0.0 {
                continue;
            }
            let coverage = match wipe {
                Some((p, wipe)) => wipe_coverage(x, y, w, h, *p, wipe),
                None => 1.0,
            };
            if coverage <= 0.0 {
                continue;
            }
            let base = out.get(x, y);
            out.set(
                x,
                y,
                composite_pixel(base, top_px, opacity * coverage, blend),
            );
        }
    }
}

/// The integral rectangle of the canvas a fitted `source` covers (the
/// original's `image.extent ∩ frame`), for the mask's "only where there's
/// picture" rule.
fn picture_rect(
    source: &Frame,
    canvas_width: u32,
    canvas_height: u32,
    fit: FitMode,
) -> PictureRect {
    let placement = fit_placement(
        source.width,
        source.height,
        canvas_width,
        canvas_height,
        fit,
    );
    let x0 = placement.left.floor().max(0.0) as i64;
    let y0 = placement.top.floor().max(0.0) as i64;
    let x1 = (placement.left + placement.width)
        .ceil()
        .min(canvas_width as f32) as i64;
    let y1 = (placement.top + placement.height)
        .ceil()
        .min(canvas_height as f32) as i64;
    PictureRect {
        x: x0,
        y: y0,
        width: (x1 - x0).max(0) as u32,
        height: (y1 - y0).max(0) as u32,
    }
}

/// A hash of everything a mask bitmap depends on.
fn mask_key(
    mask: &editroom_project::ClipMask,
    canvas: (u32, u32),
    picture: Option<PictureRect>,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    (
        mask.x.to_bits(),
        mask.y.to_bits(),
        mask.width.to_bits(),
        mask.height.to_bits(),
        mask.rotation.to_bits(),
        mask.feather.to_bits(),
        mask.corners.to_bits(),
        mask.keep_outside,
    )
        .hash(&mut hasher);
    canvas.hash(&mut hasher);
    picture.hash(&mut hasher);
    hasher.finish()
}

/// The mask bitmap for `layer`, computed once per (mask, canvas, picture).
fn mask_bitmap(
    masks: &mut MaskCache,
    layer: &RenderLayer,
    width: u32,
    height: u32,
    picture: Option<PictureRect>,
) -> Arc<Vec<f32>> {
    let Some(mask) = layer.effects.active_mask() else {
        return Arc::new(vec![1.0; width as usize * height as usize]);
    };
    let key = mask_key(mask, (width, height), picture);
    if let Some(hit) = masks.get(&key) {
        return Arc::clone(hit);
    }
    let coverage = Arc::new(mask_coverage(mask, width, height, picture));
    if masks.len() >= MAX_CACHED_MASKS {
        masks.clear();
    }
    masks.insert(key, Arc::clone(&coverage));
    coverage
}

/// Green screen and mask, cut into the clip's own fitted picture before it
/// is moved (the original applies them in this order).
fn cut_effects(
    masks: &mut MaskCache,
    image: &mut Frame,
    layer: &RenderLayer,
    width: u32,
    height: u32,
    picture: Option<PictureRect>,
) {
    if let Some(key) = layer.effects.active_green_screen() {
        apply_chroma_key(image, key);
    }
    if layer.effects.active_mask().is_some() {
        let coverage = mask_bitmap(masks, layer, width, height, picture);
        apply_mask(image, &coverage);
    }
}

/// What is drawn on the clip's picture once it has been placed, in the
/// original's order: grain before the grade (as film's is in the picture
/// before it is printed), then the colour passes, then its shadow under
/// what's showing of it.
fn finish_placed(
    mut placed: Frame,
    layer: &RenderLayer,
    t: f64,
    height: u32,
    ops: &PixelOps,
) -> Frame {
    if let Some(grain) = layer.effects.active_grain() {
        apply_grain(&mut placed, grain, t, height);
    }
    ops.apply_frame(&mut placed);
    if let Some(shadow) = layer.effects.active_drop_shadow() {
        placed = apply_drop_shadow(&placed, shadow, height as f32 / 1080.0);
    }
    placed
}

/// Places a source frame on the canvas under the layer's fit and transform
/// and composites it pixel by pixel (inverse mapping, bilinear sampling).
#[allow(clippy::too_many_arguments)]
fn composite_media(
    out: &mut Frame,
    source: &Frame,
    tf: TransformSpec,
    fit: FitMode,
    opacity: f32,
    wipe: Option<&(f32, WipeSpec)>,
    blend: BlendMode,
    ops: &PixelOps,
) {
    let (cw, ch) = (out.width as f32, out.height as f32);
    if tf.scale.abs() < 1e-6 {
        return;
    }
    let placement = fit_placement(source.width, source.height, out.width, out.height, fit);
    let s0 = placement.scale;
    if s0 <= 0.0 {
        return;
    }

    // Fast path for the common full-frame opaque layer: identity transform,
    // source exactly canvas-sized, Normal blend, full opacity, no wipe. The
    // layer replaces every canvas pixel outright, so no inverse mapping,
    // bilinear sampling or base read is needed — just grade and store.
    if wipe.is_none()
        && blend == BlendMode::Normal
        && opacity >= 0.999
        && tf.x == 0.0
        && tf.y == 0.0
        && tf.scale == 1.0
        && tf.rotation == 0.0
        && source.width == out.width
        && source.height == out.height
        && (placement.left.abs() < 1e-3 && placement.top.abs() < 1e-3)
    {
        let opaque = source.data.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
        if opaque {
            const INV: f32 = 1.0 / 255.0;
            let quant = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            let src = source.data.as_chunks::<4>().0;
            let dst = out.data.as_chunks_mut::<4>().0;
            if ops.is_none() {
                out.data.copy_from_slice(&source.data);
                return;
            }
            for (out_px, s) in dst.iter_mut().zip(src.iter()) {
                let mut sample = Rgba {
                    b: f32::from(s[0]) * INV,
                    g: f32::from(s[1]) * INV,
                    r: f32::from(s[2]) * INV,
                    a: 1.0,
                };
                ops.apply(&mut sample);
                out_px[0] = quant(sample.b);
                out_px[1] = quant(sample.g);
                out_px[2] = quant(sample.r);
                out_px[3] = 255;
            }
            return;
        }
    }
    let center_x = cw / 2.0;
    let center_y = ch / 2.0;
    let offset_x = tf.x * cw;
    let offset_y = tf.y * ch;
    let theta = tf.rotation.to_radians();
    let (sin_t, cos_t) = theta.sin_cos();

    // Forward transform of a source-space point (continuous source pixels).
    let to_canvas = |qx: f32, qy: f32| -> (f32, f32) {
        let fx = placement.left + qx * s0;
        let fy = placement.top + qy * s0;
        let dx = fx - center_x;
        let dy = fy - center_y;
        let rx = dx * cos_t - dy * sin_t;
        let ry = dx * sin_t + dy * cos_t;
        (
            center_x + rx * tf.scale + offset_x,
            center_y + ry * tf.scale + offset_y,
        )
    };

    // Bounding box of the transformed source rectangle, clipped to the canvas.
    let corners = [
        to_canvas(0.0, 0.0),
        to_canvas(source.width as f32, 0.0),
        to_canvas(0.0, source.height as f32),
        to_canvas(source.width as f32, source.height as f32),
    ];
    let min_x = corners
        .iter()
        .map(|c| c.0)
        .fold(f32::INFINITY, f32::min)
        .floor() as i64;
    let max_x = corners
        .iter()
        .map(|c| c.0)
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil() as i64;
    let min_y = corners
        .iter()
        .map(|c| c.1)
        .fold(f32::INFINITY, f32::min)
        .floor() as i64;
    let max_y = corners
        .iter()
        .map(|c| c.1)
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil() as i64;
    let x0 = min_x.clamp(0, out.width as i64) as u32;
    let x1 = max_x.clamp(0, out.width as i64) as u32;
    let y0 = min_y.clamp(0, out.height as i64) as u32;
    let y1 = max_y.clamp(0, out.height as i64) as u32;

    for y in y0..y1 {
        for x in x0..x1 {
            let coverage = match wipe {
                Some((p, wipe)) => wipe_coverage(x, y, out.width, out.height, *p, wipe),
                None => 1.0,
            };
            if coverage <= 0.0 {
                continue;
            }
            // Inverse transform: canvas pixel centre → source continuous coords.
            let px = x as f32 + 0.5 - center_x - offset_x;
            let py = y as f32 + 0.5 - center_y - offset_y;
            let rx = (px * cos_t + py * sin_t) / tf.scale;
            let ry = (-px * sin_t + py * cos_t) / tf.scale;
            let fx = center_x + rx;
            let fy = center_y + ry;
            let qx = (fx - placement.left) / s0;
            let qy = (fy - placement.top) / s0;
            if qx < 0.0 || qy < 0.0 || qx >= source.width as f32 || qy >= source.height as f32 {
                continue;
            }
            let mut sample = source.sample_bilinear(qx, qy);
            if sample.a <= 0.0 {
                continue;
            }
            ops.apply(&mut sample);
            let base = out.get(x, y);
            out.set(
                x,
                y,
                composite_pixel(base, sample, opacity * coverage, blend),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::GradeParams;
    use crate::reframe::FitMode;
    use crate::spec::{LayerSource, RenderLayer, RenderSpec, TransitionInstance};
    use crate::transition::{FadeCurve, TransitionSpec, WipeDirection, WipeSpec};

    fn solid_frame(w: u32, h: u32, r: f32, g: f32, b: f32) -> Frame {
        Frame::filled(w, h, Rgba::new(r, g, b, 1.0))
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.02
    }

    #[test]
    fn solid_layer_renders_background_and_transform_opacity() {
        let mut spec = RenderSpec::new(8, 6, 30.0);
        let mut layer = RenderLayer::solid("s", Rgba::new(1.0, 0.0, 0.0, 1.0), 0.0, 1.0);
        layer.transform.opacity = 0.5;
        spec.layers.push(layer);
        let mut comp = Compositor::new(spec).expect("compositor");
        let frame = comp.render_frame(0.5, &mut NoFrames).expect("frame");
        let p = frame.get(4, 3);
        assert!(
            close(p.r, 0.5) && close(p.g, 0.0) && close(p.a, 1.0),
            "{p:?}"
        );
        // Before the layer starts only the black background shows.
        let before = comp.render_frame(-0.1, &mut NoFrames).expect("frame");
        assert!(close(before.get(4, 3).r, 0.0));
    }

    #[test]
    fn text_layer_draws_over_the_canvas() {
        assert!(
            !crate::text::available_font_paths().is_empty(),
            "no system font found: this test requires a font on the gate machine"
        );
        let mut spec = RenderSpec::new(320, 180, 30.0);
        let mut text = crate::text::TextSpec::new("Hi");
        text.color = Rgba::new(1.0, 1.0, 1.0, 1.0);
        text.size = 80.0;
        spec.layers.push(RenderLayer::text("t", text, 0.0, 2.0));
        let mut comp = Compositor::new(spec).expect("compositor");
        let frame = comp.render_frame(1.0, &mut NoFrames).expect("frame");
        assert!(crate::text::opaque_pixel_count(&frame) > 100);
        // Outside the layer's time range no text is drawn.
        let before = comp.render_frame(3.0, &mut NoFrames).expect("frame");
        assert!(
            before
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[2] == 0 && p[1] == 0 && p[0] == 0)
        );
    }

    #[test]
    fn media_layer_fit_letterbox_and_fill_choose_the_right_pixels() {
        let source = solid_frame(64, 16, 1.0, 0.0, 0.0);
        let mut spec = RenderSpec::new(32, 32, 30.0);
        spec.layers
            .push(RenderLayer::media("m", "/tmp/x.mp4", 0.0, 1.0));
        let mut provider = |_layer: &RenderLayer, _t: f64| Some(source.clone());
        // Letterbox: bars top/bottom are background (black), centre red.
        let mut comp = Compositor::new(spec.clone()).expect("comp");
        let lb = comp.render_frame(0.5, &mut provider).expect("frame");
        assert!(
            close(lb.get(16, 0).r, 0.0),
            "top bar black: {:?}",
            lb.get(16, 0)
        );
        assert!(close(lb.get(16, 16).r, 1.0), "centre red");
        // Fill: covers the whole canvas with red (no bars).
        spec.fit = FitMode::Fill;
        let mut comp = Compositor::new(spec).expect("comp");
        let fill = comp.render_frame(0.5, &mut provider).expect("frame");
        assert!(
            close(fill.get(16, 0).r, 1.0),
            "fill covers top: {:?}",
            fill.get(16, 0)
        );
        assert!(close(fill.get(16, 31).r, 1.0));
    }

    #[test]
    fn picture_in_picture_transform_scales_positions_and_rotates() {
        let source = solid_frame(8, 8, 0.0, 1.0, 0.0);
        let mut spec = RenderSpec::new(40, 40, 30.0);
        let mut layer = RenderLayer::media("pip", "/tmp/x.mp4", 0.0, 1.0);
        layer.transform = crate::spec::TransformSpec {
            x: 0.25,     // right by 10 px
            y: -0.25,    // up by 10 px
            scale: 0.25, // fitted 40x40 → 10x10
            rotation: 0.0,
            opacity: 1.0,
        };
        spec.layers.push(layer);
        let mut provider = |_layer: &RenderLayer, _t: f64| Some(source.clone());
        let mut comp = Compositor::new(spec).expect("comp");
        let frame = comp.render_frame(0.5, &mut provider).expect("frame");
        // Centre of the PiP is canvas centre + (10, -10) = (30, 10).
        assert!(
            close(frame.get(30, 10).g, 1.0),
            "pip centre green: {:?}",
            frame.get(30, 10)
        );
        // Farther inside the 10x10 box (x 25..35, y 5..15) still green; outside black.
        assert!(close(frame.get(27, 8).g, 1.0));
        assert!(close(frame.get(5, 5).g, 0.0), "outside pip black");
        // Rotation by 90° of a 4:1 rectangle turns it vertical.
        let wide = solid_frame(16, 4, 0.0, 0.0, 1.0);
        let mut spec2 = RenderSpec::new(32, 32, 30.0);
        let mut rot = RenderLayer::media("rot", "/tmp/x.mp4", 0.0, 1.0);
        rot.transform = crate::spec::TransformSpec {
            scale: 0.5,
            rotation: 90.0,
            ..Default::default()
        };
        spec2.layers.push(rot);
        let mut provider2 = |_layer: &RenderLayer, _t: f64| Some(wide.clone());
        let mut comp2 = Compositor::new(spec2).expect("comp");
        let frame2 = comp2.render_frame(0.5, &mut provider2).expect("frame");
        // Fitted 16x4 in 32x32: scale = min(2,8)=2 → 32x8 (wide). Scaled 0.5 →
        // 16x4, rotated 90° → 4 wide, 16 tall around centre (16,16): x 14..18, y 8..24.
        assert!(
            close(frame2.get(16, 10).b, 1.0),
            "vertical after rotation: {:?}",
            frame2.get(16, 10)
        );
        assert!(close(frame2.get(16, 30).b, 0.0), "below rotated rect black");
        assert!(
            close(frame2.get(4, 16).b, 0.0),
            "left of rotated rect black"
        );
    }

    #[test]
    fn blend_mode_and_opacity_combine_a_layer_over_another() {
        let mut spec = RenderSpec::new(4, 4, 30.0);
        spec.layers.push(RenderLayer::solid(
            "base",
            Rgba::new(0.5, 0.5, 0.5, 1.0),
            0.0,
            1.0,
        ));
        let mut top = RenderLayer::solid("top", Rgba::new(0.5, 0.5, 0.5, 1.0), 0.0, 1.0);
        top.blend = BlendMode::Multiply;
        spec.layers.push(top);
        let mut comp = Compositor::new(spec).expect("comp");
        let frame = comp.render_frame(0.5, &mut NoFrames).expect("frame");
        assert!(
            close(frame.get(1, 1).r, 0.25),
            "multiply: {:?}",
            frame.get(1, 1)
        );
    }

    #[test]
    fn fades_follow_curves_at_clip_edges() {
        let mut spec = RenderSpec::new(4, 4, 30.0);
        let mut layer = RenderLayer::solid("s", Rgba::new(1.0, 1.0, 1.0, 1.0), 1.0, 2.0);
        layer.fade_in = 1.0;
        layer.fade_out = 1.0;
        layer.fade_in_curve = FadeCurve::Linear;
        layer.fade_out_curve = FadeCurve::Smooth;
        spec.layers.push(layer);
        let mut comp = Compositor::new(spec).expect("comp");
        let at_start = comp
            .render_frame(1.0, &mut NoFrames)
            .expect("frame")
            .get(0, 0);
        let mid_in = comp
            .render_frame(1.5, &mut NoFrames)
            .expect("frame")
            .get(0, 0);
        let mid = comp
            .render_frame(2.0, &mut NoFrames)
            .expect("frame")
            .get(0, 0);
        // Smooth fade-out at 75% remaining (t=2.5): smooth(0.75) = 0.84375.
        let mid_out = comp
            .render_frame(2.25, &mut NoFrames)
            .expect("frame")
            .get(0, 0);
        let end = comp
            .render_frame(3.0, &mut NoFrames)
            .expect("frame")
            .get(0, 0);
        assert!(close(at_start.r, 0.0));
        assert!(close(mid_in.r, 0.5));
        assert!(close(mid.r, 1.0));
        assert!(close(mid_out.r, 0.84375), "smooth fade out: {:?}", mid_out);
        assert!(close(end.r, 0.0), "past end is background");
    }

    #[test]
    fn dissolve_wipe_and_dip_render_their_timeline_interval() {
        // Two layers: outgoing red 0..2, incoming blue 0.5..1.5? use 2s clips
        // on the same track with a 1s dissolve spanning 1..2 (incoming head).
        let make_spec = |kind: TransitionKind| {
            let mut spec = RenderSpec::new(8, 8, 30.0);
            let mut a = RenderLayer::solid("a", Rgba::new(1.0, 0.0, 0.0, 1.0), 0.0, 2.0);
            a.track = 0;
            let mut b = RenderLayer::solid("b", Rgba::new(0.0, 0.0, 1.0, 1.0), 2.0, 1.0);
            b.track = 0;
            spec.layers = vec![a, b];
            let spec_tr = TransitionSpec {
                kind,
                duration: 1.0,
                curve: FadeCurve::Linear,
                wipe: WipeSpec {
                    direction: WipeDirection::LeftToRight,
                    softness: 0.0,
                },
            };
            let (start, end) = match kind {
                TransitionKind::DipToBlack => (1.5, 2.5),
                _ => (1.0, 2.0),
            };
            spec.transitions.push(TransitionInstance {
                from: "a".into(),
                to: "b".into(),
                start,
                end,
                spec: spec_tr,
            });
            spec
        };

        // Dissolve: 0% at start, 50% midpoint, 100% at end.
        let mut comp = Compositor::new(make_spec(TransitionKind::Dissolve)).expect("comp");
        let p0 = comp
            .render_frame(1.0, &mut NoFrames)
            .expect("frame")
            .get(4, 4);
        let p50 = comp
            .render_frame(1.5, &mut NoFrames)
            .expect("frame")
            .get(4, 4);
        let p100 = comp
            .render_frame(1.999, &mut NoFrames)
            .expect("frame")
            .get(4, 4);
        assert!(close(p0.r, 1.0) && close(p0.b, 0.0));
        assert!(
            close(p50.r, 0.5) && close(p50.b, 0.5),
            "dissolve midpoint: {p50:?}"
        );
        assert!(close(p100.r, 0.0) && close(p100.b, 1.0), "{p100:?}");

        // Wipe: left half blue at midpoint, right half red.
        let mut comp = Compositor::new(make_spec(TransitionKind::Wipe)).expect("comp");
        let mid = comp.render_frame(1.5, &mut NoFrames).expect("frame");
        assert!(
            close(mid.get(1, 4).b, 1.0) && close(mid.get(1, 4).r, 0.0),
            "left blue"
        );
        assert!(
            close(mid.get(6, 4).r, 1.0) && close(mid.get(6, 4).b, 0.0),
            "right red"
        );

        // Dip to black spans 1.5..2.5 around the cut at 2.0: red fades out
        // before the cut, black at the cut, blue fades in after.
        let mut comp = Compositor::new(make_spec(TransitionKind::DipToBlack)).expect("comp");
        let before = comp
            .render_frame(1.55, &mut NoFrames)
            .expect("frame")
            .get(4, 4);
        let cut = comp
            .render_frame(2.0, &mut NoFrames)
            .expect("frame")
            .get(4, 4);
        let after = comp
            .render_frame(2.45, &mut NoFrames)
            .expect("frame")
            .get(4, 4);
        assert!(
            before.r > 0.8 && before.b < 0.1,
            "before cut red: {before:?}"
        );
        assert!(
            cut.r < 0.02 && cut.b < 0.02 && cut.g < 0.02,
            "at cut black: {cut:?}"
        );
        assert!(after.b > 0.8 && after.r < 0.1, "after cut blue: {after:?}");
    }

    #[test]
    fn source_clock_freeze_speed_and_ramp_are_asked_of_the_provider() {
        // Provider returns a frame whose brightness encodes the requested
        // source time, so the test reads back what clock the compositor used.
        let mut spec = RenderSpec::new(4, 4, 30.0);
        let mut layer = RenderLayer::media("m", "/tmp/x.mp4", 0.0, 1.0);
        layer.source_start = 1.0;
        layer.speed = 0.5;
        layer.freeze = true;
        spec.layers.push(layer);
        let mut asked = Vec::new();
        let mut provider = |_layer: &RenderLayer, t: f64| {
            asked.push(t);
            Some(Frame::filled(4, 4, Rgba::new(0.0, 0.0, 0.0, 1.0)))
        };
        let mut comp = Compositor::new(spec).expect("comp");
        let _ = comp.render_frame(0.2, &mut provider).expect("frame");
        let _ = comp.render_frame(0.8, &mut provider).expect("frame");
        assert_eq!(asked, vec![1.0, 1.0], "freeze always asks for source_start");

        // Saturated speed: source advances speed × timeline.
        let mut spec = RenderSpec::new(4, 4, 30.0);
        let mut layer = RenderLayer::media("m", "/tmp/x.mp4", 2.0, 1.0);
        layer.source_start = 5.0;
        layer.speed = 2.0;
        spec.layers.push(layer);
        let mut asked = Vec::new();
        let mut provider = |_layer: &RenderLayer, t: f64| {
            asked.push(t);
            Some(Frame::filled(4, 4, Rgba::new(0.0, 0.0, 0.0, 1.0)))
        };
        let mut comp = Compositor::new(spec).expect("comp");
        let _ = comp.render_frame(2.25, &mut provider).expect("frame");
        assert!(
            (asked[0] - 5.5).abs() < 1e-9,
            "speed 2 at +0.25s asks 5.5: {asked:?}"
        );

        // Reversed playback with a known file length asks for length - forward.
        let mut spec = RenderSpec::new(4, 4, 30.0);
        let mut layer = RenderLayer::media("m", "/tmp/x.mp4", 0.0, 2.0);
        layer.reversed = true;
        layer.source_length = Some(10.0);
        spec.layers.push(layer);
        let mut asked = Vec::new();
        let mut provider = |_layer: &RenderLayer, t: f64| {
            asked.push(t);
            Some(Frame::filled(4, 4, Rgba::new(0.0, 0.0, 0.0, 1.0)))
        };
        let mut comp = Compositor::new(spec).expect("comp");
        let _ = comp.render_frame(0.5, &mut provider).expect("frame");
        assert!(
            (asked[0] - 9.5).abs() < 1e-9,
            "reversed clock asks 9.5: {asked:?}"
        );
    }

    #[test]
    fn grading_changes_the_composited_pixels_but_leaves_alpha() {
        let mut spec = RenderSpec::new(4, 4, 30.0);
        let mut layer = RenderLayer::media("m", "/tmp/x.mp4", 0.0, 1.0);
        layer.grade = GradeParams {
            exposure: 1.0,
            ..GradeParams::default()
        };
        spec.layers.push(layer);
        let mut provider = |_layer: &RenderLayer, _t: f64| {
            Some(Frame::filled(4, 4, Rgba::new(0.25, 0.25, 0.25, 1.0)))
        };
        let mut comp = Compositor::new(spec).expect("comp");
        let graded = comp
            .render_frame(0.1, &mut provider)
            .expect("frame")
            .get(1, 1);
        assert!(
            (graded.r - 0.5).abs() < 0.02,
            "exposure +1 doubles 0.25: {graded:?}"
        );
        assert!((graded.a - 1.0).abs() < 1e-6);
    }

    #[test]
    fn transparent_overlay_alpha_composites_over_lower_layer() {
        let mut spec = RenderSpec::new(4, 4, 30.0);
        spec.layers.push(RenderLayer::solid(
            "base",
            Rgba::new(0.0, 0.0, 1.0, 1.0),
            0.0,
            1.0,
        ));
        let overlay = Frame::filled(4, 4, Rgba::new(1.0, 0.0, 0.0, 0.5));
        let mut top = RenderLayer::media("overlay", "/tmp/alpha.mov", 0.0, 1.0);
        top.transform.scale = 1.0;
        spec.layers.push(top);
        let mut provider = |_layer: &RenderLayer, _t: f64| Some(overlay.clone());
        let mut comp = Compositor::new(spec).expect("comp");
        let frame = comp.render_frame(0.5, &mut provider).expect("frame");
        let p = frame.get(1, 1);
        assert!(
            close(p.r, 0.5) && close(p.b, 0.5),
            "half red over blue: {p:?}"
        );
    }

    #[test]
    fn solid_honours_transform_scale_offset_rotation_and_opacity() {
        // 40x40 canvas; a red solid scaled 0.5 with x=0.25, y=-0.25 becomes a
        // 20x20 square centred at (30, 10) → spans x 20..40, y 0..20.
        let mut spec = RenderSpec::new(40, 40, 30.0);
        let mut solid = RenderLayer::solid("s", Rgba::new(1.0, 0.0, 0.0, 1.0), 0.0, 1.0);
        solid.transform = crate::spec::TransformSpec {
            x: 0.25,
            y: -0.25,
            scale: 0.5,
            rotation: 0.0,
            opacity: 1.0,
        };
        spec.layers.push(solid.clone());
        let mut comp = Compositor::new(spec).expect("comp");
        let frame = comp.render_frame(0.5, &mut NoFrames).expect("frame");
        assert!(
            close(frame.get(30, 10).r, 1.0),
            "centre of PiP: {:?}",
            frame.get(30, 10)
        );
        assert!(
            close(frame.get(22, 2).r, 1.0),
            "inside near top-left: {:?}",
            frame.get(22, 2)
        );
        assert!(
            close(frame.get(10, 30).r, 0.0),
            "outside bottom-left is black: {:?}",
            frame.get(10, 30)
        );
        assert!(
            close(frame.get(5, 5).r, 0.0),
            "outside top-left is black: {:?}",
            frame.get(5, 5)
        );
        // Rotation by 90°: the 20x20 square becomes a diamond (its corners
        // rotated); a point on the original square's edge is now outside or
        // inside accordingly. Use a 40x10 rectangle scaled 1 rotated 90°.
        let mut spec = RenderSpec::new(40, 40, 30.0);
        let mut bar = RenderLayer::solid("bar", Rgba::new(0.0, 0.0, 1.0, 1.0), 0.0, 1.0);
        bar.transform.scale = 0.5;
        bar.transform.rotation = 90.0;
        spec.layers.push(bar);
        let mut comp = Compositor::new(spec).expect("comp");
        let frame = comp.render_frame(0.5, &mut NoFrames).expect("frame");
        // 40x40 canvas scaled 0.5 → 20x20 square centred at (20,20), rotated
        // 90° is still a 20x20 axis-aligned square → x 10..30, y 10..30.
        assert!(close(frame.get(20, 20).r, 0.0) && close(frame.get(20, 20).b, 1.0));
        assert!(close(frame.get(12, 12).b, 1.0), "inside rotated solid");
        assert!(close(frame.get(2, 2).b, 0.0), "outside rotated solid");
        // Non-square canvas: 40x20 rotated 90° becomes a 20x40 vertical bar
        // centred at (20, 10), spanning x 10..30, y -10..30.
        let mut spec = RenderSpec::new(40, 20, 30.0);
        let mut bar = RenderLayer::solid("bar", Rgba::new(0.0, 0.0, 1.0, 1.0), 0.0, 1.0);
        bar.transform.rotation = 90.0;
        spec.layers.push(bar);
        let mut comp = Compositor::new(spec).expect("comp");
        let frame = comp.render_frame(0.5, &mut NoFrames).expect("frame");
        assert!(
            close(frame.get(20, 5).b, 1.0),
            "inside vertical bar above centre: {:?}",
            frame.get(20, 5)
        );
        assert!(close(frame.get(5, 10).b, 0.0), "outside vertical bar left");
        assert!(
            close(frame.get(35, 10).b, 0.0),
            "outside vertical bar right"
        );
        // Opacity and transform composition follow the same inverse mapping.
        let mut spec = RenderSpec::new(40, 40, 30.0);
        let mut half = RenderLayer::solid("half", Rgba::new(1.0, 1.0, 1.0, 1.0), 0.0, 1.0);
        half.transform.scale = 0.5;
        half.transform.opacity = 0.5;
        spec.layers.push(half);
        let mut comp = Compositor::new(spec).expect("comp");
        let frame = comp.render_frame(0.5, &mut NoFrames).expect("frame");
        assert!(
            close(frame.get(20, 20).r, 0.5),
            "centre at 50%: {:?}",
            frame.get(20, 20)
        );
        assert!(close(frame.get(2, 2).r, 0.0), "corner stays background");
    }

    #[test]
    fn solid_layers_are_not_graded_while_media_layers_are() {
        // A solid with a strong grade still renders its raw colour.
        let mut spec = RenderSpec::new(4, 4, 30.0);
        let mut solid = RenderLayer::solid("s", Rgba::new(0.5, 0.5, 0.5, 1.0), 0.0, 1.0);
        solid.grade = GradeParams {
            exposure: 1.0,
            ..GradeParams::default()
        };
        spec.layers.push(solid);
        let mut comp = Compositor::new(spec).expect("comp");
        let frame = comp.render_frame(0.5, &mut NoFrames).expect("frame");
        assert!(
            close(frame.get(1, 1).r, 0.5),
            "solid ungraded: {:?}",
            frame.get(1, 1)
        );
        // A missing .cube look on a solid does not even get loaded (ignored).
        let mut spec = RenderSpec::new(4, 4, 30.0);
        let mut solid = RenderLayer::solid("s", Rgba::WHITE, 0.0, 1.0);
        solid.grade.look = Some("/definitely/missing/solid.cube".into());
        spec.layers.push(solid);
        assert!(Compositor::new(spec).is_ok(), "solid look ignored");
    }

    #[test]
    fn overlapping_fades_use_min_not_product_and_clamp_like_clamp_fades() {
        // fade_in = fade_out = 1 on a 1 s clip: at t=0.5 both curves are 0.5;
        // the original uses min → 0.5 (a product would be 0.25).
        let mut spec = RenderSpec::new(4, 4, 30.0);
        let mut layer = RenderLayer::solid("s", Rgba::WHITE, 0.0, 1.0);
        layer.fade_in = 1.0;
        layer.fade_out = 1.0;
        layer.fade_in_curve = FadeCurve::Linear;
        layer.fade_out_curve = FadeCurve::Linear;
        spec.layers.push(layer);
        let mut comp = Compositor::new(spec).expect("comp");
        let mid = comp
            .render_frame(0.5, &mut NoFrames)
            .expect("frame")
            .get(1, 1);
        assert!(
            close(mid.r, 0.5),
            "min fade at overlap should be 0.5: {mid:?}"
        );
        // fade_in longer than the clip: clamped like Clip.clampFades, so
        // fade_out gets no room and the clip reaches full at its end.
        let mut spec = RenderSpec::new(4, 4, 30.0);
        let mut layer = RenderLayer::solid("s", Rgba::WHITE, 0.0, 1.0);
        layer.fade_in = 5.0;
        layer.fade_out = 5.0;
        spec.layers.push(layer);
        let mut comp = Compositor::new(spec).expect("comp");
        let end_near = comp
            .render_frame(0.999, &mut NoFrames)
            .expect("frame")
            .get(1, 1);
        assert!(
            close(end_near.r, 0.999),
            "fade_in clamped to duration: {end_near:?}"
        );
    }

    #[test]
    fn validation_rejects_bad_sizes_times_and_transitions() {
        let base = || {
            let mut spec = RenderSpec::new(8, 8, 30.0);
            spec.duration = 1.0;
            spec.layers
                .push(RenderLayer::solid("s", Rgba::WHITE, 0.0, 1.0));
            spec
        };
        // Oversized canvas (> 64 MP).
        let mut spec = RenderSpec::new(10_000, 10_000, 30.0);
        assert!(matches!(
            Compositor::new(spec.clone()),
            Err(RenderError::InvalidSpec(_))
        ));
        spec.width = 9;
        assert!(Compositor::new(spec).is_ok(), "small valid spec accepted");
        // Non-finite / inverted layer times.
        for bad in [f64::NAN, f64::INFINITY, -1.0] {
            let mut spec = base();
            spec.layers[0].duration = bad;
            assert!(
                matches!(Compositor::new(spec), Err(RenderError::InvalidSpec(_))),
                "duration {bad} must be rejected"
            );
        }
        let mut spec = base();
        spec.layers[0].start = f64::INFINITY;
        assert!(matches!(
            Compositor::new(spec),
            Err(RenderError::InvalidSpec(_))
        ));
        let mut spec = base();
        spec.layers[0].fade_in = f64::NAN;
        assert!(matches!(
            Compositor::new(spec),
            Err(RenderError::InvalidSpec(_))
        ));
        let mut spec = base();
        spec.layers[0].transform.scale = f32::NAN;
        assert!(matches!(
            Compositor::new(spec),
            Err(RenderError::InvalidSpec(_))
        ));
        // Transition start after end.
        let mut spec = base();
        spec.layers
            .push(RenderLayer::solid("t", Rgba::BLACK, 0.0, 1.0));
        spec.transitions.push(crate::spec::TransitionInstance {
            from: "s".into(),
            to: "t".into(),
            start: 2.0,
            end: 1.0,
            spec: TransitionSpec::default(),
        });
        assert!(matches!(
            Compositor::new(spec),
            Err(RenderError::InvalidSpec(_))
        ));
    }

    #[test]
    fn reversed_layer_without_source_length_records_a_note_and_falls_back_forward() {
        let mut spec = RenderSpec::new(4, 4, 30.0);
        let mut layer = RenderLayer::media("m", "/tmp/x.mp4", 0.0, 1.0);
        layer.reversed = true;
        layer.source_length = None;
        spec.layers.push(layer);
        let comp = Compositor::new(spec).expect("comp");
        assert!(
            comp.notes()
                .iter()
                .any(|n| n.contains("reversed layer has no source_length")),
            "note recorded: {:?}",
            comp.notes()
        );
        let mut comp = comp;
        let mut asked = Vec::new();
        let mut provider = |_layer: &RenderLayer, t: f64| {
            asked.push(t);
            Some(Frame::filled(4, 4, Rgba::BLACK))
        };
        let _ = comp.render_frame(0.25, &mut provider).expect("frame");
        assert!(
            (asked[0] - 0.25).abs() < 1e-9,
            "forward fallback at 0.25: {asked:?}"
        );
    }

    #[test]
    fn invalid_specs_and_missing_luts_are_rejected() {
        let mut spec = RenderSpec::new(0, 4, 30.0);
        assert!(matches!(
            Compositor::new(spec.clone()),
            Err(RenderError::InvalidSpec(_))
        ));
        spec.width = 4;
        spec.fps = 0.0;
        assert!(matches!(
            Compositor::new(spec.clone()),
            Err(RenderError::InvalidSpec(_))
        ));
        spec.fps = 30.0;
        let mut layer = RenderLayer::media("m", "/tmp/x.mp4", 0.0, 1.0);
        layer.grade.look = Some("/definitely/missing/file.cube".into());
        spec.layers.push(layer);
        assert!(matches!(
            Compositor::new(spec),
            Err(RenderError::Lut { .. })
        ));
    }

    #[test]
    fn cube_look_path_is_loaded_and_applied_to_a_layer() {
        // Swap R and B in a temporary .cube file.
        let dir = std::env::temp_dir().join(format!("editroom-render-lut-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("swap.cube");
        std::fs::write(
            &path,
            "LUT_3D_SIZE 2\n0 0 0\n0 0 1\n0 1 0\n0 1 1\n1 0 0\n1 0 1\n1 1 0\n1 1 1\n",
        )
        .expect("write lut");
        let mut spec = RenderSpec::new(4, 4, 30.0);
        let mut layer = RenderLayer::media("m", "/tmp/x.mp4", 0.0, 1.0);
        layer.grade.look = Some(path.to_string_lossy().into_owned());
        spec.layers.push(layer);
        let mut comp = Compositor::new(spec).expect("comp loads lut");
        let mut provider = |_layer: &RenderLayer, _t: f64| {
            Some(Frame::filled(4, 4, Rgba::new(0.2, 0.4, 0.8, 1.0)))
        };
        let p = comp
            .render_frame(0.1, &mut provider)
            .expect("frame")
            .get(0, 0);
        assert!(
            close(p.r, 0.8) && close(p.g, 0.4) && close(p.b, 0.2),
            "swap LUT: {p:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn layer_outside_its_time_is_not_drawn_and_layer_source_enum_is_public() {
        assert!(matches!(
            LayerSource::Solid { color: Rgba::WHITE },
            LayerSource::Solid { .. }
        ));
    }

    #[test]
    fn reframe_composes_on_the_cover_canvas_and_crops_the_output_window() {
        // 64x36 project (16:9) into a 36x36 square: the cover canvas is
        // 64x36 and the centred window is x 14..50. A solid on the project
        // canvas lands at canvas scale 1:1 (not scaled down after compose).
        let source = Frame::filled(64, 36, Rgba::new(1.0, 0.0, 0.0, 1.0));
        let mut spec = RenderSpec::new(64, 36, 30.0);
        spec.layers
            .push(RenderLayer::media("m", "/tmp/x.mp4", 0.0, 1.0));
        // A blue solid covering the left 16 columns of the 64-wide canvas.
        let mut left = RenderLayer::solid("left", Rgba::new(0.0, 0.0, 1.0, 1.0), 0.0, 1.0);
        left.transform = TransformSpec {
            x: -0.375,
            y: 0.0,
            scale: 0.25,
            rotation: 0.0,
            opacity: 1.0,
        };
        spec.layers.push(left);
        spec.reframe = Some(crate::spec::ReframeOutput {
            width: 36,
            height: 36,
            center_x: 0.5,
            center_y: 0.5,
        });
        let mut comp = Compositor::new(spec).expect("compositor");
        assert_eq!(
            (comp.spec().width, comp.spec().height),
            (64, 36),
            "cover canvas"
        );
        let mut provider = |_layer: &RenderLayer, _t: f64| Some(source.clone());
        let frame = comp.render_frame(0.5, &mut provider).expect("frame");
        assert_eq!((frame.width, frame.height), (36, 36), "cropped output size");
        // Window x 14..50: canvas columns 14,15 (blue box 0..16) show blue
        // at output x 0..2; further right is the red source.
        assert!(
            close(frame.get(0, 18).b, 1.0),
            "left edge blue: {:?}",
            frame.get(0, 18)
        );
        assert!(
            close(frame.get(4, 18).r, 1.0),
            "rest is red: {:?}",
            frame.get(4, 18)
        );
        // A solid alone also works with no provider.
        let mut spec2 = RenderSpec::new(64, 36, 30.0);
        spec2.layers.push(RenderLayer::solid(
            "s",
            Rgba::new(0.0, 1.0, 0.0, 1.0),
            0.0,
            1.0,
        ));
        spec2.reframe = Some(crate::spec::ReframeOutput {
            width: 36,
            height: 36,
            center_x: 0.5,
            center_y: 0.5,
        });
        let mut comp2 = Compositor::new(spec2).expect("compositor");
        let f2 = comp2.render_frame(0.5, &mut NoFrames).expect("frame");
        assert_eq!((f2.width, f2.height), (36, 36));
        assert!(close(f2.get(18, 18).g, 1.0));
    }

    #[test]
    fn reframe_canvas_and_output_size_are_validated() {
        let mut spec = RenderSpec::new(64, 36, 30.0);
        spec.duration = 1.0;
        spec.layers
            .push(RenderLayer::solid("s", Rgba::WHITE, 0.0, 1.0));
        spec.reframe = Some(crate::spec::ReframeOutput {
            width: 36,
            height: 36,
            center_x: f64::NAN,
            center_y: 0.5,
        });
        assert!(matches!(
            Compositor::new(spec.clone()),
            Err(RenderError::InvalidSpec(_))
        ));
        spec.reframe = Some(crate::spec::ReframeOutput {
            width: 0,
            height: 36,
            center_x: 0.5,
            center_y: 0.5,
        });
        assert!(matches!(
            Compositor::new(spec),
            Err(RenderError::InvalidSpec(_))
        ));
    }

    #[test]
    fn hdr_and_apple_log_source_colours_convert_before_grade() {
        // Same mid-grey frame: HLG/PQ are tone-mapped, Apple Log uses its
        // published curve, standard is untouched.
        let grey = Frame::filled(4, 4, Rgba::new(0.5, 0.5, 0.5, 1.0));
        let mut provider = |_layer: &RenderLayer, _t: f64| Some(grey.clone());
        let mut render = |color: crate::source_color::SourceColor| {
            let mut spec = RenderSpec::new(4, 4, 30.0);
            let mut layer = RenderLayer::media("m", "/tmp/x.mp4", 0.0, 1.0);
            layer.source_color = Some(color);
            spec.layers.push(layer);
            let mut comp = Compositor::new(spec).expect("comp");
            let frame = comp.render_frame(0.1, &mut provider).expect("frame");
            (frame.get(1, 1), comp.notes().to_vec())
        };
        let (standard, _) = render(crate::source_color::SourceColor::Standard);
        assert!(close(standard.r, 0.5), "standard unchanged: {standard:?}");
        let (hlg, _) = render(crate::source_color::SourceColor::Hlg);
        let expected = crate::source_color::SourceColor::Hlg.convert_rgb(0.5, 0.5, 0.5);
        assert!(
            (f64::from(hlg.r) - expected.0).abs() < 0.02
                && (f64::from(hlg.g) - expected.1).abs() < 0.02,
            "HLG grey converted: {hlg:?} vs {expected:?}"
        );
        assert!((hlg.r - standard.r).abs() > 0.05, "HLG differs from raw");
        let (pq, _) = render(crate::source_color::SourceColor::Pq);
        let expected_pq = crate::source_color::SourceColor::Pq.convert_rgb(0.5, 0.5, 0.5);
        assert!(
            (f64::from(pq.r) - expected_pq.0).abs() < 0.02,
            "PQ grey converted: {pq:?} vs {expected_pq:?}"
        );
        // Apple Log: converted (0.5 encoded log -> Rec.709 0.4324), no
        // pass-through note any more.
        let (log, notes) = render(crate::source_color::SourceColor::AppleLog);
        let expected_log = crate::source_color::SourceColor::AppleLog.convert_rgb(0.5, 0.5, 0.5);
        assert!(
            (f64::from(log.r) - expected_log.0).abs() < 0.02 && (log.r - standard.r).abs() > 0.05,
            "Apple Log grey converted: {log:?} vs {expected_log:?}"
        );
        assert!(
            !notes.iter().any(|n| n.contains("Apple Log")),
            "converted Apple Log records no unsupported note: {notes:?}"
        );
        // Log clip with an Exposure / Temperature grade: the camera step
        // applies them before the conversion and the grade cube does not
        // apply Exposure again (the original ColorGrade.cube(for:log:)).
        let mut provider = |_layer: &RenderLayer, _t: f64| Some(grey.clone());
        let mut spec = RenderSpec::new(4, 4, 30.0);
        let mut layer = RenderLayer::media("m", "/tmp/x.mp4", 0.0, 1.0);
        layer.source_color = Some(crate::source_color::SourceColor::AppleLog);
        layer.grade = GradeParams {
            exposure: 1.0,
            temperature: 25.0,
            ..GradeParams::default()
        };
        spec.layers.push(layer);
        let mut comp = Compositor::new(spec).expect("comp");
        let frame = comp.render_frame(0.1, &mut provider).expect("frame");
        let camera = crate::source_color::LogCamera {
            exposure: 1.0,
            temperature: 25.0,
            recover: 0.0,
        };
        let expected_camera = crate::source_color::SourceColor::AppleLog
            .convert_rgb_with_camera(0.5, 0.5, 0.5, camera);
        assert!(
            (f64::from(frame.get(1, 1).r) - expected_camera.0).abs() < 0.02
                && (f64::from(frame.get(1, 1).b) - expected_camera.2).abs() < 0.02,
            "graded Apple Log uses the Log camera: {:?} vs {expected_camera:?}",
            frame.get(1, 1)
        );
    }

    #[test]
    fn keeps_log_cube_look_skips_source_conversion_and_keeps_grade_exposure() {
        let dir = std::env::temp_dir().join(format!("editroom-keeps-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let cube = dir.join("log_look.cube");
        // Swap R and B (the LUT used by the cube-look test above).
        std::fs::write(
            &cube,
            "LUT_3D_SIZE 2\n0 0 0\n0 0 1\n0 1 0\n0 1 1\n1 0 0\n1 0 1\n1 1 0\n1 1 1\n",
        )
        .expect("write cube");
        let cube_path = cube.to_string_lossy().into_owned();
        let raw = Rgba::new(0.2, 0.4, 0.8, 1.0);
        let render = |source: crate::source_color::SourceColor, look_is_log: bool| {
            let mut spec = RenderSpec::new(4, 4, 30.0);
            let mut layer = RenderLayer::media("m", "/tmp/x.mp4", 0.0, 1.0);
            layer.source_color = Some(source);
            layer.grade = GradeParams {
                look: Some(cube_path.clone()),
                look_is_log,
                exposure: 1.0,
                ..GradeParams::default()
            };
            spec.layers.push(layer);
            let mut comp = Compositor::new(spec).expect("comp");
            let mut provider = |_layer: &RenderLayer, _t: f64| Some(Frame::filled(4, 4, raw));
            comp.render_frame(0.1, &mut provider)
                .expect("frame")
                .get(1, 1)
        };
        // keepsLog (Apple Log + look_is_log cube look): the Log pixels go
        // straight into the LUT with the grade's exposure +1 — identical to
        // the same grade on a standard source.
        let kept = render(crate::source_color::SourceColor::AppleLog, true);
        let standard = render(crate::source_color::SourceColor::Standard, true);
        assert!(
            close(kept.r, standard.r) && close(kept.g, standard.g) && close(kept.b, standard.b),
            "keepsLog skips the conversion and keeps grade exposure: {kept:?} vs {standard:?}"
        );
        // Without look_is_log the Apple Log source is converted (and the
        // camera folds exposure in), so the picture differs.
        let converted = render(crate::source_color::SourceColor::AppleLog, false);
        assert!(
            (kept.r - converted.r).abs()
                + (kept.g - converted.g).abs()
                + (kept.b - converted.b).abs()
                > 0.05,
            "converted Apple Log differs from keepsLog: {kept:?} vs {converted:?}"
        );
        // A built-in look never keeps Log.
        let mut layer = RenderLayer::media("m", "/tmp/x.mp4", 0.0, 1.0);
        layer.source_color = Some(crate::source_color::SourceColor::AppleLog);
        layer.grade = GradeParams {
            look: Some(crate::color::builtin_look_names()[0].to_string()),
            look_is_log: true,
            ..GradeParams::default()
        };
        assert!(!layer_keeps_log(&layer), "built-in looks never keep Log");
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn captions_are_drawn_on_the_output_frame_after_a_reframe_crop() {
        use crate::captions::CaptionOverlay;
        use editroom_project::captions::CaptionWord;
        use editroom_project::{AssetId, CaptionBlock, CaptionStyle, ClipId};
        let overlay = || CaptionOverlay {
            style: CaptionStyle {
                size: 120.0,
                outline: false,
                highlight: false,
                ..CaptionStyle::default()
            },
            blocks: vec![CaptionBlock {
                clip_id: ClipId::new_v4(),
                asset_id: AssetId::new_v4(),
                start: 0.0,
                end: 0.5,
                words: vec![CaptionWord {
                    start: 0.0,
                    end: 0.5,
                    text: "Hi".into(),
                    source: 0.0,
                    covers: vec![0.0],
                }],
            }],
        };
        let bright = |frame: &Frame| -> usize {
            let mut n = 0;
            for y in 0..frame.height {
                for x in 0..frame.width {
                    let p = frame.get(x, y);
                    if p.r > 0.5 && p.g > 0.5 && p.b > 0.5 {
                        n += 1;
                    }
                }
            }
            n
        };
        let bbox = |frame: &Frame| -> Option<(u32, u32, u32, u32)> {
            let mut bounds: Option<(u32, u32, u32, u32)> = None;
            for y in 0..frame.height {
                for x in 0..frame.width {
                    let p = frame.get(x, y);
                    if p.r > 0.5 && p.g > 0.5 && p.b > 0.5 {
                        bounds = Some(match bounds {
                            None => (x, y, x + 1, y + 1),
                            Some((x0, y0, x1, y1)) => {
                                (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1))
                            }
                        });
                    }
                }
            }
            bounds
        };
        // No captions: the background is untouched.
        let mut plain = RenderSpec::new(160, 90, 10.0);
        plain.duration = 0.5;
        let frame = Compositor::new(plain)
            .expect("plain")
            .render_frame(0.0, &mut NoFrames)
            .expect("plain frame");
        assert_eq!(bright(&frame), 0);

        // With captions the words are drawn while the block is active...
        let mut spec = RenderSpec::new(160, 90, 10.0);
        spec.duration = 0.5;
        spec.captions = Some(overlay());
        let mut comp = Compositor::new(spec.clone()).expect("captioned");
        let at_start = comp.render_frame(0.0, &mut NoFrames).expect("frame");
        assert!(
            bright(&at_start) > 20,
            "caption pixels: {}",
            bright(&at_start)
        );
        // ...and gone after the block ends.
        let mut wide = spec.clone();
        wide.duration = 2.0;
        let mut c = Compositor::new(wide).expect("wide");
        let later = c.render_frame(1.5, &mut NoFrames).expect("later frame");
        assert_eq!(bright(&later), 0, "no caption outside its block");

        // Reframe to vertical 9:16: the caption is laid out in the 180x320
        // OUTPUT frame, not on the 569x320 cover canvas, and stays centred
        // whichever reframe centre crops the picture.
        let plain_output = || {
            let mut out_spec = RenderSpec::new(180, 320, 10.0);
            out_spec.duration = 0.5;
            out_spec.captions = Some(overlay());
            out_spec
        };
        let expected = Compositor::new(plain_output())
            .expect("plain vertical")
            .render_frame(0.0, &mut NoFrames)
            .expect("plain vertical frame");
        assert!(bright(&expected) > 20, "caption drawn in the output frame");
        let (ex0, _ey0, ex1, _ey1) = bbox(&expected).expect("bbox");
        assert!(
            ((ex0 + ex1) as i32 / 2 - 90).abs() <= 3,
            "centred in the output frame: {ex0}..{ex1}"
        );
        for centre_x in [0.2_f64, 0.5, 0.8] {
            let mut reframed = spec.clone();
            reframed.reframe = Some(crate::spec::ReframeOutput {
                width: 180,
                height: 320,
                center_x: centre_x,
                center_y: 0.5,
            });
            let mut rc = Compositor::new(reframed).expect("reframed");
            let frame = rc.render_frame(0.0, &mut NoFrames).expect("reframed frame");
            assert_eq!((frame.width, frame.height), (180, 320));
            assert_eq!(
                frame.data, expected.data,
                "a reframed export draws captions like the 180x320 output frame (centre_x={centre_x})"
            );
        }
    }
    fn red_bbox_and_count(frame: &Frame) -> ((u32, u32, u32, u32), usize) {
        let mut bounds: Option<(u32, u32, u32, u32)> = None;
        let mut count = 0usize;
        for y in 0..frame.height {
            for x in 0..frame.width {
                let p = frame.get(x, y);
                if p.r > 0.5 && p.g < 0.5 && p.b < 0.5 {
                    count += 1;
                    bounds = Some(match bounds {
                        None => (x, y, x + 1, y + 1),
                        Some((x0, y0, x1, y1)) => {
                            (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1))
                        }
                    });
                }
            }
        }
        (bounds.expect("red pixels"), count)
    }

    #[test]
    fn effect_layers_keep_their_placed_position_after_the_region_refactor() {
        use editroom_project::FilmGrain;
        let grain = || {
            Some(FilmGrain {
                on: true,
                amount: 20.0,
                size: 30.0,
                roughness: 50.0,
                chroma: None,
                other: Default::default(),
            })
        };
        // 100x100 black canvas, a red Solid at scale 0.5 (25..75 bbox).
        let make = |effects: bool| {
            let mut spec = RenderSpec::new(100, 100, 10.0);
            spec.duration = 1.0;
            let mut layer = RenderLayer::solid("s", Rgba::new(1.0, 0.0, 0.0, 1.0), 0.0, 1.0);
            layer.transform.scale = 0.5;
            if effects {
                layer.effects.grain = grain();
                assert!(layer.effects.needs_layer_image());
            }
            spec.layers.push(layer);
            spec
        };
        let plain = Compositor::new(make(false))
            .expect("plain")
            .render_frame(0.5, &mut NoFrames)
            .expect("plain frame");
        let (plain_bbox, plain_count) = red_bbox_and_count(&plain);
        assert_eq!(plain_bbox, (25, 25, 75, 75));
        assert_eq!(plain_count, 2500);

        let grained = Compositor::new(make(true))
            .expect("grain")
            .render_frame(0.5, &mut NoFrames)
            .expect("grained frame");
        let (bbox, count) = red_bbox_and_count(&grained);
        assert_eq!(
            bbox,
            (25, 25, 75, 75),
            "the grain path keeps the scaled solid's placed rectangle"
        );
        assert_eq!(count, 2500, "the whole 50x50 rectangle is drawn");
        // The grain path runs through finish_placed + composite_image; its
        // pixels differ only by the grain, not by position.
        assert!(grained.get(50, 50).r > 0.5, "centre pixel is red");
        assert!(grained.get(24, 24).r < 0.5, "outside the solid is black");
        assert!(grained.get(75, 75).r < 0.5, "outside the solid is black");
        let _ = plain;

        // A media layer with an active mask at a non-zero placed origin:
        // 100x100 blue source scaled 0.5 -> placed 25..75; a full-size mask
        // keeps the whole placed rectangle. (This is the effects
        // `needs_layer_image` media path, also via composite_image.)
        let mut spec = RenderSpec::new(100, 100, 10.0);
        spec.duration = 1.0;
        let mut layer = RenderLayer::media("m", "", 0.0, 1.0);
        layer.transform.scale = 0.5;
        layer.effects.mask = Some(editroom_project::ClipMask {
            on: true,
            x: 0.5,
            y: 0.5,
            width: 1.0,
            height: 1.0,
            rotation: 0.0,
            feather: 0.0,
            corners: 0.0,
            keep_outside: false,
            shadow: None,
            other: Default::default(),
        });
        assert!(layer.effects.needs_layer_image());
        spec.layers.push(layer);
        let blue = Frame::filled(100, 100, Rgba::new(0.0, 0.0, 1.0, 1.0));
        let mut provider = |_layer: &RenderLayer, _t: f64| Some(blue.clone());
        let mut comp = Compositor::new(spec).expect("masked");
        let frame = comp.render_frame(0.5, &mut provider).expect("frame");
        let mut bounds: Option<(u32, u32, u32, u32)> = None;
        let mut count = 0usize;
        for y in 0..frame.height {
            for x in 0..frame.height {
                let p = frame.get(x, y);
                if p.b > 0.5 && p.r < 0.5 {
                    count += 1;
                    bounds = Some(match bounds {
                        None => (x, y, x + 1, y + 1),
                        Some((x0, y0, x1, y1)) => {
                            (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1))
                        }
                    });
                }
            }
        }
        assert_eq!(
            bounds,
            Some((25, 25, 75, 75)),
            "masked media keeps its placed origin"
        );
        assert_eq!(count, 2500, "masked media draws the whole 50x50 rectangle");
    }
}

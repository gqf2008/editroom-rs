//! Adapter from `editroom_project::Project` (the fields modelled today, plus
//! the unmodelled pass-through fields in each clip's `other` map, which carry
//! the original JSON for `grade`, `text`, `transform`, `blend`,
//! `transitionIn`, `freeze`, `ramp`, `reversed`, `color` and the fade
//! curves) into this crate's [`RenderSpec`].
//!
//! The core's eventual `render_plan` can construct a `RenderSpec` directly;
//! this adapter keeps the compositor usable with today's project model and
//! maps the original's transition span rules (`Project.transitionSpan`,
//! `Project.swift:1135–1156`) so dissolves borrow head/tail room exactly as
//! the original does.

use serde_json::Value;

use crate::blend::BlendMode;
use crate::color::{GradeParams, WheelPoint};
use crate::error::{RenderError, Result};
use crate::frame::Rgba;
use crate::reframe::FitMode;
use crate::source::SpeedRamp;
use crate::source_color::SourceColor;
use crate::spec::{
    ClipEffects, LayerSource, RenderLayer, RenderSpec, TransformSpec, TransitionInstance,
    validate_render_spec,
};
use crate::text::{TextAlign, TextOutline, TextShadow, TextSpec};
use crate::transition::{FadeCurve, TransitionKind, TransitionSpec, WipeDirection, WipeSpec};

use editroom_project::{Clip, ClipKind, Project};

/// Builds a [`RenderSpec`] from a project. Never fails for missing unmodelled
/// fields: they fall back to the original's defaults; invalid enum spellings
/// in `other` are reported as [`RenderError::InvalidSpec`].
pub fn render_spec_from_project(project: &Project) -> Result<RenderSpec> {
    if project.width == 0 || project.height == 0 {
        return Err(RenderError::InvalidSpec(format!(
            "project frame size is {}x{}",
            project.width, project.height
        )));
    }
    if !(project.fps > 0.0 && project.fps.is_finite()) {
        return Err(RenderError::InvalidSpec(format!(
            "project fps is {}",
            project.fps
        )));
    }
    let mut spec = RenderSpec::new(project.width, project.height, project.fps);
    spec.duration = 0.0;
    let fps = project.fps;
    let frame = 1.0 / fps;

    // Video tracks bottom-up (index 0 is V1). Hidden tracks are skipped, as
    // the original's compositor does not show them.
    for (track_index, track) in project.video_tracks.iter().enumerate() {
        if track.hidden {
            continue;
        }
        let mut clips: Vec<&Clip> = project
            .clips
            .iter()
            .filter(|c| c.track_id == track.id && c.kind != ClipKind::Audio)
            .collect();
        clips.sort_by(|a, b| a.start.total_cmp(&b.start).then_with(|| a.id.cmp(&b.id)));
        for clip in &clips {
            spec.layers
                .push(layer_from_clip(project, clip, track_index as u32)?);
        }
        // Transitions: each clip's `transitionIn` against the clip touching its start.
        for (i, b) in clips.iter().enumerate() {
            let Some(transition) = parse_transition_in(b)? else {
                continue;
            };
            let previous = clips
                .iter()
                .take(i)
                .rev()
                .find(|a| (a.end() - b.start).abs() <= 0.5 / fps);
            let Some(a) = previous else { continue };
            let Some((start, end, _from_head)) = transition_span(project, a, b, &transition, frame)
            else {
                continue;
            };
            if end - start <= 1e-9 {
                continue;
            }
            spec.transitions.push(TransitionInstance {
                from: a.id.to_string(),
                to: b.id.to_string(),
                start,
                end,
                spec: transition,
            });
        }
    }
    validate_render_spec(&spec)?;
    Ok(spec)
}

fn layer_from_clip(project: &Project, clip: &Clip, track: u32) -> Result<RenderLayer> {
    let other = &clip.other;
    let asset = clip.asset_id.and_then(|id| project.asset(id));
    let source = match clip.kind {
        ClipKind::Audio => unreachable!("audio clips are filtered out"),
        ClipKind::Video | ClipKind::Image => {
            let path = asset.map(|a| a.url().to_string()).unwrap_or_default();
            LayerSource::Media { path }
        }
        ClipKind::Solid => {
            let c = clip.color;
            LayerSource::Solid {
                color: parse_color(other.get("color"))
                    .unwrap_or_else(|| Rgba::new(c.r as f32, c.g as f32, c.b as f32, c.a as f32)),
            }
        }
        ClipKind::Text => LayerSource::Text(match other.get("text") {
            Some(v) => parse_text(Some(v)),
            None => model_text(&clip.text),
        }),
    };
    let freeze = clip
        .freeze
        .or_else(|| other.get("freeze").and_then(Value::as_bool))
        .unwrap_or(false);
    let reversed = clip
        .reversed
        .or_else(|| other.get("reversed").and_then(Value::as_bool))
        .unwrap_or(false);
    let ramp = if clip.ramp.is_some() {
        clip.ramp.as_ref().map(|r| SpeedRamp {
            in_from: r.in_from,
            in_to: r.in_to,
            out_from: r.out_from,
            out_to: r.out_to,
            start_speed: r.start_speed,
            end_speed: r.end_speed,
        })
    } else {
        parse_ramp(other.get("ramp"))
    };
    // Titles have no grade, transform or blend in the original
    // (`TimelineCompositor.swift`: effects = video || image || solid, titles
    // have no effects and their placement is the TextStyle x/y).
    let is_title = clip.kind == ClipKind::Text;
    let grade = if is_title {
        GradeParams::default()
    } else {
        match &clip.grade {
            Some(g) => model_grade(g),
            None => parse_grade(other.get("grade")),
        }
    };
    let (transform, blend) = if is_title {
        (TransformSpec::default(), BlendMode::Normal)
    } else {
        if clip.transform.is_some() || clip.blend.is_some() {
            model_transform_and_blend(clip)
        } else {
            parse_transform_and_blend(other)
        }
    };
    // Zoom / X / Y animation comes from the typed transform; titles ignore
    // transforms entirely.
    let animation = if is_title {
        None
    } else {
        clip.transform
            .clone()
            .filter(|tf| tf.zoom.is_some() || tf.x_move.is_some() || tf.y_move.is_some())
    };
    let map_curve = |c: editroom_project::FadeCurve| match c {
        editroom_project::FadeCurve::Linear => FadeCurve::Linear,
        editroom_project::FadeCurve::EaseIn => FadeCurve::EaseIn,
        editroom_project::FadeCurve::EaseOut => FadeCurve::EaseOut,
        editroom_project::FadeCurve::Smooth => FadeCurve::Smooth,
    };
    let fade_in_curve = clip
        .fade_in_curve
        .map(map_curve)
        .or_else(|| {
            other
                .get("fadeInCurve")
                .and_then(Value::as_str)
                .and_then(FadeCurve::from_key)
        })
        .unwrap_or(FadeCurve::Linear);
    let fade_out_curve = clip
        .fade_out_curve
        .map(map_curve)
        .or_else(|| {
            other
                .get("fadeOutCurve")
                .and_then(Value::as_str)
                .and_then(FadeCurve::from_key)
        })
        .unwrap_or(FadeCurve::Linear);
    let source_length = if reversed {
        asset.map(|a| a.duration).filter(|d| *d > 0.0)
    } else {
        None
    };
    // An explicit source colour from the document's pass-through JSON;
    // an unknown spelling is ignored (treated as unspecified, so the
    // source-colour probe may fill it) rather than failing the whole render.
    let source_color = other
        .get("sourceColor")
        .and_then(Value::as_str)
        .and_then(SourceColor::from_key);
    let effects = clip_effects(clip);
    Ok(RenderLayer {
        id: clip.id.to_string(),
        track,
        start: clip.start,
        duration: clip.duration,
        source,
        source_start: clip.source_start,
        speed: clip.speed,
        ramp,
        freeze,
        reversed,
        source_length,
        source_color,
        grade,
        transform,
        animation,
        blend,
        effects,
        fit: None,
        // Clip.clampFades: fade_in <= duration, fade_out <= duration - fade_in.
        fade_in: clip.fade_in.clamp(0.0, clip.duration.max(0.0)),
        fade_out: clip.fade_out.clamp(
            0.0,
            (clip.duration - clip.fade_in.clamp(0.0, clip.duration.max(0.0))).max(0.0),
        ),
        fade_in_curve,
        fade_out_curve,
    })
}

/// The clip's effects as the compositor draws them (the original
/// `RenderLayer.init`, `TimelineCompositor.swift:79–89`): titles have none;
/// Hue/Saturation and Levels are for footage only; an effect that is
/// switched off is dropped, as is grain with no amount; the mask's own
/// shadow is cast before a separately added one.
fn clip_effects(clip: &Clip) -> ClipEffects {
    if clip.kind == ClipKind::Text {
        return ClipEffects::default();
    }
    let footage = matches!(clip.kind, ClipKind::Video | ClipKind::Image);
    let mask = clip.mask.clone().filter(|mask| mask.on);
    let drop_shadow = mask
        .as_ref()
        .and_then(|mask| mask.drop_shadow())
        .or_else(|| clip.drop_shadow.clone().filter(|shadow| shadow.on));
    ClipEffects {
        mask,
        green_screen: clip.green_screen.clone().filter(|key| key.on),
        grain: clip
            .grain
            .clone()
            .filter(|grain| grain.on && grain.amount > 0.0),
        hue_saturation: if footage {
            clip.hue_saturation
                .clone()
                .filter(|hs| hs.on && !hs.is_neutral())
        } else {
            None
        },
        levels: if footage {
            clip.levels
                .clone()
                .filter(|levels| levels.on && !levels.is_neutral())
        } else {
            None
        },
        drop_shadow,
    }
}

/// Parses an RGBA object `{r,g,b,a}` in 0...1.
fn parse_color(value: Option<&Value>) -> Option<Rgba> {
    let v = value?;
    let channel = |name: &str, default: f32| -> f32 {
        v.get(name)
            .and_then(Value::as_f64)
            .map(|x| x as f32)
            .unwrap_or(default)
    };
    Some(Rgba::new(
        channel("r", 0.0),
        channel("g", 0.0),
        channel("b", 0.0),
        channel("a", 1.0),
    ))
}

fn parse_wheel(value: Option<&Value>) -> WheelPoint {
    match value {
        Some(v) => WheelPoint {
            x: v.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32,
            y: v.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32,
        },
        None => WheelPoint::default(),
    }
}

/// Maps the project model's typed `ColorGrade` to the renderer's parameters.
fn model_grade(g: &editroom_project::ColorGrade) -> GradeParams {
    GradeParams {
        look: g.look.clone().filter(|s| !s.is_empty()),
        look_intensity: g.look_intensity as f32,
        exposure: g.exposure as f32,
        contrast: g.contrast as f32,
        saturation: g.saturation as f32,
        temperature: g.temperature as f32,
        tint: g.tint as f32,
        shadows: WheelPoint {
            x: g.shadows.x as f32,
            y: g.shadows.y as f32,
        },
        midtones: WheelPoint {
            x: g.midtones.x as f32,
            y: g.midtones.y as f32,
        },
        highlights: WheelPoint {
            x: g.highlights.x as f32,
            y: g.highlights.y as f32,
        },
        shadows_level: g.shadows_level as f32,
        midtones_level: g.midtones_level as f32,
        highlights_level: g.highlights_level as f32,
        off: g.off,
        look_is_log: g.look_is_log.unwrap_or(false),
    }
}

/// Maps the project model's typed `TextStyle` to the renderer's parameters.
fn model_text(t: &editroom_project::TextStyle) -> TextSpec {
    let mut spec = TextSpec {
        text: t.string.clone(),
        font_name: t.font_name.clone(),
        bold: t.bold,
        size: t.size as f32,
        color: Rgba::new(
            t.color.r as f32,
            t.color.g as f32,
            t.color.b as f32,
            t.color.a as f32,
        ),
        x: t.x as f32,
        y: t.y as f32,
        ..TextSpec::default()
    };
    if let Some(outline) = &t.outline
        && outline.on
        && outline.width > 0.0
    {
        spec.outline = Some(TextOutline {
            color: Rgba::new(
                outline.color.r as f32,
                outline.color.g as f32,
                outline.color.b as f32,
                outline.color.a as f32,
            ),
            width: outline.width as f32,
        });
    }
    if let Some(shadow) = &t.shadow
        && shadow.on
    {
        spec.shadow = Some(TextShadow {
            color: Rgba::new(
                shadow.color.r as f32,
                shadow.color.g as f32,
                shadow.color.b as f32,
                shadow.color.a as f32,
            ),
            opacity: shadow.opacity as f32,
            blur: shadow.blur as f32,
            distance: shadow.distance as f32,
            angle: shadow.angle.map(|a| a as f32),
        });
    }
    if let Some(tracking) = t.tracking {
        spec.tracking = tracking as f32;
    }
    if let Some(align) = t
        .other
        .get("align")
        .and_then(Value::as_str)
        .and_then(TextAlign::from_key)
    {
        spec.align = align;
    }
    if let Some(fp) = t.other.get("fontPath").and_then(Value::as_str)
        && !fp.is_empty()
    {
        spec.font_path = Some(std::path::PathBuf::from(fp));
    }
    spec
}

/// Builds the render transform and blend from the typed `Clip` fields (with
/// the legacy `other` fallback kept for callers that build a Clip by hand).
fn model_transform_and_blend(clip: &Clip) -> (TransformSpec, BlendMode) {
    let mut transform = TransformSpec::default();
    let mut blend = BlendMode::Normal;
    if let Some(tf) = &clip.transform {
        transform.scale = tf.scale as f32;
        transform.x = tf.x as f32;
        transform.y = tf.y as f32;
        if let Some(v) = tf.other.get("rotation").and_then(Value::as_f64) {
            transform.rotation = v as f32;
        }
        if let Some(v) = tf.other.get("opacity").and_then(Value::as_f64) {
            transform.opacity = (v as f32).clamp(0.0, 1.0);
        }
    }
    if let Some(b) = &clip.blend {
        if b.on {
            if let Some(mode) = BlendMode::from_key(&b.mode.key()) {
                blend = mode;
            }
            transform.opacity = ((b.opacity / 100.0) as f32).clamp(0.0, 1.0);
        }
    } else if !clip.other.is_empty() && clip.transform.is_none() {
        return parse_transform_and_blend(&clip.other);
    }
    (transform, blend)
}

/// Parses the original `ColorGrade` JSON (any missing key keeps its default).
pub fn parse_grade(value: Option<&Value>) -> GradeParams {
    let Some(v) = value else {
        return GradeParams::default();
    };
    let f = |key: &str, default: f32| -> f32 {
        v.get(key)
            .and_then(Value::as_f64)
            .map(|x| x as f32)
            .unwrap_or(default)
    };
    let look = match v.get("look") {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    };
    GradeParams {
        look,
        look_intensity: f("lookIntensity", 1.0),
        exposure: f("exposure", 0.0),
        contrast: f("contrast", 0.0),
        saturation: f("saturation", 0.0),
        temperature: f("temperature", 0.0),
        tint: f("tint", 0.0),
        shadows: parse_wheel(v.get("shadows")),
        midtones: parse_wheel(v.get("midtones")),
        highlights: parse_wheel(v.get("highlights")),
        shadows_level: f("shadowsLevel", 0.0),
        midtones_level: f("midtonesLevel", 0.0),
        highlights_level: f("highlightsLevel", 0.0),
        off: v.get("off").and_then(Value::as_bool).unwrap_or(false),
        look_is_log: v.get("lookIsLog").and_then(Value::as_bool).unwrap_or(false),
    }
}

/// Parses the original `TextStyle` JSON (plus an optional `align` and
/// `fontPath` extension used by this crate).
pub fn parse_text(value: Option<&Value>) -> TextSpec {
    let Some(v) = value else {
        return TextSpec::default();
    };
    let mut spec = TextSpec::default();
    if let Some(s) = v.get("string").and_then(Value::as_str) {
        spec.text = s.to_string();
    }
    if let Some(s) = v.get("fontName").and_then(Value::as_str) {
        spec.font_name = s.to_string();
    }
    if let Some(s) = v.get("fontPath").and_then(Value::as_str)
        && !s.is_empty()
    {
        spec.font_path = Some(std::path::PathBuf::from(s));
    }
    if let Some(b) = v.get("bold").and_then(Value::as_bool) {
        spec.bold = b;
    }
    if let Some(size) = v.get("size").and_then(Value::as_f64) {
        spec.size = size as f32;
    }
    if let Some(color) = parse_color(v.get("color")) {
        spec.color = color;
    }
    if let Some(x) = v.get("x").and_then(Value::as_f64) {
        spec.x = x as f32;
    }
    if let Some(y) = v.get("y").and_then(Value::as_f64) {
        spec.y = y as f32;
    }
    if let Some(align) = v
        .get("align")
        .and_then(Value::as_str)
        .and_then(TextAlign::from_key)
    {
        spec.align = align;
    }
    if let Some(tracking) = v.get("tracking").and_then(Value::as_f64) {
        spec.tracking = tracking as f32;
    }
    if let Some(outline) = v.get("outline") {
        let on = outline.get("on").and_then(Value::as_bool).unwrap_or(true);
        let width = outline.get("width").and_then(Value::as_f64).unwrap_or(6.0) as f32;
        if on && width > 0.0 {
            spec.outline = Some(TextOutline {
                color: parse_color(outline.get("color")).unwrap_or(Rgba::new(0.0, 0.0, 0.0, 1.0)),
                width,
            });
        }
    }
    if let Some(shadow) = v.get("shadow") {
        let on = shadow.get("on").and_then(Value::as_bool).unwrap_or(true);
        if on {
            spec.shadow = Some(TextShadow {
                color: parse_color(shadow.get("color")).unwrap_or(Rgba::new(0.0, 0.0, 0.0, 1.0)),
                opacity: shadow.get("opacity").and_then(Value::as_f64).unwrap_or(0.6) as f32,
                blur: shadow.get("blur").and_then(Value::as_f64).unwrap_or(14.0) as f32,
                distance: shadow
                    .get("distance")
                    .and_then(Value::as_f64)
                    .unwrap_or(5.0) as f32,
                angle: shadow
                    .get("angle")
                    .and_then(Value::as_f64)
                    .map(|a| a as f32),
            });
        }
    }
    spec
}

fn parse_ramp(value: Option<&Value>) -> Option<SpeedRamp> {
    let v = value?;
    if v.is_null() {
        return None;
    }
    let f = |key: &str| -> Option<f64> { v.get(key).and_then(Value::as_f64) };
    Some(SpeedRamp {
        in_from: f("inFrom")?,
        in_to: f("inTo")?,
        out_from: f("outFrom")?,
        out_to: f("outTo")?,
        start_speed: f("startSpeed")?,
        end_speed: f("endSpeed")?,
    })
}

fn parse_transform_and_blend(
    other: &std::collections::BTreeMap<String, Value>,
) -> (TransformSpec, BlendMode) {
    let mut transform = TransformSpec::default();
    if let Some(tf) = other.get("transform") {
        if let Some(v) = tf.get("scale").and_then(Value::as_f64) {
            transform.scale = v as f32;
        }
        if let Some(v) = tf.get("x").and_then(Value::as_f64) {
            transform.x = v as f32;
        }
        if let Some(v) = tf.get("y").and_then(Value::as_f64) {
            transform.y = v as f32;
        }
        if let Some(v) = tf.get("rotation").and_then(Value::as_f64) {
            transform.rotation = v as f32;
        }
        if let Some(v) = tf.get("opacity").and_then(Value::as_f64) {
            transform.opacity = (v as f32).clamp(0.0, 1.0);
        }
        // Keyframed ClipTransform fields (zoom / xMove / yMove) are not
        // modelled by TransformSpec; they are reported as unverified in
        // docs/evidence/p2/render/REPORT.md.
    }
    let mut blend = BlendMode::Normal;
    if let Some(b) = other.get("blend") {
        let on = b.get("on").and_then(Value::as_bool).unwrap_or(true);
        if on {
            if let Some(mode) = b
                .get("mode")
                .and_then(Value::as_str)
                .and_then(BlendMode::from_key)
            {
                blend = mode;
            }
            if let Some(opacity) = b.get("opacity").and_then(Value::as_f64) {
                transform.opacity = ((opacity / 100.0) as f32).clamp(0.0, 1.0);
            }
        }
    }
    (transform, blend)
}

/// Parses `transitionIn` into our spec, or `None` when absent/off.
fn parse_transition_in(clip: &Clip) -> Result<Option<TransitionSpec>> {
    let (kind, duration, extra): (TransitionKind, f64, Option<&Value>) =
        if let Some(tr) = &clip.transition_in {
            let kind = match tr.kind {
                editroom_project::TransitionKind::Dissolve => TransitionKind::Dissolve,
                editroom_project::TransitionKind::DipToBlack => TransitionKind::DipToBlack,
                editroom_project::TransitionKind::Wipe => TransitionKind::Wipe,
            };
            (
                kind,
                tr.duration,
                Some(&Value::Object(tr.other.clone().into_iter().collect())),
            )
        } else {
            let Some(v) = clip.other.get("transitionIn") else {
                return Ok(None);
            };
            if v.is_null() {
                return Ok(None);
            }
            let kind = match v.get("kind").and_then(Value::as_str) {
                Some(text) => TransitionKind::from_key(text).ok_or_else(|| {
                    RenderError::InvalidSpec(format!(
                        "clip {} has unknown transition kind {text:?}",
                        clip.id
                    ))
                })?,
                None => TransitionKind::Dissolve,
            };
            (
                kind,
                v.get("duration").and_then(Value::as_f64).unwrap_or(0.5),
                Some(v),
            )
        };
    let v = extra;
    // The original's wipe runs its reveal edge through a smoothstep
    // (`RenderLayer.wipe(at:)`: p·p·(3−2p)); dissolve and dip use raw
    // progress. An explicit `curve` overrides either.
    let default_curve = if kind == TransitionKind::Wipe {
        FadeCurve::Smooth
    } else {
        FadeCurve::Linear
    };
    let curve = v
        .and_then(|v| v.get("curve"))
        .and_then(Value::as_str)
        .and_then(FadeCurve::from_key)
        .unwrap_or(default_curve);
    let wipe = parse_wipe(v.and_then(|v| v.get("wipe")));
    Ok(Some(TransitionSpec {
        kind,
        duration,
        curve,
        wipe,
    }))
}

fn parse_wipe(value: Option<&Value>) -> WipeSpec {
    let mut wipe = WipeSpec::default();
    if let Some(v) = value {
        if let Some(dir) = v.get("direction").and_then(Value::as_str) {
            let norm: String = dir
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect();
            wipe.direction = match norm.as_str() {
                "righttoleft" | "right" | "rtl" => WipeDirection::RightToLeft,
                "toptobottom" | "top" | "down" | "ttb" => WipeDirection::TopToBottom,
                "bottomtotop" | "bottom" | "up" | "btt" => WipeDirection::BottomToTop,
                _ => WipeDirection::LeftToRight,
            };
        }
        if let Some(softness) = v.get("softness").and_then(Value::as_f64) {
            wipe.softness = (softness as f32).clamp(0.0, 0.95);
        }
    }
    wipe
}

fn plays_source(clip: &Clip) -> bool {
    clip.uses_source() && clip.other.get("freeze").and_then(Value::as_bool) != Some(true)
}

/// Unused media before a clip's in point, in timeline seconds.
fn head_room(clip: &Clip) -> f64 {
    if !plays_source(clip) {
        return f64::INFINITY;
    }
    if let Some(ramp) = parse_ramp(clip.other.get("ramp")) {
        let span = ramp.span(0.0, clip.source_start, clip.speed);
        return span.max(0.0);
    }
    if clip.speed > 1e-9 {
        clip.source_start / clip.speed
    } else {
        0.0
    }
}

/// Unused media after a clip's out point, in timeline seconds.
fn tail_room(project: &Project, clip: &Clip) -> f64 {
    if !plays_source(clip) {
        return f64::INFINITY;
    }
    let Some(asset) = clip.asset_id.and_then(|id| project.asset(id)) else {
        return f64::INFINITY;
    };
    let limit = asset.duration;
    if limit <= 0.0 {
        return f64::INFINITY;
    }
    let source_len = if let Some(ramp) = parse_ramp(clip.other.get("ramp")) {
        ramp.source_from(clip.source_start, clip.duration, clip.speed) - clip.source_start
    } else {
        clip.duration * clip.speed
    };
    let used_end = clip.source_start + source_len;
    if let Some(ramp) = parse_ramp(clip.other.get("ramp")) {
        ramp.span(used_end, limit, clip.speed).max(0.0)
    } else if clip.speed > 1e-9 {
        ((limit - used_end) / clip.speed).max(0.0)
    } else {
        0.0
    }
}

/// Maps the original `Project.transitionSpan` (`Project.swift:1135–1156`):
/// where the transition into `b` from `a` sits, and whether it borrows the
/// incoming clip's head (before the cut).
fn transition_span(
    project: &Project,
    a: &Clip,
    b: &Clip,
    transition: &TransitionSpec,
    frame: f64,
) -> Option<(f64, f64, bool)> {
    let cut = b.start;
    if transition.kind == TransitionKind::DipToBlack {
        let d = transition
            .duration
            .min(2.0 * a.duration)
            .min(2.0 * b.duration);
        return (d >= frame).then_some((cut - d / 2.0, cut + d / 2.0, false));
    }
    let want = transition.duration.min(a.duration).min(b.duration);
    let head = head_room(b);
    let tail = tail_room(project, a);
    if head >= want {
        return Some((cut - want, cut, true));
    }
    if tail >= want {
        return Some((cut, cut + want, false));
    }
    let d = head.max(tail);
    if d < frame {
        return None;
    }
    if head >= tail {
        Some((cut - d, cut, true))
    } else {
        Some((cut, cut + d, false))
    }
}

/// Helper the compositor uses for per-layer fit override fallback.
pub(crate) fn layer_fit(layer: &RenderLayer, spec_fit: FitMode) -> FitMode {
    layer.fit.unwrap_or(spec_fit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_project::{AssetId, ClipId, MediaAsset};

    fn base_project() -> (Project, ClipId) {
        let project = Project::new(320, 180, 30.0);
        let video_track = project.video_tracks[0].id;
        (project, video_track)
    }

    fn clip_on(
        track: ClipId,
        kind: ClipKind,
        start: f64,
        duration: f64,
        asset: Option<AssetId>,
    ) -> Clip {
        Clip {
            id: ClipId::new_v4(),
            track_id: track,
            kind,
            asset_id: asset,
            start,
            duration,
            source_start: 0.0,
            speed: 1.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            link_id: None,
            other: std::collections::BTreeMap::new(),
            ..Clip::default()
        }
    }

    #[test]
    fn adapter_maps_size_fps_layers_and_solid_colour() {
        let (mut project, track) = base_project();
        let mut solid = clip_on(track, ClipKind::Solid, 1.0, 2.0, None);
        solid.other.insert(
            "color".into(),
            serde_json::json!({"r":0.1,"g":0.2,"b":0.3,"a":1.0}),
        );
        let text = clip_on(track, ClipKind::Text, 0.0, 1.5, None);
        project.clips = vec![text.clone(), solid.clone()];
        let spec = render_spec_from_project(&project).expect("spec");
        assert_eq!((spec.width, spec.height), (320, 180));
        assert!((spec.fps - 30.0).abs() < 1e-9);
        assert_eq!(spec.layers.len(), 2);
        // Sorted by start on the track; ids are the clip UUIDs.
        assert_eq!(spec.layers[0].id, text.id.to_string());
        assert_eq!(spec.layers[1].id, solid.id.to_string());
        match &spec.layers[1].source {
            LayerSource::Solid { color } => {
                assert!((color.r - 0.1).abs() < 1e-5 && (color.b - 0.3).abs() < 1e-5);
            }
            other => panic!("expected solid, got {other:?}"),
        }
        assert!(matches!(&spec.layers[0].source, LayerSource::Text(_)));
    }

    #[test]
    fn adapter_parses_grade_transform_blend_ramp_and_freeze_from_other() {
        let (mut project, track) = base_project();
        let asset = MediaAsset {
            id: ClipId::new_v4(),
            path: "/tmp/clip-a.mp4".into(),
            relative_path: None,
            playable_path: None,
            name: "clip-a".into(),
            kind: editroom_project::MediaKind::Video,
            duration: 10.0,
            width: 1920,
            height: 1080,
            fps: 30.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        };
        project.assets.push(asset.clone());
        let mut clip = clip_on(track, ClipKind::Video, 0.0, 2.0, Some(asset.id));
        clip.source_start = 1.0;
        clip.speed = 2.0;
        clip.fade_in = 0.25;
        clip.fade_out = 0.5;
        clip.other.insert(
            "grade".into(),
            serde_json::json!({
                "look":"Film print","lookIntensity":0.8,"exposure":0.5,"contrast":10,
                "saturation":5,"temperature":-3,"tint":2,
                "shadows":{"x":0.1,"y":-0.2},"midtones":{"x":0,"y":0},"highlights":{"x":-0.3,"y":0.4},
                "shadowsLevel":10,"midtonesLevel":0,"highlightsLevel":-20,"off":false
            }),
        );
        clip.other.insert(
            "transform".into(),
            serde_json::json!({"scale":0.5,"x":0.25,"y":-0.1,"rotation":15}),
        );
        clip.other.insert(
            "blend".into(),
            serde_json::json!({"on":true,"mode":"screen","opacity":75}),
        );
        clip.other.insert(
            "ramp".into(),
            serde_json::json!({"inFrom":0,"inTo":1,"outFrom":3,"outTo":4,"startSpeed":0.5,"endSpeed":2}),
        );
        clip.other
            .insert("fadeInCurve".into(), serde_json::json!("easeIn"));
        clip.other
            .insert("fadeOutCurve".into(), serde_json::json!("smooth"));
        clip.other
            .insert("reversed".into(), serde_json::json!(true));
        project.clips.push(clip);

        let spec = render_spec_from_project(&project).expect("spec");
        let layer = &spec.layers[0];
        assert_eq!(
            layer.source,
            LayerSource::Media {
                path: "/tmp/clip-a.mp4".into()
            }
        );
        assert_eq!((layer.source_start, layer.speed), (1.0, 2.0));
        assert_eq!(layer.grade.look.as_deref(), Some("Film print"));
        assert!((layer.grade.look_intensity - 0.8).abs() < 1e-6);
        assert!((layer.grade.exposure - 0.5).abs() < 1e-6);
        assert!(
            (layer.grade.shadows.x - 0.1).abs() < 1e-6
                && (layer.grade.shadows.y + 0.2).abs() < 1e-6
        );
        assert!((layer.grade.highlights_level + 20.0).abs() < 1e-6);
        assert!((layer.transform.scale - 0.5).abs() < 1e-6);
        assert!((layer.transform.x - 0.25).abs() < 1e-6);
        assert!((layer.transform.rotation - 15.0).abs() < 1e-6);
        assert!((layer.transform.opacity - 0.75).abs() < 1e-6);
        assert_eq!(layer.blend, BlendMode::Screen);
        let ramp = layer.ramp.expect("ramp parsed");
        assert_eq!(ramp.start_speed, 0.5);
        assert_eq!(ramp.end_speed, 2.0);
        assert_eq!(layer.fade_in_curve, FadeCurve::EaseIn);
        assert_eq!(layer.fade_out_curve, FadeCurve::Smooth);
        assert!(layer.reversed);
        assert_eq!(layer.source_length, Some(10.0));
        assert_eq!(layer.fade_in, 0.25);
        assert_eq!(layer.fade_out, 0.5);
    }

    #[test]
    fn adapter_parses_source_color_and_tolerates_unknown_spellings() {
        let mut project = Project::new(320, 180, 30.0);
        let video_track = project.video_tracks[0].id;
        let mut clip = clip_on(video_track, ClipKind::Video, 0.0, 1.0, None);
        clip.other
            .insert("sourceColor".into(), serde_json::json!("hlg"));
        project.clips = vec![clip];
        let spec = render_spec_from_project(&project).expect("spec");
        assert_eq!(
            spec.layers[0].source_color,
            Some(crate::source_color::SourceColor::Hlg)
        );
        // An unknown spelling is tolerated as unspecified (None) so the
        // probe can still fill it.
        project.clips[0]
            .other
            .insert("sourceColor".into(), serde_json::json!("not-a-colour"));
        let spec = render_spec_from_project(&project).expect("unknown spelling tolerated");
        assert_eq!(spec.layers[0].source_color, None);
    }

    #[test]
    fn adapter_parses_text_style_and_outline_shadow() {
        let (mut project, track) = base_project();
        let mut title = clip_on(track, ClipKind::Text, 0.5, 2.0, None);
        title.other.insert(
            "text".into(),
            serde_json::json!({
                "string":"Hello 你好","fontName":"Helvetica","bold":true,"size":80,
                "color":{"r":1,"g":0.9,"b":0.8,"a":1},"x":0.4,"y":0.3,
                "outline":{"on":true,"color":{"r":0,"g":0,"b":0,"a":1},"width":8},
                "shadow":{"on":true,"color":{"r":0,"g":0,"b":0,"a":1},"opacity":0.5,"blur":10,"distance":4,"angle":90},
                "tracking":5
            }),
        );
        // Blend/transform on a title are ignored (original: titles have no
        // effects/transform; only the text placement applies).
        title.other.insert(
            "blend".into(),
            serde_json::json!({"on":true,"mode":"screen","opacity":40}),
        );
        title.other.insert(
            "transform".into(),
            serde_json::json!({"scale":0.5,"x":0.2,"y":-0.2}),
        );
        project.clips.push(title);
        let spec = render_spec_from_project(&project).expect("spec");
        assert_eq!(
            spec.layers[0].blend,
            BlendMode::Normal,
            "title ignores blend"
        );
        assert_eq!(
            spec.layers[0].transform,
            TransformSpec::default(),
            "title ignores transform"
        );
        match &spec.layers[0].source {
            LayerSource::Text(text) => {
                assert_eq!(text.text, "Hello 你好");
                assert_eq!(text.size, 80.0);
                assert_eq!(text.x, 0.4);
                assert_eq!(text.y, 0.3);
                assert!((text.color.g - 0.9).abs() < 1e-5);
                let outline = text.outline.as_ref().expect("outline");
                assert_eq!(outline.width, 8.0);
                let shadow = text.shadow.as_ref().expect("shadow");
                assert_eq!(shadow.angle, Some(90.0));
                assert_eq!(shadow.distance, 4.0);
                assert_eq!(text.tracking, 5.0);
            }
            other => panic!("expected text layer, got {other:?}"),
        }
    }

    #[test]
    fn transition_spans_follow_original_head_tail_and_dip_rules() {
        let (mut project, track) = base_project();
        let asset_a = MediaAsset {
            id: ClipId::new_v4(),
            path: "/tmp/a.mp4".into(),
            relative_path: None,
            playable_path: None,
            name: "a".into(),
            kind: editroom_project::MediaKind::Video,
            duration: 2.0,
            width: 320,
            height: 180,
            fps: 30.0,
            has_audio: false,
            bookmark: None,
            other: Default::default(),
        };
        let asset_b = MediaAsset {
            id: ClipId::new_v4(),
            path: "/tmp/b.mp4".into(),
            relative_path: None,
            playable_path: None,
            name: "b".into(),
            kind: editroom_project::MediaKind::Video,
            duration: 4.0,
            width: 320,
            height: 180,
            fps: 30.0,
            has_audio: false,
            bookmark: None,
            other: Default::default(),
        };
        project.assets = vec![asset_a.clone(), asset_b.clone()];
        let a = clip_on(track, ClipKind::Video, 0.0, 2.0, Some(asset_a.id));
        let mut b = clip_on(track, ClipKind::Video, 2.0, 1.0, Some(asset_b.id));
        // b has 2 s of unused head (sourceStart 2 at speed 1) → dissolve borrows head.
        b.source_start = 2.0;
        b.other.insert(
            "transitionIn".into(),
            serde_json::json!({"kind":"dissolve","duration":0.5}),
        );
        project.clips = vec![a.clone(), b.clone()];
        let spec = render_spec_from_project(&project).expect("spec");
        assert_eq!(spec.transitions.len(), 1);
        let tr = &spec.transitions[0];
        assert_eq!(tr.from, a.id.to_string());
        assert_eq!(tr.to, b.id.to_string());
        assert!((tr.start - 1.5).abs() < 1e-9 && (tr.end - 2.0).abs() < 1e-9);
        assert_eq!(tr.spec.kind, TransitionKind::Dissolve);

        // Dip to black sits across the cut: 2.0 ± 0.5.
        project.clips[1].other.insert(
            "transitionIn".into(),
            serde_json::json!({"kind":"dipToBlack","duration":1.0,"curve":"easeIn"}),
        );
        let spec = render_spec_from_project(&project).expect("spec");
        let tr = &spec.transitions[0];
        assert!((tr.start - 1.5).abs() < 1e-9 && (tr.end - 2.5).abs() < 1e-9);
        assert_eq!(tr.spec.kind, TransitionKind::DipToBlack);
        assert_eq!(tr.spec.curve, FadeCurve::EaseIn);

        // Wipe with direction/softness parsed from other.
        project.clips[1].other.insert(
            "transitionIn".into(),
            serde_json::json!({"kind":"wipe","duration":0.5,"wipe":{"direction":"bottomToTop","softness":0.1}}),
        );
        let spec = render_spec_from_project(&project).expect("spec");
        let tr = &spec.transitions[0];
        assert_eq!(tr.spec.kind, TransitionKind::Wipe);
        assert_eq!(tr.spec.wipe.direction, WipeDirection::BottomToTop);
        assert!((tr.spec.wipe.softness - 0.1).abs() < 1e-6);
        assert_eq!(
            tr.spec.curve,
            FadeCurve::Smooth,
            "original wipe smoothstep default"
        );
    }

    #[test]
    fn hidden_tracks_and_audio_clips_are_skipped_and_bad_transition_kind_errors() {
        let (mut project, track) = base_project();
        project.video_tracks[0].hidden = true;
        let text = clip_on(track, ClipKind::Text, 0.0, 1.0, None);
        project.clips.push(text);
        let spec = render_spec_from_project(&project).expect("spec");
        assert!(spec.layers.is_empty(), "hidden track emits no layers");

        let (mut project, track) = base_project();
        let audio = clip_on(track, ClipKind::Audio, 0.0, 1.0, None);
        let mut bad = clip_on(track, ClipKind::Text, 1.0, 1.0, None);
        bad.other.insert(
            "transitionIn".into(),
            serde_json::json!({"kind":"explode","duration":0.5}),
        );
        project.clips = vec![audio, bad];
        assert!(matches!(
            render_spec_from_project(&project),
            Err(RenderError::InvalidSpec(_))
        ));
    }

    #[test]
    fn project_round_trip_through_json_keeps_unmodelled_fields_in_other() {
        // A saved original-format project document keeps grade/text in `other`.
        let json = serde_json::json!({
            "version": 1,
            "project": {
                "width": 320, "height": 180, "fps": 30,
                "videoTracks": [{"id":"AAAAAAAA-0000-4000-8000-000000000001","kind":"video"}],
                "audioTracks": [],
                "clips": [{
                    "id":"AAAAAAAA-0000-4000-8000-000000000002",
                    "trackID":"AAAAAAAA-0000-4000-8000-000000000001",
                    "kind":"video","start":0,"duration":1,"sourceStart":0,"speed":1,
                    "grade":{"exposure":0.25,"look":"Golden hour"},
                    "transform":{"scale":0.5,"x":0,"y":0}
                }],
                "assets": [{"id":"AAAAAAAA-0000-4000-8000-000000000003","path":"/tmp/x.mp4","name":"x","kind":"video","duration":5,"width":320,"height":180,"fps":30,"hasAudio":false}]
            }
        });
        let project = Project::from_json(&json.to_string()).expect("project parses");
        let spec = render_spec_from_project(&project).expect("adapter");
        assert_eq!(spec.layers[0].grade.exposure, 0.25);
        assert_eq!(spec.layers[0].grade.look.as_deref(), Some("Golden hour"));
        assert_eq!(spec.layers[0].transform.scale, 0.5);
    }
    #[test]
    fn adapter_rejects_oversized_project_and_clamps_fades_like_clamp_fades() {
        let (mut project, _track) = base_project();
        project.width = 100_000;
        project.height = 100_000;
        let err = render_spec_from_project(&project).expect_err("oversized project");
        assert!(matches!(err, RenderError::InvalidSpec(_)), "{err}");

        let (mut project, track) = base_project();
        let mut text = clip_on(track, ClipKind::Text, 0.0, 1.0, None);
        text.fade_in = 0.8;
        text.fade_out = 0.8;
        project.clips.push(text);
        let spec = render_spec_from_project(&project).expect("spec");
        let layer = &spec.layers[0];
        assert!((layer.fade_in - 0.8).abs() < 1e-9);
        // clampFades leaves only duration - fade_in for fade_out (0.2).
        assert!(
            (layer.fade_out - 0.2).abs() < 1e-9,
            "fade_out {}",
            layer.fade_out
        );

        // Non-finite clip times are rejected instead of reaching render.
        let (mut project, track) = base_project();
        let mut bad = clip_on(track, ClipKind::Solid, 0.0, 1.0, None);
        bad.duration = f64::NAN;
        project.clips.push(bad);
        assert!(matches!(
            render_spec_from_project(&project),
            Err(RenderError::InvalidSpec(_))
        ));
    }

    #[test]
    fn typed_model_fields_flow_through_the_adapter() {
        // With the full-parity project model, grade/transform/blend/text/
        // transitionIn/freeze/fade-curve parse into typed fields rather than
        // `other`; the adapter must read them from there too.
        let json = serde_json::json!({
            "version": 1,
            "project": {
                "width": 320, "height": 180, "fps": 30,
                "videoTracks": [{"id":"AAAAAAAA-0000-4000-8000-000000000001","kind":"video"}],
                "audioTracks": [],
                "clips": [
                    {
                        "id":"AAAAAAAA-0000-4000-8000-000000000002",
                        "trackID":"AAAAAAAA-0000-4000-8000-000000000001",
                        "kind":"video","start":0,"duration":2,"sourceStart":0,"speed":1,
                        "fadeInCurve":"easeIn",
                        "grade":{"exposure":0.4,"look":"Film print","lookIntensity":0.6},
                        "transform":{"scale":0.5,"x":0.25,"y":0,"rotation":10,"opacity":0.8},
                        "blend":{"on":true,"mode":"screen","opacity":50}
                    },
                    {
                        "id":"AAAAAAAA-0000-4000-8000-000000000004",
                        "trackID":"AAAAAAAA-0000-4000-8000-000000000001",
                        "kind":"text","start":0,"duration":1,"sourceStart":0,"speed":1,
                        "text":{"string":"Hi","fontName":"Helvetica","size":64,"x":0.5,"y":0.25}
                    }
                ],
                "assets": [{"id":"AAAAAAAA-0000-4000-8000-000000000003","path":"/tmp/x.mp4","name":"x","kind":"video","duration":5,"width":320,"height":180,"fps":30,"hasAudio":false}]
            }
        });
        let project = Project::from_json(&json.to_string()).expect("project parses");
        let spec = render_spec_from_project(&project).expect("adapter");
        let video = spec
            .layers
            .iter()
            .find(|l| l.grade.exposure > 0.0)
            .expect("graded layer");
        assert!((video.grade.exposure - 0.4).abs() < 1e-6);
        assert_eq!(video.grade.look.as_deref(), Some("Film print"));
        assert!((video.transform.scale - 0.5).abs() < 1e-6);
        assert!((video.transform.rotation - 10.0).abs() < 1e-6);
        assert!((video.transform.opacity - 0.5).abs() < 1e-6);
        assert_eq!(video.fade_in_curve, FadeCurve::EaseIn);
        let text = spec
            .layers
            .iter()
            .find(|l| matches!(l.source, LayerSource::Text(_)))
            .expect("text layer");
        assert!(matches!(&text.source, LayerSource::Text(t) if t.text == "Hi"));
    }
}

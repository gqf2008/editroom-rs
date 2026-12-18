//! Semantic consistency between the core render IR
//! (`editroom_project::RenderPlan`, compiled by `Editor::render_plan`) and the
//! renderer's adapter (`render_spec_from_project` → `RenderSpec`): layer
//! order, timing, sources, grades, transforms (with zoom/X/Y animation),
//! text, blend/opacity, fades, transition spans and per-frame source times
//! all agree on the same sample project.

use std::collections::BTreeMap;

use editroom_project::captions::{CaptionAlign, CaptionBlock, CaptionStyle, CaptionWord};
use editroom_project::effects::{ZoomMode, ZoomMove};
use editroom_project::{
    AssetId, BlendMode as ProjectBlendMode, Clip, ClipBlend, ClipId, ClipKind, ClipTransform,
    ColorGrade, Equalizer, ExportSettings, FadeCurve, MediaAsset, MediaKind, Project, RenderPlan,
    Rgba, TextOutline, TextShadow, TextStyle, Track, TrackKind, Transition, TransitionKind,
    WheelPoint,
};
use editroom_render::blend::BlendMode as RenderBlendMode;
use editroom_render::source::SourceClock;
use editroom_render::spec::{LayerSource, RenderSpec, TransitionInstance};
use editroom_render::transition::{FadeCurve as RenderCurve, TransitionKind as RenderKind};
use editroom_render::{GradeParams, render_spec_from_project};

fn asset(project: &mut Project, name: &str, kind: MediaKind, duration: f64) -> AssetId {
    let id = AssetId::new_v4();
    project.assets.push(MediaAsset {
        id,
        path: format!("/media/{name}.mp4"),
        relative_path: None,
        playable_path: None,
        name: name.to_string(),
        kind,
        duration,
        width: 1920,
        height: 1080,
        fps: 30.0,
        has_audio: kind != MediaKind::Image,
        bookmark: None,
        other: BTreeMap::new(),
    });
    id
}

fn sample_project() -> Project {
    let mut project = Project::new(1920, 1080, 30.0);
    let v2 = project.add_track(TrackKind::Video);
    let a1 = project.audio_tracks[0].id;
    let a2 = project.add_track(TrackKind::Audio);
    let clip_a = asset(&mut project, "a", MediaKind::Video, 6.0);
    let clip_b = asset(&mut project, "b", MediaKind::Video, 6.0);
    let clip_c = asset(&mut project, "c", MediaKind::Video, 6.0);
    let music = asset(&mut project, "music", MediaKind::Audio, 10.0);
    let v1 = project.video_tracks[0].id;

    // V1: clip A (0..3, graded, animated zoom, blend, fades), clip B
    // (3..5, dissolve in, frozen), clip C (5..7, reversed, speed 2).
    let grade = ColorGrade {
        look: Some("filmPrint".to_string()),
        look_intensity: 0.8,
        exposure: 0.5,
        contrast: 12.0,
        saturation: -8.0,
        temperature: 10.0,
        tint: -4.0,
        shadows: WheelPoint { x: 0.2, y: -0.1 },
        midtones: WheelPoint { x: 0.05, y: 0.1 },
        highlights: WheelPoint { x: -0.2, y: 0.3 },
        shadows_level: 5.0,
        midtones_level: -3.0,
        highlights_level: 2.0,
        off: false,
        look_is_log: Some(false),
        other: BTreeMap::new(),
    };
    let mut tf_other = BTreeMap::new();
    tf_other.insert("rotation".to_string(), serde_json::json!(12.0));
    tf_other.insert("opacity".to_string(), serde_json::json!(0.8));
    let transform = ClipTransform {
        scale: 1.2,
        x: 0.1,
        y: -0.05,
        zoom: Some(ZoomMove {
            mode: ZoomMode::ZoomIn,
            from: None,
            p1: 0.0,
            p2: 1.0,
            p3: 2.5,
            p4: 2.5,
            smooth: true,
            other: BTreeMap::new(),
        }),
        x_move: None,
        y_move: None,
        other: tf_other,
    };
    project.clips.push(Clip {
        id: ClipId::new_v4(),
        track_id: v1,
        kind: ClipKind::Video,
        asset_id: Some(clip_a),
        start: 0.0,
        duration: 3.0,
        source_start: 0.25,
        speed: 1.5,
        fade_in: 0.4,
        fade_out: 0.6,
        fade_in_curve: Some(FadeCurve::EaseIn),
        fade_out_curve: Some(FadeCurve::Smooth),
        grade: Some(grade),
        transform: Some(transform),
        blend: Some(ClipBlend {
            on: true,
            mode: ProjectBlendMode::Screen,
            opacity: 75.0,
            other: BTreeMap::new(),
        }),
        ..Clip::default()
    });
    project.clips.push(Clip {
        id: ClipId::new_v4(),
        track_id: v1,
        kind: ClipKind::Video,
        asset_id: Some(clip_b),
        start: 3.0,
        duration: 1.5,
        source_start: 1.0,
        freeze: Some(true),
        transition_in: Some(Transition {
            kind: TransitionKind::Dissolve,
            duration: 0.5,
            other: BTreeMap::new(),
        }),
        ..Clip::default()
    });
    project.clips.push(Clip {
        id: ClipId::new_v4(),
        track_id: v1,
        kind: ClipKind::Video,
        asset_id: Some(clip_c),
        start: 5.0,
        duration: 2.0,
        speed: 2.0,
        reversed: Some(true),
        ..Clip::default()
    });
    // V2: a solid block with a transform and a title.
    project.clips.push(Clip {
        id: ClipId::new_v4(),
        track_id: v2,
        kind: ClipKind::Solid,
        asset_id: None,
        start: 0.5,
        duration: 1.5,
        color: Rgba {
            r: 1.0,
            g: 0.5,
            b: 0.0,
            a: 0.8,
        },
        transform: Some(ClipTransform {
            scale: 0.4,
            x: 0.2,
            y: -0.1,
            ..ClipTransform::default()
        }),
        ..Clip::default()
    });
    project.clips.push(Clip {
        id: ClipId::new_v4(),
        track_id: v2,
        kind: ClipKind::Text,
        asset_id: None,
        start: 1.0,
        duration: 2.0,
        text: TextStyle {
            string: "Hello · 你好".to_string(),
            font_name: "Helvetica".to_string(),
            bold: true,
            size: 80.0,
            color: Rgba::WHITE,
            x: 0.5,
            y: 0.3,
            outline: Some(TextOutline {
                on: true,
                color: Rgba::BLACK,
                width: 6.0,
                other: BTreeMap::new(),
            }),
            shadow: Some(TextShadow {
                on: true,
                color: Rgba::BLACK,
                opacity: 0.5,
                blur: 8.0,
                distance: 4.0,
                angle: Some(45.0),
                other: BTreeMap::new(),
            }),
            tracking: Some(2.0),
            other: BTreeMap::new(),
        },
        ..Clip::default()
    });
    // A1: music with gain, fades (curves), EQ; A2: voice, A1 ducks under it.
    project.clips.push(Clip {
        id: ClipId::new_v4(),
        track_id: a1,
        kind: ClipKind::Audio,
        asset_id: Some(music),
        start: 0.0,
        duration: 6.0,
        gain_db: -6.0,
        fade_in: 0.3,
        fade_out: 0.5,
        fade_in_curve: Some(FadeCurve::Smooth),
        fade_out_curve: Some(FadeCurve::EaseOut),
        eq: Some(Equalizer {
            on: true,
            cut_rumble: true,
            bass: 2.0,
            mid: -1.0,
            treble: 1.5,
            other: BTreeMap::new(),
        }),
        ..Clip::default()
    });
    project.clips.push(Clip {
        id: ClipId::new_v4(),
        track_id: a2,
        kind: ClipKind::Audio,
        asset_id: Some(music),
        start: 0.0,
        duration: 4.0,
        ..Clip::default()
    });
    project.audio_tracks[0].duck_under = Some(a2);
    project.audio_tracks[0].duck_db = -8.0;
    project
}

fn map_render_kind(kind: editroom_project::TransitionKind) -> RenderKind {
    match kind {
        editroom_project::TransitionKind::Dissolve => RenderKind::Dissolve,
        editroom_project::TransitionKind::DipToBlack => RenderKind::DipToBlack,
        editroom_project::TransitionKind::Wipe => RenderKind::Wipe,
    }
}

fn map_curve(curve: editroom_project::FadeCurve) -> RenderCurve {
    match curve {
        editroom_project::FadeCurve::Linear => RenderCurve::Linear,
        editroom_project::FadeCurve::EaseIn => RenderCurve::EaseIn,
        editroom_project::FadeCurve::EaseOut => RenderCurve::EaseOut,
        editroom_project::FadeCurve::Smooth => RenderCurve::Smooth,
    }
}

fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn compare_grade(core: &editroom_project::render::GradePlan, spec: &GradeParams) {
    let g = &core.grade;
    assert_eq!(spec.look.as_deref(), g.look.as_deref());
    assert!(approx(spec.look_intensity as f64, g.look_intensity));
    assert!(approx(spec.exposure as f64, g.exposure));
    assert!(approx(spec.contrast as f64, g.contrast));
    assert!(approx(spec.saturation as f64, g.saturation));
    assert!(approx(spec.temperature as f64, g.temperature));
    assert!(approx(spec.tint as f64, g.tint));
    assert!(approx(spec.shadows.x as f64, g.shadows.x));
    assert!(approx(spec.shadows.y as f64, g.shadows.y));
    assert!(approx(spec.midtones.x as f64, g.midtones.x));
    assert!(approx(spec.highlights.y as f64, g.highlights.y));
    assert!(approx(spec.shadows_level as f64, g.shadows_level));
    assert!(approx(spec.midtones_level as f64, g.midtones_level));
    assert!(approx(spec.highlights_level as f64, g.highlights_level));
    assert_eq!(spec.off, g.off);
    assert_eq!(spec.look_is_log, g.look_is_log.unwrap_or(false));
}

#[test]
fn core_render_plan_and_render_spec_agree_on_the_sample_project() {
    let project = sample_project();
    let settings = ExportSettings::default();
    let core = RenderPlan::compile(&project, &settings);
    let spec: RenderSpec = render_spec_from_project(&project).expect("adapter spec");

    // 1. Output canvas and layers.
    assert_eq!(
        (core.output.width, core.output.height),
        (spec.width, spec.height)
    );
    assert_eq!((core.output.width, core.output.height), (1920, 1080));
    assert_eq!(core.output.fps, spec.fps);
    assert_eq!(core.layers.len(), spec.layers.len());
    for (index, (core_layer, spec_layer)) in core.layers.iter().zip(&spec.layers).enumerate() {
        assert_eq!(core_layer.z, index, "z order matches layer order");
        assert_eq!(core_layer.clip_id.to_string(), spec_layer.id);
        assert!(approx(core_layer.clip_start, spec_layer.start));
        assert!(approx(
            core_layer.clip_end,
            spec_layer.start + spec_layer.duration
        ));
        match (&core_layer.source, &spec_layer.source) {
            (
                editroom_project::render::LayerSource::Media { path, .. },
                LayerSource::Media { path: spec_path },
            )
            | (
                editroom_project::render::LayerSource::Still { path, .. },
                LayerSource::Media { path: spec_path },
            ) => assert_eq!(path, spec_path),
            (
                editroom_project::render::LayerSource::Solid { color },
                LayerSource::Solid { color: spec_color },
            ) => {
                assert!(approx(spec_color.r as f64, color.r));
                assert!(approx(spec_color.g as f64, color.g));
                assert!(approx(spec_color.b as f64, color.b));
                assert!(approx(spec_color.a as f64, color.a));
            }
            (editroom_project::render::LayerSource::Text, LayerSource::Text(_)) => {}
            other => panic!("layer {index}: source kinds disagree: {other:?}"),
        }
        // Grade (video/image only, and only when graded).
        match (&core_layer.grade, spec_layer.grade.changes_pixels()) {
            (Some(core_grade), _) => compare_grade(core_grade, &spec_layer.grade),
            (None, false) => {}
            (None, true) => panic!("layer {index}: spec grades what core does not"),
        }
        // Transform & animation.
        if let Some(core_tf) = &core_layer.transform {
            if let Some(anim) = &spec_layer.animation {
                assert_eq!(anim, core_tf, "animation carries the typed transform");
            } else {
                assert!(approx(core_tf.scale, spec_layer.transform.scale as f64));
                assert!(approx(core_tf.x, spec_layer.transform.x as f64));
                assert!(approx(core_tf.y, spec_layer.transform.y as f64));
            }
        }
        // Blend mode and opacity.
        let expected_blend = core_layer
            .effects
            .blend
            .as_ref()
            .filter(|blend| blend.on)
            .and_then(|blend| RenderBlendMode::from_key(&blend.mode.key()))
            .unwrap_or(RenderBlendMode::Normal);
        assert_eq!(spec_layer.blend, expected_blend, "layer {index} blend");
        if let Some(blend) = core_layer.effects.blend.as_ref().filter(|b| b.on) {
            assert!(approx(
                spec_layer.transform.opacity as f64,
                (blend.opacity / 100.0).clamp(0.0, 1.0)
            ));
        }
        // Title text mapping.
        if let Some(text) = &core_layer.text {
            let spec_text = match &spec_layer.source {
                LayerSource::Text(text) => text,
                _ => panic!("expected text layer"),
            };
            assert_eq!(spec_text.text, text.style.string);
            assert_eq!(spec_text.font_name, text.style.font_name);
            assert_eq!(spec_text.bold, text.style.bold);
            assert!(approx(spec_text.size as f64, text.style.size));
            assert!(approx(spec_text.x as f64, text.style.x));
            assert!(approx(spec_text.y as f64, text.style.y));
            let outline = spec_text.outline.as_ref().expect("outline");
            assert!(approx(
                outline.width as f64,
                text.style.outline.as_ref().unwrap().width
            ));
            let shadow = spec_text.shadow.as_ref().expect("shadow");
            assert!(approx(
                shadow.blur as f64,
                text.style.shadow.as_ref().unwrap().blur
            ));
            assert!(approx(
                shadow.distance as f64,
                text.style.shadow.as_ref().unwrap().distance
            ));
            assert!(approx(
                spec_text.tracking as f64,
                text.style.tracking.unwrap_or(0.0)
            ));
            assert!(approx(text.font_px, text.style.size));
        }
        // Fades and curves (text layers carry none).
        if core_layer.kind != ClipKind::Text {
            assert!(approx(core_layer.fade_in, spec_layer.fade_in));
            assert!(approx(core_layer.fade_out, spec_layer.fade_out));
            assert_eq!(
                spec_layer.fade_in_curve,
                map_curve(core_layer.fade_in_curve)
            );
            assert_eq!(
                spec_layer.fade_out_curve,
                map_curve(core_layer.fade_out_curve)
            );
        }
    }

    // 2. Transitions: the dissolve into clip B spans the same interval on
    // both sides and carries the same kind/curve.
    let dissolve: &TransitionInstance = spec
        .transitions
        .iter()
        .find(|t| t.spec.kind == RenderKind::Dissolve)
        .expect("one dissolve in the spec");
    let b = core
        .layers
        .iter()
        .find(|l| l.clip_id.to_string() == dissolve.to)
        .expect("incoming layer");
    let reveal = b.transition.reveal.expect("core reveal edge");
    assert_eq!(map_render_kind(reveal.kind), dissolve.spec.kind);
    assert!(approx(reveal.start, dissolve.start));
    assert!(approx(reveal.end, dissolve.end));
    assert!(approx(dissolve.end - dissolve.start, 0.5));
    // The outgoing clip: a dissolve that borrows the incoming clip's head
    // room (lead_in) leaves the outgoing clip unextended and without a
    // conceal edge, exactly as the renderer's transition (reveal of `to`
    // over `from`) draws it.
    let a = core
        .layers
        .iter()
        .find(|l| l.clip_id.to_string() == dissolve.from)
        .expect("outgoing layer");
    if let Some(conceal) = a.transition.conceal {
        assert!(approx(conceal.start, dissolve.start));
        assert!(approx(conceal.end, dissolve.end));
    } else {
        assert!(approx(a.end, a.clip_end), "outgoing clip not extended");
        assert!(
            approx(b.start, dissolve.start),
            "incoming layer has lead-in"
        );
        assert!(approx(b.transition.lead_in, dissolve.end - dissolve.start));
    }

    // 3. Per-frame resolution: at sample times the core FrameLayers' source
    // times, frozen/reversed flags and animated transforms match the
    // renderer's own clocks and transforms.
    for t in [0.1, 1.0, 1.9, 2.4, 2.7, 3.1, 4.2, 5.5, 6.5] {
        for core_layer in core.frame_at(t).layers {
            let id = core_layer.clip_id.to_string();
            let spec_layer = spec
                .layers
                .iter()
                .find(|l| l.id == id)
                .expect("frame layer exists in spec");
            if let Some(core_time) = core_layer.source_time {
                // The renderer's clock returns the file time (mirrored for a
                // reversed clip); core splits that into `source_time`
                // (forward) and `file_time` (after reversing).
                let expected_time = if core_layer.reversed {
                    core_layer.file_time.unwrap_or(core_time)
                } else {
                    core_time
                };
                let clock = SourceClock {
                    start: spec_layer.start,
                    source_start: spec_layer.source_start,
                    speed: spec_layer.speed,
                    ramp: None,
                    freeze: spec_layer.freeze,
                    reversed: spec_layer.reversed,
                    source_length: spec_layer.source_length,
                };
                let spec_time = clock.source_time(t);
                assert!(
                    (expected_time - spec_time).abs() < 1e-6,
                    "t={t} id={id}: core time {expected_time} vs renderer {spec_time}"
                );
            }
            assert_eq!(core_layer.freeze, spec_layer.freeze);
            assert_eq!(core_layer.reversed, spec_layer.reversed);
            if let Some(anim) = &spec_layer.animation {
                let expected = anim.at(t - spec_layer.start);
                assert_eq!(
                    core_layer.transform, expected,
                    "t={t} id={id} animated transform"
                );
            }
        }
    }

    // 4. Caption style travels on the core plan; the renderer consumes the
    // core's CaptionBlocks for its overlay.
    let mut with_captions = project.clone();
    with_captions.captions = Some(editroom_project::CaptionTrack {
        hidden: false,
        style: CaptionStyle {
            size: 72.0,
            align: Some(CaptionAlign::Center),
            ..CaptionStyle::default()
        },
        other: BTreeMap::new(),
    });
    let core_captions = RenderPlan::compile(&with_captions, &settings);
    let style = core_captions.caption_style.clone().expect("caption style");
    let block = CaptionBlock {
        clip_id: ClipId::new_v4(),
        asset_id: AssetId::new_v4(),
        start: 0.0,
        end: 2.0,
        words: vec![CaptionWord {
            start: 0.0,
            end: 1.0,
            text: "Hi".to_string(),
            source: 0.0,
            covers: vec![0.0],
        }],
    };
    let caption_spec =
        editroom_render::caption_text_spec(&style, &block, 0.5).expect("caption spec");
    assert_eq!(caption_spec.text, "Hi");
    assert_eq!(caption_spec.size, 72.0);
    let _ = Track::new(TrackKind::Video);
}

#[test]
fn compositor_applies_typed_transform_zoom_animation() {
    use editroom_render::{Compositor, Frame, RenderLayer, RenderSpec, Rgba};

    let mut spec = RenderSpec::new(64, 64, 30.0);
    let mut layer = RenderLayer::media("m", "", 0.0, 2.0);
    // Base scale 0.5; the zoom starts at 1.0 and reaches the base scale at
    // u = 1 s (linear).
    layer.transform.scale = 0.5;
    layer.animation = Some(ClipTransform {
        scale: 0.5,
        x: 0.0,
        y: 0.0,
        zoom: Some(ZoomMove {
            mode: ZoomMode::ZoomIn,
            from: Some(1.0),
            p1: 0.0,
            p2: 1.0,
            p3: 2.0,
            p4: 2.0,
            smooth: false,
            other: BTreeMap::new(),
        }),
        x_move: None,
        y_move: None,
        other: BTreeMap::new(),
    });
    spec.layers.push(layer);
    let mut compositor = Compositor::new(spec).expect("compositor");
    let blue = Frame::filled(64, 64, Rgba::new(0.0, 0.0, 1.0, 1.0));
    let mut provider = |_layer: &RenderLayer, _t: f64| Some(blue.clone());
    let at_start = compositor.render_frame(0.0, &mut provider).expect("frame");
    let at_one = compositor.render_frame(1.0, &mut provider).expect("frame");
    // At the start the layer is at scale 1 (fills the frame); at 1 s it is
    // scaled to 0.5 about the centre, leaving the corners black.
    assert!(at_start.get(2, 2).b > 0.9, "corner filled at zoom start");
    assert!(at_one.get(2, 2).b < 0.1, "corner uncovered once zoomed");
    assert!(at_one.get(32, 32).b > 0.9, "centre still filled");
}

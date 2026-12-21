//! Wave-1 capability wiring for `EditorBackend`: the inspector's model
//! mapping and edits, the composited preview worker, composed export,
//! content search/transcripts, Magic preview/apply, relink, player stats,
//! command enabled/title evaluation and the E2E script state snapshot.
//!
//! This is a child module of `backend::editor`, so it reads the backend's
//! private fields directly; every document change still goes through one
//! public `editroom_editor::Editor` call (one undo step).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui::RenderImage;

use editroom_editor::commands;
use editroom_editor::{CommandContext, Editor, TimelineSnapshot};
use editroom_magic::{LocalRules, MagicContext, ProviderInfo, ProviderSettings};
use editroom_project::{
    BlendMode, Clip, ClipId as ProjectClipId, ClipKind as ProjectClipKind, Equalizer,
    EqualizerPreset, FadeCurve, Rgba, TextOutline, TextShadow, TextStyle, TrackKind, Transition,
    TransitionKind, WheelPoint,
};

use super::EditorBackend;
use crate::actions::{
    ExportRequest, FadeTarget, GradeField, InspectorAction, TrackSwitchView, WheelKind,
};
use crate::backend::export_composed::start as start_composed_export;
use crate::backend::preview_worker::{PreviewRequest, PreviewWorker, project_needs_compositing};
use crate::view_model::{
    ClipView, FadeEditView, GradeView, InspectorDetail, LutView, PlayerStatsView, ProviderRowView,
    RampDetail, TextDetail, TrackView, TransformDetail, TransitionDetail, WorkspaceView,
};

fn view_clip_id(ids: &super::IdTable, id: ProjectClipId) -> u64 {
    ids.view_by_clip.get(&id).copied().unwrap_or(0)
}

/// The selected clip in document order (the primary), or `None`.
fn primary_clip<'a>(selection: &[ProjectClipId], editor: &'a Editor) -> Option<&'a Clip> {
    for id in selection {
        if let Some(clip) = editor.project().clip(*id) {
            return Some(clip);
        }
    }
    None
}

/// The linked partner of `clip` of the opposite kind (`kind`), if any.
fn linked_partner<'a>(editor: &'a Editor, clip: &Clip, kind: ProjectClipKind) -> Option<&'a Clip> {
    let link = clip.link_id?;
    editor
        .project()
        .clips
        .iter()
        .find(|other| other.id != clip.id && other.link_id == Some(link) && other.kind == kind)
}

/// The audio clip the AUDIO FADE / GAIN / EQ rows edit for the selection.
fn audio_target<'a>(editor: &'a Editor, clip: &'a Clip) -> Option<&'a Clip> {
    if clip.kind == ProjectClipKind::Audio {
        Some(clip)
    } else {
        linked_partner(editor, clip, ProjectClipKind::Audio)
    }
}

/// The picture clip the VIDEO FADE / GRADE rows edit for the selection.
fn video_target<'a>(editor: &'a Editor, clip: &'a Clip) -> Option<&'a Clip> {
    if clip.kind == ProjectClipKind::Audio {
        linked_partner(editor, clip, ProjectClipKind::Video)
    } else if matches!(clip.kind, ProjectClipKind::Video | ProjectClipKind::Image) {
        Some(clip)
    } else {
        None
    }
}

fn curve_static(c: FadeCurve) -> &'static str {
    match c {
        FadeCurve::Linear => "linear",
        FadeCurve::EaseIn => "easeIn",
        FadeCurve::EaseOut => "easeOut",
        FadeCurve::Smooth => "smooth",
    }
}

fn curve_key(c: FadeCurve) -> String {
    curve_static(c).to_string()
}

fn fade_edit_view(ids: &super::IdTable, clip: &Clip) -> FadeEditView {
    FadeEditView {
        clip_id: view_clip_id(ids, clip.id),
        fade_in: clip.fade_in,
        fade_out: clip.fade_out,
        in_curve: curve_key(clip.in_curve()),
        out_curve: curve_key(clip.out_curve()),
    }
}

fn transition_kind_key(kind: TransitionKind) -> &'static str {
    match kind {
        TransitionKind::Dissolve => "dissolve",
        TransitionKind::DipToBlack => "dipToBlack",
        TransitionKind::Wipe => "wipe",
    }
}

fn parse_transition_kind(key: &str) -> Option<TransitionKind> {
    match key {
        "dissolve" => Some(TransitionKind::Dissolve),
        "dipToBlack" => Some(TransitionKind::DipToBlack),
        "wipe" => Some(TransitionKind::Wipe),
        _ => None,
    }
}

fn wipe_direction(transition: &Transition) -> String {
    transition
        .other
        .get("wipe")
        .and_then(|w| w.get("direction"))
        .and_then(|v| v.as_str())
        .unwrap_or("leftToRight")
        .to_string()
}

fn wipe_softness(transition: &Transition) -> f64 {
    transition
        .other
        .get("wipe")
        .and_then(|w| w.get("softness"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0)
}

fn set_wipe_field(transition: &mut Transition, direction: Option<&str>, softness: Option<f64>) {
    let mut wipe = transition
        .other
        .get("wipe")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({ "direction": "leftToRight", "softness": 0.0 }));
    if let Some(dir) = direction {
        wipe["direction"] = serde_json::Value::String(dir.to_string());
    }
    if let Some(soft) = softness {
        wipe["softness"] = serde_json::json!(soft.clamp(0.0, 0.95));
    }
    transition.other.insert("wipe".into(), wipe);
}

type LutCache =
    std::sync::Mutex<HashMap<String, (Option<(Option<u128>, u64)>, Result<String, String>)>>;

/// Parses a `.cube` LUT through `editroom_render::CubeLut` (1D and 3D) and
/// caches the result by file identity (mtime, size), so the 30 Hz snapshot
/// does not re-read a large table. Returns a short version string
/// ("name · 3D · size 33") or the parse/read error.
pub(super) fn lut_summary(path: &str) -> Result<String, String> {
    static CACHE: std::sync::OnceLock<LutCache> = std::sync::OnceLock::new();
    let meta = std::fs::metadata(path).ok();
    let id = meta.map(|m| {
        (
            m.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos()),
            m.len(),
        )
    });
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some((cached_id, result)) = guard.get(path)
        && *cached_id == id
    {
        return result.clone();
    }
    let result = match editroom_render::CubeLut::load(Path::new(path)) {
        Ok(lut) => {
            let name = lut.title().map(str::to_string).unwrap_or_else(|| {
                Path::new(path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(path)
                    .to_string()
            });
            Ok(format!(
                "{name} · {} · size {}",
                if lut.is_1d() { "1D" } else { "3D" },
                lut.size()
            ))
        }
        Err(error) => Err(error.to_string()),
    };
    if let Ok(mut guard) = cache.lock() {
        guard.insert(path.to_string(), (id, result.clone()));
    }
    result
}

/// Builds the interactive inspector's model values for the current selection.
#[allow(clippy::too_many_arguments)]
pub(super) fn inspector_detail(
    editor: &Editor,
    ids: &super::IdTable,
    selection: &[ProjectClipId],
    playhead: f64,
    timeline: &TimelineSnapshot,
    clips: &[ClipView],
    _tracks: &[TrackView],
) -> Option<InspectorDetail> {
    let _ = clips;
    let clip = primary_clip(selection, editor)?;
    let track_index = timeline
        .tracks
        .iter()
        .position(|t| t.id == clip.track_id)
        .unwrap_or(0);
    let locked = timeline
        .tracks
        .get(track_index)
        .map(|t| t.locked)
        .unwrap_or(false);
    let grade = clip.grade.clone().unwrap_or_default();
    let can_grade = matches!(clip.kind, ProjectClipKind::Video | ProjectClipKind::Image);

    let target = editor.project().dissolve_target(playhead, selection);
    let transition = if let Some(tr) = &clip.transition_in {
        Some(TransitionDetail {
            clip_id: view_clip_id(ids, clip.id),
            kind: transition_kind_key(tr.kind).to_string(),
            duration: tr.duration,
            direction: (tr.kind == TransitionKind::Wipe).then(|| wipe_direction(tr)),
            softness: (tr.kind == TransitionKind::Wipe).then(|| wipe_softness(tr)),
        })
    } else {
        target
            .and_then(|id| editor.project().clip(id))
            .map(|target| {
                let def = Transition::default();
                TransitionDetail {
                    clip_id: view_clip_id(ids, target.id),
                    kind: transition_kind_key(def.kind).to_string(),
                    duration: def.duration,
                    direction: (def.kind == TransitionKind::Wipe).then(|| wipe_direction(&def)),
                    softness: (def.kind == TransitionKind::Wipe).then(|| wipe_softness(&def)),
                }
            })
    };

    let text = (clip.kind == ProjectClipKind::Text).then(|| TextDetail {
        string: clip.text.string.clone(),
        font_name: clip.text.font_name.clone(),
        bold: clip.text.bold,
        size: clip.text.size,
        color: (
            clip.text.color.r,
            clip.text.color.g,
            clip.text.color.b,
            clip.text.color.a,
        ),
        x: clip.text.x,
        y: clip.text.y,
        tracking: clip.text.tracking,
        outline_on: clip.text.shows_outline(),
        shadow_on: clip.text.shows_shadow(),
    });

    // Only clips that have a picture can be transformed (video/image/solid);
    // sound clips and titles never show a GEOMETRY section.
    let transform = if clip.is_transformable() {
        let tf = clip.transform.clone();
        let (scale, x, y) = tf
            .as_ref()
            .map(|t| (t.scale, t.x, t.y))
            .unwrap_or((1.0, 0.0, 0.0));
        let opacity = clip
            .blend
            .as_ref()
            .filter(|b| b.on)
            .map(|b| (b.opacity / 100.0).clamp(0.0, 1.0))
            .or_else(|| {
                tf.as_ref()
                    .and_then(|t| t.other.get("opacity"))
                    .and_then(|v| v.as_f64())
            })
            .unwrap_or(1.0);
        let blend = clip
            .blend
            .as_ref()
            .filter(|b| b.on)
            .map(|b| b.mode.label().to_string());
        let blend_mode = clip
            .blend
            .as_ref()
            .map(|b| b.mode.label().to_string())
            .unwrap_or_else(|| "Normal".to_string());
        let blend_on = clip.blend.as_ref().is_some_and(|b| b.on);
        let rotation = tf
            .as_ref()
            .and_then(|t| t.other.get("rotation"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        Some(TransformDetail {
            scale,
            x,
            y,
            rotation,
            opacity,
            blend,
            blend_mode,
            blend_on,
        })
    } else {
        None
    };

    let lut = grade
        .look
        .as_ref()
        .filter(|look| crate::actions::look_is_lut(look))
        .map(|path| match lut_summary(path) {
            Ok(summary) => LutView {
                path: path.clone(),
                ok: true,
                summary,
            },
            Err(error) => LutView {
                path: path.clone(),
                ok: false,
                summary: error,
            },
        });

    let audio = audio_target(editor, clip);
    let video = video_target(editor, clip);
    let audio_eq = audio.and_then(|c| c.eq.clone());
    // The MUTE / SOLO / LOCK controls live in the AUDIO section: they act on
    // the audio target's track (the selected audio clip or the linked twin),
    // not on the primary picture clip's (video) track.
    let control_track_index = audio
        .and_then(|c| timeline.tracks.iter().position(|t| t.id == c.track_id))
        .unwrap_or(track_index);
    let track_row = timeline.tracks.get(control_track_index);
    let levels = audio.and_then(|c| editor.audio_levels(c.id));

    let note: Option<String> = None;

    Some(InspectorDetail {
        clip_id: view_clip_id(ids, clip.id),
        clip_kind: match clip.kind {
            ProjectClipKind::Audio => crate::view_model::ClipKind::Audio,
            ProjectClipKind::Text => crate::view_model::ClipKind::Text,
            _ => crate::view_model::ClipKind::Video,
        },
        track_index,
        locked,
        grade: GradeView {
            exposure: grade.exposure,
            contrast: grade.contrast,
            saturation: grade.saturation,
            temperature: grade.temperature,
            tint: grade.tint,
            shadows: (grade.shadows.x, grade.shadows.y),
            midtones: (grade.midtones.x, grade.midtones.y),
            highlights: (grade.highlights.x, grade.highlights.y),
            shadows_level: grade.shadows_level,
            midtones_level: grade.midtones_level,
            highlights_level: grade.highlights_level,
            look: grade.look.clone(),
            look_intensity: grade.look_intensity,
            off: grade.off,
            graded: grade.is_graded(),
            can_grade,
        },
        can_paste_grade: editor.can_paste_grade(&[clip.id]),
        transition,
        can_add_dissolve: target.is_some(),
        speed: clip.speed,
        ramp: clip.ramp.as_ref().map(|r| RampDetail {
            in_from: r.in_from,
            in_to: r.in_to,
            out_from: r.out_from,
            out_to: r.out_to,
            start_speed: r.start_speed,
            end_speed: r.end_speed,
        }),
        text,
        transform,
        lut,
        gain_db: audio.map(|c| c.gain_db).unwrap_or(clip.gain_db),
        video_fade: video.map(|c| fade_edit_view(ids, c)),
        audio_fade: audio.map(|c| fade_edit_view(ids, c)),
        eq_on: audio_eq.as_ref().is_some_and(|e| e.on),
        eq_preset: audio_eq
            .as_ref()
            .and_then(|e| e.preset())
            .map(|p| p.title().to_string()),
        eq_bass: audio_eq.as_ref().map(|e| e.bass).unwrap_or(0.0),
        eq_mid: audio_eq.as_ref().map(|e| e.mid).unwrap_or(0.0),
        eq_treble: audio_eq.as_ref().map(|e| e.treble).unwrap_or(0.0),
        eq_cut_rumble: audio_eq.as_ref().is_some_and(|e| e.cut_rumble),
        audio_levels: levels,
        track_muted: track_row.map(|t| t.muted).unwrap_or(false),
        track_solo: track_row.map(|t| t.solo).unwrap_or(false),
        track_is_audio: track_row
            .map(|t| t.kind == TrackKind::Audio)
            .unwrap_or(false),
        note,
    })
}

/// Copies the new timeline clip fields onto the mapped view clip.
pub(super) fn fill_clip_extras(
    editor: &Editor,
    row_id: ProjectClipId,
    selection: &[ProjectClipId],
    view: &mut ClipView,
) {
    let Some(clip) = editor.project().clip(row_id) else {
        return;
    };
    if let Some(tr) = &clip.transition_in {
        view.transition_kind = Some(transition_kind_key(tr.kind));
    }
    view.freeze = clip.is_freeze();
    view.reversed = clip.is_reversed();
    view.ramp = clip.ramp.is_some();
    if clip.kind == ProjectClipKind::Text {
        view.text_string = Some(clip.text.string.clone());
    }
    view.fade_in_curve = curve_static(clip.in_curve());
    view.fade_out_curve = curve_static(clip.out_curve());
    view.graded = clip.grade.as_ref().is_some_and(|g| g.is_graded());
    view.linked_selected = clip.link_id.is_some_and(|link| {
        editor.project().clips.iter().any(|other| {
            other.id != clip.id && other.link_id == Some(link) && selection.contains(&other.id)
        })
    });
}

/// Evaluates every command's enabled state (and keeps the static order).
pub(super) fn command_enabled_map(
    editor: &Editor,
    context: &CommandContext,
) -> Vec<(&'static str, bool)> {
    commands::commands()
        .iter()
        .map(|spec| (spec.id.0, (spec.enabled)(editor, context)))
        .collect()
}

/// The dynamic menu title for a command (the captions command toggles).
pub(super) fn command_title(
    editor: &Editor,
    id: &'static str,
    selection: &[ProjectClipId],
) -> String {
    if id == "captions" {
        return if editor.all_captioned(selection) {
            "Remove Captions".to_string()
        } else {
            "Add Captions".to_string()
        };
    }
    commands::find(editroom_editor::CommandId(id))
        .map(|spec| spec.title.to_string())
        .unwrap_or_else(|| id.to_string())
}

/// Polls/starts the composited preview for the current playhead.
/// Returns `(frame, ready_for_playhead)` when the project is in composed
/// mode; `None` for a plain project (the decoded-frame path is used).
pub(super) fn composed_preview(
    backend: &mut EditorBackend,
) -> Option<(Option<Arc<RenderImage>>, bool)> {
    // `project_needs_compositing` scans the clips pairwise; compute it once
    // per editor revision rather than on every 30 Hz refresh.
    let revision_hint = backend.editor.as_ref().map(|editor| editor.revision());
    let composed = match (revision_hint, backend.composed_revision) {
        (Some(rev), Some(cached_rev)) if rev == cached_rev => backend.composed_mode,
        (Some(rev), _) => {
            let fresh = backend
                .editor
                .as_ref()
                .map(|editor| project_needs_compositing(editor.project()))
                .unwrap_or(false);
            backend.composed_mode = fresh;
            backend.composed_revision = Some(rev);
            fresh
        }
        (None, _) => false,
    };
    backend.composed_mode = composed;
    if !composed {
        if let Some(mut worker) = backend.preview.take() {
            worker.shutdown();
        }
        backend.preview_requested = None;
        backend.preview_image = None;
        backend.preview_failed = None;
        return None;
    }
    if backend.preview.is_none() {
        match PreviewWorker::new() {
            Ok(worker) => backend.preview = Some(worker),
            Err(error) => {
                eprintln!("editroom-app: {error}");
                backend.preview_error = Some(error);
                return Some((None, true));
            }
        }
    }
    let (revision, playhead) = match backend.editor.as_ref() {
        Some(editor) => (editor.revision(), backend.playhead.max(0.0)),
        None => return Some((None, true)),
    };
    // The overlay and its fingerprint are cached on the backend and rebuilt
    // only when the revision or transcripts move.
    let caption_key = super::captions::overlay_key(backend);
    let want = (revision, playhead.to_bits(), caption_key);
    let mut latest: Option<(
        u64,
        u64,
        u64,
        std::result::Result<editroom_render::Frame, String>,
    )> = None;
    if let Some(worker) = &backend.preview {
        for result in worker.poll() {
            let is_latest = backend
                .preview_requested
                .is_some_and(|(_, _, _, seq)| seq == result.seq);
            if is_latest {
                latest = Some((
                    result.revision,
                    result.t.to_bits(),
                    result.caption_key,
                    result.frame,
                ));
            }
        }
    }
    if let Some((rev, t_bits, cap_bits, frame)) = latest {
        match frame {
            Ok(frame) => {
                let bgra = editroom_media::BgraFrame {
                    width: frame.width,
                    height: frame.height,
                    data: frame.data,
                    pts: Duration::from_secs_f64(playhead),
                };
                match super::bgra_to_render(&bgra) {
                    Some(image) => {
                        backend.preview_image = Some((rev, t_bits, cap_bits, image));
                        backend.preview_failed = None;
                    }
                    None => {
                        backend.preview_failed = Some((
                            rev,
                            t_bits,
                            cap_bits,
                            "composed frame buffer shape mismatch".into(),
                        ));
                        backend.failures += 1;
                        eprintln!(
                            "editroom-app: decode failed (composed preview frame): shape mismatch"
                        );
                    }
                }
            }
            Err(error) => {
                let key = (rev, t_bits, cap_bits);
                if backend
                    .preview_failed
                    .as_ref()
                    .map(|(r, tb, cb, _)| (*r, *tb, *cb))
                    != Some(key)
                {
                    backend.failures += 1;
                    eprintln!("editroom-app: preview compose failed: {error}");
                    backend.preview_failed = Some((rev, t_bits, cap_bits, error));
                }
            }
        }
    }
    let have = backend
        .preview_image
        .as_ref()
        .is_some_and(|(r, tb, cb, _)| (*r, *tb, *cb) == want);
    let failed = backend
        .preview_failed
        .as_ref()
        .is_some_and(|(r, tb, cb, _)| (*r, *tb, *cb) == want);
    if !have && !failed && backend.preview_requested.map(|(r, tb, cb, _)| (r, tb, cb)) != Some(want)
    {
        backend.preview_seq = backend.preview_seq.wrapping_add(1).max(1);
        let seq = backend.preview_seq;
        backend.preview_requested = Some((revision, playhead.to_bits(), caption_key, seq));
        let project = match backend.editor.as_ref() {
            Some(editor) => editor.project().clone(),
            None => return Some((None, true)),
        };
        if let Some(worker) = &backend.preview {
            worker.submit(PreviewRequest {
                seq,
                revision,
                caption_key,
                captions: super::captions::overlay(backend),
                project,
                t: playhead,
            });
        }
    }
    let current = backend
        .preview_image
        .as_ref()
        .filter(|(r, tb, cb, _)| (*r, *tb, *cb) == want)
        .map(|(_, _, _, image)| image.clone());
    let ready = have || failed;
    let playing = backend.playing;
    let showed = current.or_else(|| {
        if playing {
            backend
                .preview_image
                .as_ref()
                .filter(|(r, tb, cb, _)| {
                    *r == revision
                        && *cb == caption_key
                        && (f64::from_bits(*tb) - playhead).abs() <= 0.5
                })
                .map(|(_, _, _, image)| image.clone())
        } else {
            None
        }
    });
    Some((showed, ready))
}

/// The player's quality counters for the transport/status display.
pub(super) fn player_stats(backend: &EditorBackend) -> Option<PlayerStatsView> {
    let playback = backend.playback.as_ref()?;
    let stats = playback.stats();
    Some(PlayerStatsView {
        frames_decoded: stats.frames_decoded,
        frames_shown: stats.frames_shown,
        frames_late: stats.frames_late,
        audio_underruns: stats.audio_underruns,
        lateness_p50_ms: stats.lateness_p50.as_secs_f64() * 1000.0,
        lateness_p95_ms: stats.lateness_p95.as_secs_f64() * 1000.0,
        unsupported_clips: stats.unsupported_clips,
    })
}

// ---- inspector edits -------------------------------------------------------

fn finish_edit(
    result: Result<(), editroom_editor::EditorError>,
    done: &str,
) -> Result<String, String> {
    match result {
        Ok(()) => Ok(done.to_string()),
        Err(error) => Err(error.to_string()),
    }
}

fn resolve_gradable(editor: &Editor, selection: &[ProjectClipId]) -> Option<ProjectClipId> {
    editor
        .project()
        .clips
        .iter()
        .find(|clip| {
            selection.contains(&clip.id)
                && matches!(clip.kind, ProjectClipKind::Video | ProjectClipKind::Image)
                && !editor.project().is_locked(clip.track_id)
        })
        .map(|clip| clip.id)
}

/// Applies one inspector action through the Editor's public API.
pub(super) fn inspector_apply(
    backend: &mut EditorBackend,
    action: &InspectorAction,
) -> Result<String, String> {
    let EditorBackend {
        editor,
        selection,
        playhead,
        ids,
        ..
    } = backend;
    let playhead = *playhead;
    let editor = editor
        .as_mut()
        .ok_or_else(|| "no project is open".to_string())?;
    let transition_target = |clip: u64| -> Result<ProjectClipId, String> {
        ids.clip_by_view
            .get(&clip)
            .copied()
            .ok_or_else(|| "the transition clip is no longer in the document".to_string())
    };
    match action {
        InspectorAction::Grade { field, value } => {
            let clip_id = resolve_gradable(editor, selection)
                .ok_or_else(|| "select a video or image clip to grade".to_string())?;
            let current = editor
                .project()
                .clip(clip_id)
                .and_then(|c| c.grade.clone())
                .unwrap_or_default();
            let (lo, hi) = field.range();
            let value = value.clamp(lo, hi);
            let mut grade = current;
            match field {
                GradeField::Exposure => grade.exposure = value,
                GradeField::Contrast => grade.contrast = value,
                GradeField::Saturation => grade.saturation = value,
                GradeField::Temperature => grade.temperature = value,
                GradeField::Tint => grade.tint = value,
                GradeField::ShadowsLevel => grade.shadows_level = value,
                GradeField::MidtonesLevel => grade.midtones_level = value,
                GradeField::HighlightsLevel => grade.highlights_level = value,
                GradeField::LookIntensity => grade.look_intensity = value,
            }
            finish_edit(
                editor.set_grade(clip_id, Some(grade)),
                &format!("{} {value:.2}", field.label()),
            )
        }
        InspectorAction::Wheel { wheel, x, y } => {
            let clip_id = resolve_gradable(editor, selection)
                .ok_or_else(|| "select a video or image clip to grade".to_string())?;
            let mut grade = editor
                .project()
                .clip(clip_id)
                .and_then(|c| c.grade.clone())
                .unwrap_or_default();
            let (x, y) = clamp_disc(*x, *y);
            let point = WheelPoint { x, y };
            match wheel {
                WheelKind::Shadows => grade.shadows = point,
                WheelKind::Midtones => grade.midtones = point,
                WheelKind::Highlights => grade.highlights = point,
            }
            finish_edit(editor.set_grade(clip_id, Some(grade)), "Grade wheel")
        }
        InspectorAction::Look(look) => {
            let clip_id = resolve_gradable(editor, selection)
                .ok_or_else(|| "select a video or image clip to pick a look".to_string())?;
            let mut grade = editor
                .project()
                .clip(clip_id)
                .and_then(|c| c.grade.clone())
                .unwrap_or_default();
            let look = look.clone().filter(|l| !l.trim().is_empty());
            let done = match &look {
                Some(name) if crate::actions::look_is_lut(name) => {
                    let summary =
                        lut_summary(name).map_err(|error| format!("LUT {name}: {error}"))?;
                    grade.look = Some(name.clone());
                    format!("LUT: {summary}")
                }
                Some(name) => {
                    grade.look = Some(name.clone());
                    format!("Look: {name}")
                }
                None => {
                    grade.look = None;
                    "Look: None".to_string()
                }
            };
            finish_edit(editor.set_grade(clip_id, Some(grade)), &done)
        }
        InspectorAction::SetLut { path } => {
            let clip_id = resolve_gradable(editor, selection)
                .ok_or_else(|| "select a video or image clip to apply a LUT".to_string())?;
            let mut grade = editor
                .project()
                .clip(clip_id)
                .and_then(|c| c.grade.clone())
                .unwrap_or_default();
            match path {
                None => {
                    grade.look = None;
                    finish_edit(editor.set_grade(clip_id, Some(grade)), "LUT cleared")
                }
                Some(raw) => {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        return Err("enter a .cube LUT file path".to_string());
                    }
                    let summary =
                        lut_summary(trimmed).map_err(|error| format!("LUT {trimmed}: {error}"))?;
                    grade.look = Some(trimmed.to_string());
                    finish_edit(
                        editor.set_grade(clip_id, Some(grade)),
                        &format!("LUT: {summary}"),
                    )
                }
            }
        }
        InspectorAction::GradeOff(off) => {
            let clip_id = resolve_gradable(editor, selection)
                .ok_or_else(|| "select a video or image clip".to_string())?;
            let mut grade = editor
                .project()
                .clip(clip_id)
                .and_then(|c| c.grade.clone())
                .unwrap_or_default();
            grade.off = *off;
            finish_edit(
                editor.set_grade(clip_id, Some(grade)),
                if *off { "Grade off" } else { "Grade on" },
            )
        }
        InspectorAction::ResetGrade => {
            let clip_id = resolve_gradable(editor, selection)
                .ok_or_else(|| "select a video or image clip".to_string())?;
            finish_edit(editor.clear_grade(clip_id), "Grade reset")
        }
        InspectorAction::CopyGrade => {
            if editor.copy_grade(selection) {
                Ok("Grade copied".into())
            } else {
                Err("select one video or image clip to copy its grade".into())
            }
        }
        InspectorAction::PasteGrade => {
            if !editor.can_paste_grade(selection) {
                return Err(
                    "nothing to paste (Copy Grade first, or select a gradable clip)".into(),
                );
            }
            let count = editor.paste_grade(selection).map_err(|e| e.to_string())?;
            Ok(if count == 0 {
                "Nothing pasted".into()
            } else {
                format!("Grade pasted onto {count} clip(s)")
            })
        }
        InspectorAction::SetTransitionKind { clip, kind } => {
            let target = transition_target(*clip)?;
            let kind = parse_transition_kind(kind)
                .ok_or_else(|| format!("unknown transition kind {kind:?}"))?;
            let mut transition = editor
                .project()
                .clip(target)
                .and_then(|c| c.transition_in.clone())
                .unwrap_or_default();
            transition.kind = kind;
            finish_edit(
                editor.set_transition(target, Some(transition)),
                &format!("Transition: {}", kind.label()),
            )
        }
        InspectorAction::SetTransitionDuration { clip, duration } => {
            let target = transition_target(*clip)?;
            let mut transition = editor
                .project()
                .clip(target)
                .and_then(|c| c.transition_in.clone())
                .unwrap_or_default();
            transition.duration = duration.clamp(0.05, 10.0);
            finish_edit(
                editor.set_transition(target, Some(transition)),
                &format!("Transition {:.2}s", duration.clamp(0.05, 10.0)),
            )
        }
        InspectorAction::SetTransitionDirection { clip, direction } => {
            let target = transition_target(*clip)?;
            let mut transition = editor
                .project()
                .clip(target)
                .and_then(|c| c.transition_in.clone())
                .unwrap_or_else(|| Transition {
                    kind: TransitionKind::Wipe,
                    ..Transition::default()
                });
            set_wipe_field(&mut transition, Some(direction), None);
            finish_edit(
                editor.set_transition(target, Some(transition)),
                &format!("Wipe direction: {direction}"),
            )
        }
        InspectorAction::SetTransitionSoftness { clip, softness } => {
            let target = transition_target(*clip)?;
            let mut transition = editor
                .project()
                .clip(target)
                .and_then(|c| c.transition_in.clone())
                .unwrap_or_else(|| Transition {
                    kind: TransitionKind::Wipe,
                    ..Transition::default()
                });
            set_wipe_field(&mut transition, None, Some(*softness));
            finish_edit(
                editor.set_transition(target, Some(transition)),
                &format!("Wipe softness {:.0}%", softness.clamp(0.0, 0.95) * 100.0),
            )
        }
        InspectorAction::RemoveTransition { clip } => {
            let target = transition_target(*clip)?;
            finish_edit(editor.remove_transition(target), "Transition removed")
        }
        InspectorAction::AddDissolve => {
            let target = editor
                .add_dissolve(playhead, selection)
                .map_err(|e| e.to_string())?;
            Ok(match target {
                Some(id) => format!(
                    "Dissolve added at {:.2}s",
                    editor.project().clip(id).map(|c| c.start).unwrap_or(0.0)
                ),
                None => "No cut under the playhead to dissolve".into(),
            })
        }
        InspectorAction::SetSpeed(speed) => {
            let speed = speed.clamp(0.1, 10.0);
            let clips: Vec<_> = if selection.is_empty() {
                primary_clip(selection, editor)
                    .map(|c| c.id)
                    .into_iter()
                    .collect()
            } else {
                selection.clone()
            };
            if clips.is_empty() {
                return Err("select a clip to change its speed".into());
            }
            finish_edit(
                editor.set_speed(&clips, speed, false),
                &format!("Speed {:.2}×", speed),
            )
        }
        InspectorAction::SetRamp {
            on,
            start_speed,
            end_speed,
        } => {
            let clip = primary_clip(selection, editor)
                .ok_or_else(|| "select a clip to set a speed ramp".to_string())?;
            let clip_id = clip.id;
            let speed = clip.speed;
            if !on {
                return Err(
                    "Removing a speed ramp has no Editor API yet; set the start/end speeds to 1.0× instead"
                        .into(),
                );
            }
            let len = (clip.duration * clip.speed.max(0.01)).max(0.2);
            let current = clip.ramp.as_ref();
            let points = current
                .map(|r| (r.in_from, r.in_to, r.out_from, r.out_to))
                .unwrap_or((0.0, len * 0.2, len * 0.8, len));
            let start = start_speed
                .or(current.map(|r| r.start_speed))
                .unwrap_or(1.0)
                .clamp(0.1, 10.0);
            let end = end_speed
                .or(current.map(|r| r.end_speed))
                .unwrap_or(1.0)
                .clamp(0.1, 10.0);
            finish_edit(
                editor.set_ramp(&[clip_id], speed, points, start, end, false),
                &format!("Speed ramp {start:.2}× → {end:.2}×"),
            )
        }
        InspectorAction::SetFade {
            target,
            fade_in,
            fade_out,
            in_curve,
            out_curve,
        } => {
            let clip = primary_clip(selection, editor)
                .ok_or_else(|| "select a clip to set its fades".to_string())?;
            let id = match target {
                FadeTarget::Video => video_target(editor, clip),
                FadeTarget::Audio => audio_target(editor, clip),
            }
            .ok_or_else(|| "this clip has no linked audio clip".to_string())?
            .id;
            let current = editor
                .project()
                .clip(id)
                .cloned()
                .ok_or_else(|| "clip missing".to_string())?;
            let fin = fade_in.unwrap_or(current.fade_in);
            let fout = fade_out.unwrap_or(current.fade_out);
            finish_edit(
                editor.set_fade(id, fin, fout, *in_curve, *out_curve),
                &format!("Fades {fin:.2}s / {fout:.2}s"),
            )
        }
        InspectorAction::SetGain(db) => {
            let clip = primary_clip(selection, editor)
                .ok_or_else(|| "select an audio clip to set its gain".to_string())?;
            let id = audio_target(editor, clip)
                .ok_or_else(|| "this clip has no audio".to_string())?
                .id;
            let db = db.clamp(-60.0, 24.0);
            finish_edit(editor.set_clip_gain(id, db), &format!("Gain {db:.1} dB"))
        }
        InspectorAction::SetEqPreset(preset) => {
            let clip = primary_clip(selection, editor)
                .ok_or_else(|| "select an audio clip to set its equalizer".to_string())?;
            let id = audio_target(editor, clip)
                .ok_or_else(|| "this clip has no audio".to_string())?
                .id;
            let eq = preset.map(|index| {
                let p = EqualizerPreset::ALL[index.min(EqualizerPreset::ALL.len() - 1)];
                p.equalizer()
            });
            let done = match preset {
                Some(i) => format!(
                    "EQ: {}",
                    EqualizerPreset::ALL[(*i).min(EqualizerPreset::ALL.len() - 1)].title()
                ),
                None => "EQ off".into(),
            };
            finish_edit(editor.set_eq(id, eq), &done)
        }
        InspectorAction::ToggleEqOn => {
            let clip = primary_clip(selection, editor)
                .ok_or_else(|| "select an audio clip to set its equalizer".to_string())?;
            let id = audio_target(editor, clip)
                .ok_or_else(|| "this clip has no audio".to_string())?
                .id;
            let current = editor
                .project()
                .clip(id)
                .and_then(|c| c.eq.clone())
                .unwrap_or_default();
            let next = Equalizer {
                on: !current.on,
                ..current
            };
            let label = if next.on { "EQ on" } else { "EQ off" };
            finish_edit(editor.set_eq(id, Some(next)), label)
        }
        InspectorAction::TrackSwitch { switch, on, audio } => {
            let clip = primary_clip(selection, editor)
                .ok_or_else(|| "select a clip to change its track".to_string())?;
            let track = if *audio {
                audio_target(editor, clip)
                    .ok_or_else(|| "this clip has no audio track".to_string())?
                    .track_id
            } else {
                clip.track_id
            };
            let sw = match switch {
                TrackSwitchView::Hidden => editroom_editor::TrackSwitch::Hidden,
                TrackSwitchView::Muted => editroom_editor::TrackSwitch::Muted,
                TrackSwitchView::Solo => editroom_editor::TrackSwitch::Solo,
                TrackSwitchView::Locked => editroom_editor::TrackSwitch::Locked,
            };
            finish_edit(
                editor.set_track_switch(track, sw, *on),
                &format!("{switch:?} {}", if *on { "on" } else { "off" }),
            )
        }
        InspectorAction::SetTextString(string) => {
            let clip_id = primary_clip(selection, editor)
                .map(|c| c.id)
                .ok_or_else(|| "select a text clip to edit its text".to_string())?;
            finish_edit(
                editor.set_text_string(clip_id, string.clone()),
                "Title text updated",
            )
        }
        InspectorAction::SetTextFont(font) => {
            let clip_id = primary_clip(selection, editor)
                .map(|c| c.id)
                .ok_or_else(|| "select a text clip to edit its font".to_string())?;
            let mut style = text_style_of(editor, clip_id)?;
            style.font_name = font.clone();
            finish_edit(
                editor.set_text_style(clip_id, style),
                &format!("Font: {font}"),
            )
        }
        InspectorAction::SetTextBold(bold) => {
            let clip_id = primary_clip(selection, editor)
                .map(|c| c.id)
                .ok_or_else(|| "select a text clip to edit its weight".to_string())?;
            let mut style = text_style_of(editor, clip_id)?;
            style.bold = *bold;
            finish_edit(
                editor.set_text_style(clip_id, style),
                if *bold { "Text bold" } else { "Text regular" },
            )
        }
        InspectorAction::SetTextSize(size) => {
            let clip_id = primary_clip(selection, editor)
                .map(|c| c.id)
                .ok_or_else(|| "select a text clip to edit its size".to_string())?;
            let mut style = text_style_of(editor, clip_id)?;
            let (lo, hi) = editroom_editor::document::TEXT_SIZE_RANGE;
            style.size = size.clamp(lo, hi).round();
            finish_edit(
                editor.set_text_style(clip_id, style),
                &format!("Text size {:.0}", size.clamp(lo, hi)),
            )
        }
        InspectorAction::SetTextColor { r, g, b, a } => {
            let clip_id = primary_clip(selection, editor)
                .map(|c| c.id)
                .ok_or_else(|| "select a text clip to edit its colour".to_string())?;
            let mut style = text_style_of(editor, clip_id)?;
            style.color = Rgba {
                r: *r,
                g: *g,
                b: *b,
                a: *a,
            };
            finish_edit(editor.set_text_style(clip_id, style), "Text colour updated")
        }
        InspectorAction::SetTextColorHex(text) => {
            let clip_id = primary_clip(selection, editor)
                .map(|c| c.id)
                .ok_or_else(|| "select a text clip to edit its colour".to_string())?;
            let (r, g, b, a) = crate::inspector::parse_hex_color(text)
                .ok_or_else(|| format!("invalid colour {text:?}: use #RRGGBB or #RRGGBBAA"))?;
            let mut style = text_style_of(editor, clip_id)?;
            style.color = Rgba { r, g, b, a };
            finish_edit(editor.set_text_style(clip_id, style), "Text colour updated")
        }
        InspectorAction::SetTextPosition { x, y } => {
            let clip_id = primary_clip(selection, editor)
                .map(|c| c.id)
                .ok_or_else(|| "select a text clip to edit its position".to_string())?;
            let mut style = text_style_of(editor, clip_id)?;
            if let Some(x) = x {
                style.x = *x;
            }
            if let Some(y) = y {
                style.y = *y;
            }
            let message = format!("Text position {:.2}, {:.2}", style.x, style.y);
            finish_edit(editor.set_text_style(clip_id, style), &message)
        }
        InspectorAction::SetTextTracking(tracking) => {
            let clip_id = primary_clip(selection, editor)
                .map(|c| c.id)
                .ok_or_else(|| "select a text clip to edit its tracking".to_string())?;
            let mut style = text_style_of(editor, clip_id)?;
            style.tracking = tracking.filter(|value| value.abs() > 1e-9);
            let text = style
                .tracking
                .map(|value| format!("{value:.1}%"))
                .unwrap_or_else(|| "0%".into());
            finish_edit(
                editor.set_text_style(clip_id, style),
                &format!("Tracking {text}"),
            )
        }
        InspectorAction::SetTextOutline(on) => {
            let clip_id = primary_clip(selection, editor)
                .map(|c| c.id)
                .ok_or_else(|| "select a text clip to edit its outline".to_string())?;
            let mut style = text_style_of(editor, clip_id)?;
            let mut outline: TextOutline = style.outline.clone().unwrap_or_default();
            outline.on = *on;
            style.outline = Some(outline);
            finish_edit(
                editor.set_text_style(clip_id, style),
                if *on {
                    "Text outline on"
                } else {
                    "Text outline off"
                },
            )
        }
        InspectorAction::SetTextShadow(on) => {
            let clip_id = primary_clip(selection, editor)
                .map(|c| c.id)
                .ok_or_else(|| "select a text clip to edit its shadow".to_string())?;
            let mut style = text_style_of(editor, clip_id)?;
            let mut shadow: TextShadow = style.shadow.clone().unwrap_or_default();
            shadow.on = *on;
            style.shadow = Some(shadow);
            finish_edit(
                editor.set_text_style(clip_id, style),
                if *on {
                    "Text shadow on"
                } else {
                    "Text shadow off"
                },
            )
        }
        InspectorAction::SetTransformScale(scale) => {
            let clip_id = transform_target(editor, selection)?;
            finish_edit(
                editor.set_transform_scale(clip_id, *scale),
                &format!("Scale {:.0}%", scale * 100.0),
            )
        }
        InspectorAction::SetTransformOffset { x, y } => {
            let clip_id = transform_target(editor, selection)?;
            let current = editor
                .project()
                .clip(clip_id)
                .and_then(|c| c.transform.clone())
                .unwrap_or_default();
            let nx = x.unwrap_or(current.x);
            let ny = y.unwrap_or(current.y);
            finish_edit(
                editor.set_transform_offset(clip_id, nx, ny),
                &format!("Position {nx:+.3}, {ny:+.3}"),
            )
        }
        InspectorAction::SetTransformRotation(degrees) => {
            let clip_id = transform_target(editor, selection)?;
            let degrees = degrees.clamp(-360.0, 360.0);
            finish_edit(
                editor.set_transform_rotation(clip_id, degrees),
                &format!("Rotation {degrees:+.0}°"),
            )
        }
        InspectorAction::SetTransformReset => {
            let clip_id = transform_target(editor, selection)?;
            finish_edit(editor.set_transform(clip_id, None), "Transform reset")
        }
        InspectorAction::SetOpacity(percent) => {
            let clip_id = transform_target(editor, selection)?;
            let percent = percent.clamp(0.0, 100.0);
            finish_edit(
                editor.set_opacity(clip_id, percent),
                &format!("Opacity {:.0}%", percent),
            )
        }
        InspectorAction::SetBlendMode(mode) => {
            let clip_id = transform_target(editor, selection)?;
            let mode =
                parse_blend_mode(mode).ok_or_else(|| format!("unknown blend mode {mode:?}"))?;
            finish_edit(
                editor.set_blend_mode(clip_id, mode),
                &format!("Blend: {}", mode.label()),
            )
        }
        InspectorAction::Unsupported(reason) => Err((*reason).to_string()),
    }
}

/// The clip a transform / opacity / blend edit targets: the primary selected
/// clip when it is transformable (the editor rejects others with a reason).
fn transform_target(editor: &Editor, selection: &[ProjectClipId]) -> Result<ProjectClipId, String> {
    primary_clip(selection, editor)
        .map(|c| c.id)
        .ok_or_else(|| "select a video, image or title clip to transform it".to_string())
}

fn text_style_of(editor: &Editor, clip_id: ProjectClipId) -> Result<TextStyle, String> {
    editor
        .project()
        .clip(clip_id)
        .map(|c| c.text.clone())
        .ok_or_else(|| "the text clip is no longer in the document".to_string())
}

/// Parses a blend mode from its snake_case key or its display label.
pub(crate) fn parse_blend_mode(name: &str) -> Option<BlendMode> {
    if let Some(mode) = BlendMode::from_key(name) {
        return Some(mode);
    }
    let wanted: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect();
    const ALL: [BlendMode; 18] = [
        BlendMode::Normal,
        BlendMode::Darken,
        BlendMode::Multiply,
        BlendMode::ColorBurn,
        BlendMode::LinearBurn,
        BlendMode::Lighten,
        BlendMode::Screen,
        BlendMode::ColorDodge,
        BlendMode::Add,
        BlendMode::Overlay,
        BlendMode::SoftLight,
        BlendMode::HardLight,
        BlendMode::Difference,
        BlendMode::Exclusion,
        BlendMode::Hue,
        BlendMode::Saturation,
        BlendMode::Color,
        BlendMode::Luminosity,
    ];
    ALL.into_iter().find(|mode| {
        mode.label()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .flat_map(|c| c.to_lowercase())
            .eq(wanted.chars())
    })
}

fn clamp_disc(x: f64, y: f64) -> (f64, f64) {
    let x = if x.is_finite() { x } else { 0.0 };
    let y = if y.is_finite() { y } else { 0.0 };
    let len = (x * x + y * y).sqrt();
    if len > 1.0 {
        (x / len, y / len)
    } else {
        (x, y)
    }
}

// ---- Magic -----------------------------------------------------------------

/// Plans a prompt with the local rule planner and stores the plan for
/// preview/apply.
pub(super) fn magic_plan(backend: &mut EditorBackend, prompt: &str) -> Result<(), String> {
    backend.magic.prompt = prompt.to_string();
    backend.magic.error = None;
    backend.magic.applied = None;
    let Some(editor) = backend.editor.as_ref() else {
        let msg = crate::i18n::t(crate::i18n::Key::MagicNeedsProject).to_string();
        backend.magic.error = Some(msg.clone());
        return Err(msg);
    };
    let lang = crate::i18n::current();
    backend.magic.provider = crate::i18n::tr(lang, crate::i18n::Key::MagicLocalDefault).to_string();
    backend.magic.providers = provider_statuses(lang);
    backend.magic_providers_stamp = Some(editroom_settings::Settings::current().stamp());
    backend.magic_providers_lang = Some(lang);
    let context = MagicContext::from_project(
        editor.project().clone(),
        prompt,
        backend.playhead,
        backend.selection.clone(),
    );
    let rules = LocalRules;
    match rules.plan(prompt, &context) {
        Ok(plan) => {
            let project = editor.project();
            // The panel renders the app's four-language step descriptions
            // (`i18n::magic::describe_plan`); `editroom_magic::describe_edit`
            // stays the English CLI / MCP / log preview.
            backend.magic.lines = crate::i18n::magic::describe_plan(lang, &plan, Some(project));
            backend.magic_lines_lang = Some(lang);
            backend.magic.planned = true;
            backend.magic.can_apply = !plan.steps.is_empty();
            backend.magic.summary = Some(magic_plan_summary(lang, plan.steps.len()));
            backend.magic_plan = Some(plan);
            if !prompt.trim().is_empty() {
                backend.magic.history.push(prompt.trim().to_string());
                if backend.magic.history.len() > 20 {
                    backend.magic.history.remove(0);
                }
            }
            Ok(())
        }
        Err(error) => {
            let msg = error.to_string();
            backend.magic.planned = false;
            backend.magic.can_apply = false;
            backend.magic.lines.clear();
            backend.magic.summary = None;
            backend.magic.error = Some(msg.clone());
            backend.magic_plan = None;
            Err(msg)
        }
    }
}

/// Refreshes the provider rows whenever the settings file changed (the
/// `magic.*` keys hot reload into `ProviderSettings::from_env`), so editing
/// `magic.baseUrl` / `magic.model` / `magic.remoteEnabled` in the Settings
/// panel shows the new availability at once without a restart.
pub(super) fn ensure_provider_statuses(backend: &mut EditorBackend) {
    let stamp = editroom_settings::Settings::current().stamp();
    let lang = crate::i18n::current();
    if backend.magic_providers_stamp == Some(stamp)
        && backend.magic_providers_lang == Some(lang)
        && !backend.magic.providers.is_empty()
    {
        return;
    }
    if backend.magic_providers_stamp != Some(stamp) {
        // The magic.* settings changed: an old check result (and any check
        // still running against the old settings) is stale.
        backend.magic.provider_check = None;
        backend.magic.provider_checking = None;
        backend.magic_check = None;
    }
    backend.magic_providers_stamp = Some(stamp);
    backend.magic_providers_lang = Some(lang);
    backend.magic.providers = provider_statuses(lang);
    backend.magic.provider = crate::i18n::tr(lang, crate::i18n::Key::MagicLocalDefault).to_string();
}

/// The localized status line of one Magic provider row. The **available**
/// note is a fixed sentence per provider name, so it is localized by a
/// structured match on the name (`ProviderInfo.name`); an unknown provider
/// keeps the backend's own note. The **unavailable** reason is backend free
/// text (`ProviderSettings::available` composes it from the URL / env key /
/// switches) and stays English (see docs/I18N.md "未翻译").
fn provider_status_line(lang: crate::i18n::Lang, info: &ProviderInfo) -> String {
    use crate::i18n::{Key, tr};
    if info.available {
        let key = match info.name.as_str() {
            "local" => Some(Key::MagicProviderNoteLocal),
            "openai-compat" => Some(Key::MagicProviderNoteOpenai),
            "anthropic-compat" => Some(Key::MagicProviderNoteAnthropic),
            "apple-local" => Some(Key::MagicProviderNoteApple),
            _ => None,
        };
        return match key {
            Some(key) => tr(lang, key).to_string(),
            None => info.note.clone(),
        };
    }
    match &info.unavailable_reason {
        Some(reason) => reason.clone(),
        None => {
            let key = match info.name.as_str() {
                "local" => Some(Key::MagicProviderNoteLocal),
                "openai-compat" => Some(Key::MagicProviderNoteOpenai),
                "anthropic-compat" => Some(Key::MagicProviderNoteAnthropic),
                "apple-local" => Some(Key::MagicProviderNoteApple),
                _ => None,
            };
            match key {
                Some(key) => tr(lang, key).to_string(),
                None => info.note.clone(),
            }
        }
    }
}

fn provider_statuses(lang: crate::i18n::Lang) -> Vec<ProviderRowView> {
    let settings = ProviderSettings::from_env();
    settings
        .available()
        .into_iter()
        .map(|info| ProviderRowView {
            name: info.name.clone(),
            remote: info.remote,
            requires_key: info.requires_key,
            available: info.available,
            status: provider_status_line(lang, &info),
        })
        .collect()
}

fn magic_plan_summary(lang: crate::i18n::Lang, steps: usize) -> String {
    use crate::i18n::{Key, tr_plural};
    if steps == 0 {
        crate::i18n::tr(lang, Key::MagicNothingToDo).to_string()
    } else {
        crate::tf!(
            tr_plural(
                lang,
                Key::MagicPlannedStepsOne,
                Key::MagicPlannedStepsOther,
                steps
            ),
            steps
        )
    }
}

/// Re-renders the Magic panel's plan lines (and the planned-steps summary)
/// in the active language when `app.language` changed while a plan is still
/// open. Cheap no-op otherwise (one `Option<Lang>` comparison per refresh).
pub(super) fn ensure_magic_localized(backend: &mut EditorBackend) {
    let lang = crate::i18n::current();
    if backend.magic_lines_lang == Some(lang) {
        return;
    }
    backend.magic_lines_lang = Some(lang);
    if !backend.magic.planned {
        return;
    }
    let Some(plan) = backend.magic_plan.as_ref() else {
        return;
    };
    let project = backend.editor.as_ref().map(|editor| editor.project());
    backend.magic.lines = crate::i18n::magic::describe_plan(lang, plan, project);
    backend.magic.summary = Some(magic_plan_summary(lang, plan.steps.len()));
}

/// Per-address and total connect timeouts of a local-endpoint check: short
/// so the background worker finishes quickly even when a host resolves to
/// several unreachable addresses.
pub(super) const PROBE_ADDR_TIMEOUT: Duration = Duration::from_millis(300);
pub(super) const PROBE_TOTAL_BUDGET: Duration = Duration::from_millis(1200);

/// Validates a provider's configuration (switches, URL, key presence) with
/// `ProviderSettings::build`, and — only for a configured **local** endpoint
/// — probes its TCP ports so a connectivity error is shown. Remote endpoints
/// are never contacted here (no paid service is called automatically). Runs
/// on a worker thread (see [`magic_check_provider`]); pure over its inputs so
/// it is unit-testable without global settings.
pub(super) fn run_provider_check(
    settings: &ProviderSettings,
    name: &str,
) -> Result<String, String> {
    run_provider_check_with(settings, name, probe_local_endpoint)
}

/// [`run_provider_check`] with the TCP probe injected (production uses
/// [`probe_local_endpoint`]; tests pass a fake so no loopback socket is
/// touched — a local proxy or network extension answering loopback connects
/// would otherwise make the tests fail on some machines).
pub(super) fn run_provider_check_with<P>(
    settings: &ProviderSettings,
    name: &str,
    probe: P,
) -> Result<String, String>
where
    P: FnOnce(&str) -> Result<Duration, String>,
{
    settings
        .build(name)
        .map(|_| ())
        .map_err(|error| error.to_string())?;
    if name == "local" {
        return Ok(crate::i18n::t(crate::i18n::Key::MagicCheckLocalReady).to_string());
    }
    match settings.base_url.as_deref() {
        Some(base) if editroom_magic::http::is_local_endpoint(base) => {
            let elapsed = probe(base).map_err(|error| {
                crate::tf!(
                    crate::i18n::t(crate::i18n::Key::MagicCheckConnectError),
                    base,
                    error
                )
            })?;
            Ok(crate::tf!(
                crate::i18n::t(crate::i18n::Key::MagicCheckLocalReachable),
                name,
                base,
                elapsed.as_secs_f64() * 1000.0
            ))
        }
        Some(base) => Ok(crate::tf!(
            crate::i18n::t(crate::i18n::Key::MagicCheckRemoteValid),
            name,
            base
        )),
        None => Ok(crate::tf!(
            crate::i18n::t(crate::i18n::Key::MagicCheckOfficialValid),
            name
        )),
    }
}

/// Starts a provider check on a worker thread (never blocks the UI thread
/// while a TCP probe runs). Returns immediately with a "Checking …" line;
/// [`poll_magic_check`] applies the result on the next refresh.
pub(super) fn magic_check_provider(
    backend: &mut EditorBackend,
    name: &str,
) -> Result<String, String> {
    if backend.magic_check.is_some() {
        return Err("a provider check is already running".to_string());
    }
    let settings = ProviderSettings::from_env();
    let provider = name.to_string();
    let worker_provider = provider.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("editroom-magic-check".to_string())
        .spawn(move || {
            let _ = tx.send(run_provider_check(&settings, &worker_provider));
        })
        .map_err(|error| format!("cannot start the provider check worker: {error}"))?;
    backend.magic_check = Some((provider.clone(), rx));
    backend.magic.provider_check = None;
    backend.magic.provider_checking = Some(provider.clone());
    Ok(format!("Checking {provider}…"))
}

/// Polls a running provider check (called from `EditorBackend::refresh`).
pub(super) fn poll_magic_check(backend: &mut EditorBackend) {
    let Some((name, rx)) = &backend.magic_check else {
        return;
    };
    let result = match rx.try_recv() {
        Ok(result) => Some(result),
        Err(std::sync::mpsc::TryRecvError::Empty) => None,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(
            "the provider check worker stopped without a result".to_string(),
        )),
    };
    let Some(result) = result else {
        return;
    };
    let name = name.clone();
    backend.magic_check = None;
    backend.magic.provider_checking = None;
    match result {
        Ok(message) => {
            backend.magic.provider_check = Some((name, true, message.clone()));
            backend.magic.error = None;
            backend.status = Some(message);
        }
        Err(message) => {
            backend.magic.provider_check = Some((name.clone(), false, message.clone()));
            backend.magic.error = Some(message.clone());
            backend.status = Some(format!("Magic {name}: {message}"));
        }
    }
}

/// Resolves a local endpoint URL to every socket address of its host:port
/// (the scheme's default port when none is written).
pub(super) fn local_endpoint_addresses(url: &str) -> Result<Vec<std::net::SocketAddr>, String> {
    use std::net::ToSocketAddrs;
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| "URL has no scheme".to_string())?;
    let authority = rest.split('/').next().unwrap_or(rest);
    let default_port = if scheme.eq_ignore_ascii_case("https") {
        443
    } else if scheme.eq_ignore_ascii_case("http") {
        80
    } else {
        return Err(format!(
            "unsupported URL scheme {scheme:?} (only http:// and https://)"
        ));
    };
    let authority = if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{authority}:{default_port}")
    };
    let addresses: Vec<std::net::SocketAddr> = authority
        .to_socket_addrs()
        .map_err(|error| format!("cannot resolve {authority}: {error}"))?
        .collect();
    if addresses.is_empty() {
        return Err(format!("{authority} resolved to no address"));
    }
    Ok(addresses)
}

/// Tries every resolved address within the per-address and total timeouts;
/// the first successful connect wins, otherwise the last error (or the
/// exhausted budget) is returned.
pub(super) fn probe_addresses(
    addresses: &[std::net::SocketAddr],
    per_address: Duration,
    budget: Duration,
) -> Result<Duration, String> {
    probe_addresses_with(addresses, per_address, budget, |address, timeout| {
        std::net::TcpStream::connect_timeout(&address, timeout).map(|_| ())
    })
}

/// [`probe_addresses`] with the connect step injected: `connect` gets each
/// address and its per-attempt timeout (`per_address` clipped to the
/// remaining budget) and reports `Ok(())` as a connection. Production
/// passes `TcpStream::connect_timeout`; tests pass a fake so refusal,
/// timeout, fallback and budget-exhaustion messages are asserted without
/// touching a real loopback port.
pub(super) fn probe_addresses_with<F>(
    addresses: &[std::net::SocketAddr],
    per_address: Duration,
    budget: Duration,
    mut connect: F,
) -> Result<Duration, String>
where
    F: FnMut(std::net::SocketAddr, Duration) -> std::io::Result<()>,
{
    if addresses.is_empty() {
        return Err("resolved to no address".to_string());
    }
    let started = std::time::Instant::now();
    let mut last_error = String::new();
    for &address in addresses {
        let elapsed = started.elapsed();
        if elapsed >= budget {
            return Err(format!(
                "probe budget ({:.0} ms) exhausted; last error: {last_error}",
                budget.as_secs_f64() * 1000.0
            ));
        }
        let remaining = budget.saturating_sub(elapsed);
        let timeout = per_address.min(remaining).max(Duration::from_millis(1));
        match connect(address, timeout) {
            Ok(()) => return Ok(started.elapsed()),
            Err(error) => last_error = format!("{address}: {error}"),
        }
    }
    Err(last_error)
}

/// A short TCP probe of a local endpoint (every resolved address).
pub(super) fn probe_local_endpoint(url: &str) -> Result<Duration, String> {
    let addresses = local_endpoint_addresses(url)?;
    probe_addresses(&addresses, PROBE_ADDR_TIMEOUT, PROBE_TOTAL_BUDGET)
}

/// Applies the stored plan to the open Editor through
/// `editroom_magic::apply_plan`, reporting applied/unsupported steps and the
/// undo steps actually taken.
pub(super) fn magic_apply(backend: &mut EditorBackend) -> Result<(), String> {
    let Some(plan) = backend.magic_plan.take() else {
        let msg = "No Magic plan is waiting: plan a prompt first".to_string();
        backend.magic.error = Some(msg.clone());
        return Err(msg);
    };
    let Some(editor) = backend.editor.as_mut() else {
        let msg = crate::i18n::t(crate::i18n::Key::MagicNeedsProject).to_string();
        backend.magic.error = Some(msg.clone());
        return Err(msg);
    };
    match editroom_magic::apply_plan(editor, &plan) {
        Ok(report) => {
            let mut line = format!(
                "Applied {} step(s) · {} unsupported · {} undo step(s)",
                report.applied_steps, report.unsupported_steps, report.undo_steps
            );
            let unsupported = report.unsupported();
            if let Some((index, reason)) = unsupported.first() {
                line.push_str(&format!(" · step {} unsupported: {reason}", index + 1));
            }
            if !report.matches_target {
                line.push_str(" · document differs from the draft target");
            }
            backend.magic.applied = Some(line.clone());
            backend.magic.summary = Some(line.clone());
            backend.magic.can_apply = false;
            backend.magic.planned = false;
            backend.magic.lines.clear();
            backend.status = Some(format!("Magic: {line}"));
            Ok(())
        }
        Err(error) => {
            let msg = error.to_string();
            backend.magic.error = Some(msg.clone());
            backend.status = Some(format!("Magic failed: {msg}"));
            Err(msg)
        }
    }
}

pub(super) fn magic_cancel(backend: &mut EditorBackend) {
    backend.magic_plan = None;
    backend.magic.planned = false;
    backend.magic.can_apply = false;
    backend.magic.lines.clear();
    backend.magic.summary = None;
    backend.magic.error = None;
}

// ---- relink, export, script state -------------------------------------------

pub(super) fn relink(
    backend: &mut EditorBackend,
    library_id: u64,
    path: &Path,
) -> Result<String, String> {
    let asset = backend
        .ids
        .asset_by_view
        .get(&library_id)
        .copied()
        .ok_or_else(|| "unknown library item".to_string())?;
    let editor = backend
        .editor
        .as_mut()
        .ok_or_else(|| "no project is open".to_string())?;
    editor
        .relink(asset, path)
        .map_err(|error| error.to_string())?;
    backend.offline_revision = None;
    Ok(format!("Relinked to {}", path.display()))
}

pub(super) fn start_export_request(
    backend: &mut EditorBackend,
    request: ExportRequest,
) -> Result<(), String> {
    if let Some(job) = &backend.composed_export
        && !job.is_finished()
    {
        return Err(format!(
            "an export to {} is already running",
            job.output().display()
        ));
    }
    let (project, project_path) = {
        let editor = backend
            .editor
            .as_ref()
            .ok_or_else(|| "no project is open".to_string())?;
        (
            editor.project().clone(),
            editor.project_path().map(Path::to_path_buf),
        )
    };
    let caption_blocks = super::captions::blocks_for_export(backend);
    if !caption_blocks.is_empty() && super::captions::job_running(backend) {
        eprintln!(
            "editroom-app: captions: exporting with the transcripts loaded so far (transcription still running)"
        );
    }
    let job = start_composed_export(project, project_path, request, caption_blocks)?;
    backend.composed_export = Some(job);
    backend.status = None;
    Ok(())
}

pub(super) fn export_running(backend: &EditorBackend) -> bool {
    backend
        .composed_export
        .as_ref()
        .is_some_and(|job| !job.is_finished())
        || backend
            .export
            .as_ref()
            .is_some_and(|job| !job.is_finished())
}

pub(super) fn cancel_export(backend: &EditorBackend) {
    if let Some(job) = &backend.composed_export {
        job.cancel();
    }
    if let Some(job) = &backend.export {
        job.cancel();
    }
}

/// Whether background work has settled for the E2E script.
pub(super) fn script_is_idle(backend: &EditorBackend) -> bool {
    if backend.io.is_some()
        || backend.media_io.is_some()
        || backend.magic_check.is_some()
        || backend.search_job.is_some()
        || super::captions::job_running(backend)
    {
        return false;
    }
    if export_running(backend) {
        return false;
    }
    if let Some(editor) = &backend.editor
        && editor.pending_jobs() > 0
    {
        return false;
    }
    if backend.composed_mode {
        let Some(editor) = &backend.editor else {
            return true;
        };
        let caption_key = super::captions::overlay_key(backend);
        let want = (
            editor.revision(),
            backend.playhead.max(0.0).to_bits(),
            caption_key,
        );
        let have = backend
            .preview_image
            .as_ref()
            .is_some_and(|(r, tb, cb, _)| (*r, *tb, *cb) == want);
        let failed = backend
            .preview_failed
            .as_ref()
            .is_some_and(|(r, tb, cb, _)| (*r, *tb, *cb) == want);
        if !have && !failed {
            return false;
        }
    }
    true
}

fn json_clip(clip: &ClipView) -> serde_json::Value {
    serde_json::json!({
        "id": clip.id,
        "name": clip.name,
        "kind": match clip.kind {
            crate::view_model::ClipKind::Video => "video",
            crate::view_model::ClipKind::Audio => "audio",
            crate::view_model::ClipKind::Text => "text",
        },
        "start": clip.start,
        "duration": clip.duration,
        "speed_percent": clip.speed_percent,
        "offline": clip.offline,
        "graded": clip.graded,
        "selected": clip.selected,
        "transition": clip.transition_kind,
        "freeze": clip.freeze,
        "reversed": clip.reversed,
        "text": clip.text_string,
        "gain_db": clip.gain_db,
        "fade_in": clip.fade_in,
        "fade_out": clip.fade_out,
        "ramp": clip.ramp,
        "linked": clip.linked.is_some(),
    })
}

/// The JSON snapshot the E2E script's `assert` lines read.
pub(super) fn script_state(backend: &EditorBackend, view: &WorkspaceView) -> serde_json::Value {
    let clips: Vec<serde_json::Value> = view.timeline.clips.iter().map(json_clip).collect();
    let tracks: Vec<serde_json::Value> = view
        .timeline
        .tracks
        .iter()
        .map(|t| {
            serde_json::json!({
                "label": t.label,
                "name": t.name,
                "kind": if t.kind == crate::view_model::TrackKind::Audio { "audio" } else { "video" },
                "muted": t.muted,
                "solo": t.solo,
                "hidden": t.hidden,
                "locked": t.locked,
                "gain_db": t.gain_db,
                "duck_under": t.duck_under,
                "duck_db": t.duck_db,
            })
        })
        .collect();
    let markers: Vec<serde_json::Value> = view
        .timeline
        .markers
        .iter()
        .map(|m| serde_json::json!({"time": m.time, "name": m.name, "tint": m.tint}))
        .collect();
    let detail = view.inspector.detail.as_ref();
    let grade = detail.map(|d| {
        serde_json::json!({
            "exposure": d.grade.exposure,
            "contrast": d.grade.contrast,
            "saturation": d.grade.saturation,
            "temperature": d.grade.temperature,
            "tint": d.grade.tint,
            "look": d.grade.look,
            "look_intensity": d.grade.look_intensity,
            "off": d.grade.off,
            "graded": d.grade.graded,
            "shadows": [d.grade.shadows.0, d.grade.shadows.1],
        })
    });
    let transition = detail.and_then(|d| d.transition.as_ref()).map(|t| {
        serde_json::json!({
            "kind": t.kind,
            "duration": t.duration,
            "direction": t.direction,
            "softness": t.softness,
        })
    });
    let lut = detail.and_then(|d| d.lut.as_ref()).map(|lut| {
        serde_json::json!({
            "path": lut.path,
            "ok": lut.ok,
            "summary": lut.summary,
        })
    });
    let text = detail.and_then(|d| d.text.as_ref()).map(|t| {
        serde_json::json!({
            "string": t.string,
            "font_name": t.font_name,
            "bold": t.bold,
            "size": t.size,
            "x": t.x,
            "y": t.y,
            "tracking": t.tracking,
            "outline_on": t.outline_on,
            "shadow_on": t.shadow_on,
        })
    });
    let transform = detail.and_then(|d| d.transform.as_ref()).map(|t| {
        serde_json::json!({
            "scale": t.scale,
            "x": t.x,
            "y": t.y,
            "rotation": t.rotation,
            "opacity": t.opacity,
            "blend": t.blend,
            "blend_mode": t.blend_mode,
            "blend_on": t.blend_on,
        })
    });
    let eq = detail.map(|d| {
        serde_json::json!({
            "on": d.eq_on,
            "preset": d.eq_preset,
            "bass": d.eq_bass,
            "mid": d.eq_mid,
            "treble": d.eq_treble,
            "cut_rumble": d.eq_cut_rumble,
        })
    });
    let export = view.export.as_ref().map(|e| {
        let (state, message) = match &e.phase {
            crate::view_model::ExportPhase::Running => ("running", String::new()),
            crate::view_model::ExportPhase::Done(msg) => ("done", msg.clone()),
            crate::view_model::ExportPhase::Failed(err) => ("failed", err.clone()),
        };
        serde_json::json!({
            "output": e.output,
            "progress": e.progress,
            "state": state,
            "message": message,
        })
    });
    let in_out = backend
        .editor
        .as_ref()
        .map(|editor| {
            serde_json::json!({
                "in_point": editor.project().in_point,
                "out_point": editor.project().out_point,
                "revision": editor.revision(),
                "dirty": editor.is_dirty(),
                "title": editor.title(),
                "width": editor.project().width,
                "height": editor.project().height,
                "fps": editor.project().fps,
                "can_undo": editor.can_undo(),
                "can_redo": editor.can_redo(),
            })
        })
        .unwrap_or(serde_json::Value::Null);
    let captions = {
        let c = &view.captions;
        let status = match &c.status {
            crate::view_model::CaptionStatusView::Off => "off",
            crate::view_model::CaptionStatusView::Unavailable { .. } => "unavailable",
            crate::view_model::CaptionStatusView::Listening { .. } => "listening",
            crate::view_model::CaptionStatusView::Ready => "ready",
            crate::view_model::CaptionStatusView::NoSpeech => "no_speech",
            crate::view_model::CaptionStatusView::Error { .. } => "error",
        };
        let reason = match &c.status {
            crate::view_model::CaptionStatusView::Unavailable { reason }
            | crate::view_model::CaptionStatusView::Error { reason } => Some(reason.clone()),
            _ => None,
        };
        let (done, total) = match &c.status {
            crate::view_model::CaptionStatusView::Listening { done, total } => {
                (Some(*done), Some(*total))
            }
            _ => (None, None),
        };
        let style = &c.style;
        let align = match style.alignment() {
            editroom_project::captions::CaptionAlign::Left => "left",
            editroom_project::captions::CaptionAlign::Center => "center",
            editroom_project::captions::CaptionAlign::Right => "right",
        };
        serde_json::json!({
            "present": c.present,
            "hidden": c.hidden,
            "count": c.blocks.len(),
            "status": status,
            "reason": reason,
            "done": done,
            "total": total,
            "style": {
                "size": style.size,
                "y": style.y,
                "highlight": style.highlight,
                "text_color": [style.text_color.r, style.text_color.g, style.text_color.b, style.text_color.a],
                "highlight_color": [style.highlight_color.r, style.highlight_color.g, style.highlight_color.b, style.highlight_color.a],
                "outline": style.outline,
                "outline_color": [style.outline_color.r, style.outline_color.g, style.outline_color.b, style.outline_color.a],
                "font_name": style.font_name,
                "bold": style.bold,
                "bold_effective": style.is_bold(),
                "tracking": style.tracking,
                "shadow": style.shadow.as_ref().map(|s| serde_json::json!({
                    "on": s.on,
                    "color": [s.color.r, s.color.g, s.color.b, s.color.a],
                    "opacity": s.opacity,
                    "blur": s.blur,
                    "distance": s.distance,
                    "angle": s.angle,
                })),
                "align": align,
                "x": style.x,
                "reveal": style.reveals(),
            },
            "blocks": c.blocks.iter().map(|b| serde_json::json!({
                "id": b.id,
                "clip_id": b.clip_id,
                "start": b.start,
                "end": b.end,
                "text": b.text,
                "words": b.words.iter().map(|w| serde_json::json!({
                    "start": w.start,
                    "end": w.end,
                    "text": w.text,
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "notes": c.notes,
        })
    };
    let mut root = serde_json::json!({
        "project_name": view.project_name,
        "saved": view.saved,
        "dirty": !view.saved,
        "empty": view.empty,
        "editable": view.editable,
        "duration": view.timeline.duration,
        "playhead": view.transport.position,
        "selection_count": view.timeline.clips.iter().filter(|c| c.selected).count(),
        "clip_count": view.timeline.clips.len(),
        "marker_count": view.timeline.markers.len(),
        "clips": clips,
        "tracks": tracks,
        "markers": markers,
        "grade": grade,
        "lut": lut,
        "transition": transition,
        "text": text,
        "transform": transform,
        "library": view.library.iter().map(|item| serde_json::json!({
            "id": item.id,
            "name": item.name,
            "offline": item.offline,
            "path": item.path,
            "kind": match item.kind {
                crate::view_model::LibraryKind::Video => "video",
                crate::view_model::LibraryKind::Audio => "audio",
                crate::view_model::LibraryKind::Image => "image",
            },
            "matches_sequence": item.matches_sequence,
            "used_clips": item.used_clips,
        })).collect::<Vec<_>>(),
        "folders": view.folders.iter().map(|folder| serde_json::json!({
            "path": folder.path,
            "name": folder.name,
            "missing": folder.missing,
        })).collect::<Vec<_>>(),
        "eq": eq,
        "gain_db": detail.map(|d| d.gain_db),
        "speed": detail.map(|d| d.speed),
        "status": view.status,
        "export": export,
        "model": in_out,
        "player_stats": view.player_stats.as_ref().map(|s| serde_json::json!({
            "frames_decoded": s.frames_decoded,
            "frames_shown": s.frames_shown,
            "frames_late": s.frames_late,
            "audio_underruns": s.audio_underruns,
        })),
        "search": {
            "query": view.search.query,
            "hit_count": view.search.hits.len(),
            "degraded": view.search.degraded,
            "reason": view.search.reason,
            "transcript_status": view.search.transcript_status,
            "transcript_available": view.search.transcript_available,
            "tagger_status": view.search.tagger_status,
            "tagger_available": view.search.tagger_available,
            "searched_tags": view.search.searched_tags,
            "searched_transcript": view.search.searched_transcript,
            "analyzing": view.search.analyzing,
            "analyzed": view.search.analyzed,
            "total": view.search.total,
            "note_count": view.search.notes.len(),
        },
        "audio_scrub": super::scrub::scrub_state(backend),
        "captions": captions,
        "magic": {
            "planned": view.magic.planned,
            "can_apply": view.magic.can_apply,
            "steps": view.magic.lines.len(),
            "summary": view.magic.summary,
            "applied": view.magic.applied,
            "error": view.magic.error,
            "provider": view.magic.provider,
            "providers": view.magic.providers.iter().map(|p| serde_json::json!({
                "name": p.name,
                "remote": p.remote,
                "available": p.available,
                "status": p.status,
            })).collect::<Vec<_>>(),
            "provider_check": view.magic.provider_check.as_ref().map(|(name, ok, message)| serde_json::json!({
                "name": name,
                "ok": ok,
                "message": message,
            })),
            "provider_checking": view.magic.provider_checking,
        },
    });
    if let Some(obj) = root.as_object_mut() {
        obj.insert(
            "search_view".into(),
            serde_json::json!({
                "query": view.search.query,
                "hits": view.search.hits.iter().map(|h| serde_json::json!({
                    "name": h.name,
                    "sources": h.sources,
                    "snippet": h.snippet,
                    "score": h.score,
                })).collect::<Vec<_>>(),
            }),
        );
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_addr(port: u16) -> std::net::SocketAddr {
        std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port))
    }

    #[test]
    fn probe_addresses_with_reports_refusal_timeout_fallback_and_budget() {
        let first = fake_addr(41001);
        let second = fake_addr(41002);
        // Connection refused: the error names the address and the OS error.
        let err = probe_addresses_with(
            &[first],
            Duration::from_millis(200),
            Duration::from_millis(500),
            |_, _| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::ConnectionRefused,
                    "connection refused",
                ))
            },
        )
        .expect_err("refused");
        assert!(err.contains(&first.to_string()), "{err}");
        assert!(err.contains("connection refused"), "{err}");
        // A timed-out connect: same wording with the timeout error.
        let err = probe_addresses_with(
            &[first],
            Duration::from_millis(50),
            Duration::from_millis(500),
            |_, _| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "timed out",
                ))
            },
        )
        .expect_err("timeout");
        assert!(err.contains(&first.to_string()), "{err}");
        assert!(err.contains("timed out"), "{err}");
        // The first address refuses, the second succeeds: every address is
        // tried in order, with the per-address timeout handed to connect.
        let mut calls = Vec::new();
        let mut timeouts = Vec::new();
        let ok = probe_addresses_with(
            &[first, second],
            Duration::from_millis(200),
            Duration::from_millis(800),
            |address, timeout| {
                calls.push(address);
                timeouts.push(timeout);
                if address == first {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::ConnectionRefused,
                        "connection refused",
                    ))
                } else {
                    Ok(())
                }
            },
        );
        assert!(ok.is_ok(), "second address opened: {ok:?}");
        assert_eq!(calls, vec![first, second], "tried in order");
        assert_eq!(timeouts[0], Duration::from_millis(200));
        // An empty list is refused, never panics.
        assert!(
            probe_addresses_with(
                &[],
                Duration::from_millis(10),
                Duration::from_millis(10),
                |_, _| Ok(())
            )
            .is_err()
        );
        // A zero budget is exhausted before the first connect runs.
        let mut attempted = false;
        let err = probe_addresses_with(
            &[first, second],
            Duration::from_millis(50),
            Duration::ZERO,
            |_, _| {
                attempted = true;
                Ok(())
            },
        )
        .expect_err("zero budget");
        assert!(!attempted, "no connect when the budget is already spent");
        assert!(err.contains("probe budget (0 ms) exhausted"), "{err}");
        // A budget that runs out after the first address reports the
        // exhausted budget and keeps the last error.
        let err = probe_addresses_with(
            &[first, second],
            Duration::from_millis(1),
            Duration::from_millis(1),
            |_, _| {
                std::thread::sleep(Duration::from_millis(10));
                Err(std::io::Error::new(
                    std::io::ErrorKind::ConnectionRefused,
                    "first refused",
                ))
            },
        )
        .expect_err("budget exhausted");
        assert!(err.contains("probe budget (1 ms) exhausted"), "{err}");
        assert!(err.contains(&first.to_string()), "{err}");
        assert!(err.contains("first refused"), "{err}");
    }

    #[test]
    fn local_endpoint_addresses_parses_host_and_default_port() {
        let addrs = local_endpoint_addresses("http://127.0.0.1:9/mcp").expect("addresses");
        assert_eq!(addrs[0].port(), 9);
        let default_port = local_endpoint_addresses("http://127.0.0.1/v1").expect("addresses");
        assert_eq!(default_port[0].port(), 80);
        let https = local_endpoint_addresses("https://localhost").expect("addresses");
        assert_eq!(https[0].port(), 443);
        assert!(!https.is_empty());
        assert!(local_endpoint_addresses("ftp://x").is_err());
        assert!(local_endpoint_addresses("not a url").is_err());
    }

    #[test]
    fn magic_provider_status_lines_are_localized_by_provider_name() {
        use crate::i18n::{Key, Lang, tr};
        use editroom_magic::ProviderInfo;
        let info = |name: &str, available: bool, reason: Option<&str>| ProviderInfo {
            name: name.to_string(),
            remote: false,
            requires_key: false,
            available,
            default_model: String::new(),
            note: "backend note".to_string(),
            unavailable_reason: reason.map(str::to_string),
        };
        for lang in Lang::ALL {
            assert_eq!(
                provider_status_line(lang, &info("local", true, None)),
                tr(lang, Key::MagicProviderNoteLocal)
            );
            assert_eq!(
                provider_status_line(lang, &info("openai-compat", true, None)),
                tr(lang, Key::MagicProviderNoteOpenai)
            );
            assert_eq!(
                provider_status_line(lang, &info("anthropic-compat", true, None)),
                tr(lang, Key::MagicProviderNoteAnthropic)
            );
            assert_eq!(
                provider_status_line(lang, &info("apple-local", true, None)),
                tr(lang, Key::MagicProviderNoteApple)
            );
        }
        assert_ne!(
            provider_status_line(Lang::ZhHans, &info("local", true, None)),
            provider_status_line(Lang::En, &info("local", true, None))
        );
        assert_eq!(
            provider_status_line(Lang::Ja, &info("local", true, None)),
            "オフラインのルールプランナー。データはこのマシンから出ません。決定的です"
        );
        // The unavailable reason is backend free text: kept verbatim.
        let reason = "openai-compat: set OPENAI_API_KEY in the environment (keys are never stored or printed)";
        assert_eq!(
            provider_status_line(Lang::Ja, &info("openai-compat", false, Some(reason))),
            reason
        );
        // An unknown provider name falls back to the backend's own note.
        assert_eq!(
            provider_status_line(Lang::Ja, &info("future-provider", true, None)),
            "backend note"
        );
    }

    #[test]
    fn run_provider_check_validates_configuration_and_probes_local_endpoints() {
        // A fake probe: no loopback socket is touched, so an intercepting
        // proxy/network extension answering loopback connects cannot break
        // the test. The probes below assert the messages callers see.
        let mut settings = ProviderSettings::default();
        let mut probed = Vec::new();
        let ok = run_provider_check_with(&settings, "local", |url| {
            probed.push(url.to_string());
            Ok(Duration::from_millis(1))
        })
        .expect("local");
        assert!(ok.contains("local rules"), "{ok}");
        assert!(probed.is_empty(), "the local rules provider is not probed");
        // Remote endpoints are off by default: the build refuses with the
        // reason instead of contacting anything.
        let err = run_provider_check_with(&settings, "openai-compat", |_| {
            panic!("a configuration error must not probe")
        })
        .unwrap_err();
        assert!(err.contains("remote"), "{err}");
        settings.remote_enabled = true;
        let err = run_provider_check_with(&settings, "openai-compat", |_| {
            panic!("a missing key must not probe")
        })
        .unwrap_err();
        assert!(err.contains("OPENAI_API_KEY"), "{err}");
        settings.remote_enabled = false;
        // A local endpoint that answers: reachable with the elapsed time.
        let base = "http://127.0.0.1:11434/v1";
        settings.base_url = Some(base.to_string());
        let ok = run_provider_check_with(&settings, "openai-compat", |url| {
            assert_eq!(url, base);
            Ok(Duration::from_millis(2))
        })
        .expect("local endpoint");
        assert!(ok.contains("reachable"), "{ok}");
        assert!(ok.contains(base), "{ok}");
        // A local endpoint that refuses: the connectivity error names the
        // URL and the underlying probe error.
        let err = run_provider_check_with(&settings, "openai-compat", |url| {
            assert_eq!(url, base);
            Err(format!("{url}: connection refused"))
        })
        .unwrap_err();
        assert!(err.contains("connectivity error"), "{err}");
        assert!(err.contains(base), "{err}");
        assert!(err.contains("connection refused"), "{err}");
        // An unknown provider is refused before any probe.
        let err = run_provider_check_with(&settings, "unknown-provider", |_| {
            panic!("an unknown provider must not probe")
        })
        .unwrap_err();
        assert!(!err.is_empty());
        // A remote (non-local) endpoint is never contacted.
        let remote = "https://example.invalid/v1";
        settings.base_url = Some(remote.to_string());
        settings.remote_enabled = false;
        let err = run_provider_check_with(&settings, "openai-compat", |_| {
            panic!("a remote endpoint must never be probed")
        })
        .unwrap_err();
        assert!(err.contains("remote"), "{err}");
    }

    #[test]
    fn a_settings_change_clears_the_old_provider_check() {
        let mut backend = super::super::EditorBackend::new(Editor::empty());
        backend.magic.provider_check =
            Some(("openai-compat".to_string(), false, "old".to_string()));
        backend.magic.provider_checking = Some("openai-compat".to_string());
        backend.magic_providers_stamp = None;
        ensure_provider_statuses(&mut backend);
        assert!(backend.magic.provider_check.is_none());
        assert!(backend.magic.provider_checking.is_none());
        assert!(
            backend
                .magic
                .providers
                .iter()
                .any(|provider| provider.name == "openai-compat")
        );
        // The same stamp keeps a fresh check result on the next refresh.
        backend.magic.provider_check = Some(("local".to_string(), true, "ok".to_string()));
        ensure_provider_statuses(&mut backend);
        assert!(backend.magic.provider_check.is_some());
    }
}

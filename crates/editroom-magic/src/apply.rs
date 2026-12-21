//! Applying a plan to an open [`Editor`] through its public API.
//!
//! The original applies a plan to an open editor with one `model.mutate { … }`
//! — one undo step. The editor core now has [`Editor::apply_project`]: it
//! replaces the whole project document as a single undo step labelled with
//! the plan's undo label, so this module applies every step to a draft copy
//! with [`crate::draft::apply_plan_draft`] and hands the result to the editor
//! once. All 24 [`MagicEdit`] variants therefore take effect through the
//! `Editor` path, and one undo restores the document from before the plan.
//!
//! The one setting that is not part of the project document — the export
//! loudness target (`MagicEdit::SetLoudness`) — is applied to the editor's
//! [`Editor::set_loudness_target`] / [`Editor::set_true_peak`] after the
//! document swap (export settings are not undo steps in the original either).
//!
//! The report still lists every step: whether the step changed the document
//! (`applied`), was a no-op (`unchanged`); `unsupported_steps` stays in the
//! struct for API compatibility and is `0` for plans that validate.

use editroom_editor::Editor;
use editroom_project::Project;
use serde::{Deserialize, Serialize};

use crate::draft::{apply_edit, apply_plan_draft, project_fingerprint};
use crate::error::Result;
use crate::ir::{MagicEdit, MagicPlan};

/// What happened to one plan step when applied to an [`Editor`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StepOutcome {
    pub index: usize,
    pub label: String,
    pub preview: String,
    /// `"applied"`, `"unchanged"` or `"unsupported"`.
    pub status: String,
    /// Undo steps this step added to the editor's history. The whole plan is
    /// one step now, attributed to the last step that changed the document.
    pub undo_steps: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The outcome of applying a plan to an [`Editor`].
#[derive(Clone, Debug)]
pub struct ApplyReport {
    pub undo_label: String,
    /// The document the plan produces on a draft copy (the editor now holds
    /// this project when `matches_target` is true).
    pub target_project: Project,
    pub steps: Vec<StepOutcome>,
    pub applied_steps: usize,
    pub unsupported_steps: usize,
    /// Undo steps the plan added to the editor's history: 1 when the
    /// document changed, 0 when the plan was a no-op.
    pub undo_steps: usize,
    /// Whether the editor's document now equals the draft's target
    /// (compared without clip/track ids).
    pub matches_target: bool,
}

impl ApplyReport {
    /// The unsupported steps as `(index, reason)` pairs.
    pub fn unsupported(&self) -> Vec<(usize, &str)> {
        self.steps
            .iter()
            .filter(|step| step.status == "unsupported")
            .map(|step| (step.index, step.reason.as_deref().unwrap_or("unsupported")))
            .collect()
    }
}

/// Applies every step of `plan` to `editor` as **one undo step** labelled
/// with the plan's undo label (original one `model.mutate`). The document is
/// first built on a draft copy; on any error the editor is untouched and the
/// error is returned. Export loudness settings in the plan are applied to the
/// editor's export settings.
pub fn apply_plan(editor: &mut Editor, plan: &MagicPlan) -> Result<ApplyReport> {
    plan.validate()?;
    // Export loudness is editor state (not the project document): validate
    // its range up front like the exporter does (-70…0 LUFS, ≤ 0 dBTP).
    let mut loudness: Option<(f64, f64)> = None;
    for step in &plan.steps {
        if let MagicEdit::SetLoudness {
            target_lufs,
            true_peak_db,
        } = &step.edit
        {
            if !target_lufs.is_finite() || !(-70.0..=0.0).contains(target_lufs) {
                return Err(crate::MagicError::InvalidPlan(format!(
                    "loudness target {target_lufs} LUFS is outside the measurable range (−70…0)"
                )));
            }
            if !true_peak_db.is_finite() || *true_peak_db > 0.0 {
                return Err(crate::MagicError::InvalidPlan(format!(
                    "true-peak ceiling {true_peak_db} dBTP must be finite and at most 0 dBTP"
                )));
            }
            loudness = Some((*target_lufs, *true_peak_db));
        }
    }
    let base = editor.project().clone();
    let target_project = apply_plan_draft(&base, plan)?;
    target_project.to_json().map_err(|error| {
        crate::MagicError::InvalidPlan(format!("the plan produces an invalid project: {error}"))
    })?;
    let label = plan.undo_label(plan.prompt.as_deref().unwrap_or(""));

    // Per-step outcome: apply each edit in order to a scratch copy so the
    // report says which steps changed anything (a step that changes nothing
    // is `unchanged`, like the original's early return on `p == project`).
    let mut scratch = base.clone();
    let mut outcomes: Vec<StepOutcome> = Vec::with_capacity(plan.steps.len());
    let mut last_changed: Option<usize> = None;
    for (index, step) in plan.steps.iter().enumerate() {
        let step_label = if step.label.is_empty() {
            step.edit.label()
        } else {
            step.label.clone()
        };
        let preview = step.edit.describe(Some(&scratch));
        let before = scratch.clone();
        apply_edit(&mut scratch, &step.edit)?;
        let changed = scratch != before;
        if changed {
            last_changed = Some(index);
        }
        outcomes.push(StepOutcome {
            index,
            label: step_label,
            preview,
            status: if changed { "applied" } else { "unchanged" }.to_string(),
            undo_steps: 0,
            reason: None,
        });
    }

    let previous_export = editor.export_settings().clone();
    if let Some((target_lufs, true_peak_db)) = loudness {
        editor
            .set_loudness_target(Some(target_lufs))
            .map_err(crate::MagicError::Editor)?;
        editor
            .set_true_peak(Some(true_peak_db))
            .map_err(crate::MagicError::Editor)?;
    }
    let mut undo_steps_total = 0usize;
    if target_project != base {
        if let Err(error) = editor.apply_project(target_project.clone(), label.clone()) {
            if loudness.is_some()
                && let Err(restore) = editor.set_export_settings(previous_export)
            {
                eprintln!("editroom-magic: could not restore export settings: {restore}");
            }
            return Err(crate::MagicError::Editor(error));
        }
        undo_steps_total = 1;
        if let Some(index) = last_changed
            && let Some(outcome) = outcomes.get_mut(index)
        {
            outcome.undo_steps = 1;
        }
    }

    let applied_steps = outcomes
        .iter()
        .filter(|step| step.status == "applied" || step.status == "unchanged")
        .count();
    let unsupported_steps = outcomes
        .iter()
        .filter(|step| step.status == "unsupported")
        .count();
    let matches_target =
        project_fingerprint(editor.project()) == project_fingerprint(&target_project);
    Ok(ApplyReport {
        undo_label: label,
        target_project,
        steps: outcomes,
        applied_steps,
        unsupported_steps,
        undo_steps: undo_steps_total,
        matches_target,
    })
}

/// Tells whether a step can be applied to an [`Editor`] at all: every
/// [`MagicEdit`] variant is supported now (through [`Editor::apply_project`]).
pub fn step_supported(edit: &MagicEdit) -> bool {
    match edit {
        MagicEdit::Place { .. }
        | MagicEdit::TrimHead { .. }
        | MagicEdit::TrimTail { .. }
        | MagicEdit::Move { .. }
        | MagicEdit::Blade { .. }
        | MagicEdit::Remove { .. }
        | MagicEdit::Type { .. }
        | MagicEdit::Gain { .. }
        | MagicEdit::FadeIn { .. }
        | MagicEdit::FadeOut { .. }
        | MagicEdit::Look { .. }
        | MagicEdit::Grade { .. }
        | MagicEdit::Transition { .. }
        | MagicEdit::SetSpeed { .. }
        | MagicEdit::SetSpeedRamp { .. }
        | MagicEdit::SetFrame { .. }
        | MagicEdit::SetFreeze { .. }
        | MagicEdit::SetMute { .. }
        | MagicEdit::SetLoudness { .. }
        | MagicEdit::AddMarker { .. }
        | MagicEdit::SetZoom { .. }
        | MagicEdit::ClearZoom { .. }
        | MagicEdit::SetInOut { .. }
        | MagicEdit::AddTrack { .. }
        | MagicEdit::Relayout { .. } => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draft::{new_title_clip, plan_from_edits};
    use crate::ir::{MagicGradeKey, MagicTransition, MuteTarget, RelayoutItem, ZoomMode};
    use editroom_editor::{Editor, TimelineTarget, TrackSwitch};
    use editroom_project::{
        Clip, ClipId, ClipKind, MediaAsset, MediaKind, Project, Track, TrackId, TrackKind,
    };
    use std::collections::BTreeMap;
    use uuid::Uuid;

    fn video_asset(project: &mut Project, name: &str, duration: f64) -> editroom_project::AssetId {
        let id = Uuid::new_v4();
        project.assets.push(MediaAsset {
            id,
            path: format!("/media/{name}.mp4"),
            relative_path: None,
            playable_path: None,
            name: name.to_string(),
            kind: MediaKind::Video,
            duration,
            width: 1280,
            height: 720,
            fps: 30.0,
            has_audio: false,
            bookmark: None,
            other: Default::default(),
        });
        id
    }

    /// An editor with two silent video assets and two clips appended to V1:
    /// `a` at 0..4 s and `b` at 4..8 s.
    fn editor_with_clips() -> (Editor, editroom_project::AssetId, ClipId, ClipId) {
        let mut project = Project::new(1920, 1080, 30.0);
        let a = video_asset(&mut project, "clip-a", 4.0);
        let b = video_asset(&mut project, "clip-b", 4.0);
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("editroom-magic-tests"));
        let dir = base
            .join("editroom-magic-apply-tests")
            .join(Uuid::new_v4().to_string());
        // `Editor::open` requires an absolute path even when CARGO_TARGET_DIR
        // is relative.
        let dir = std::path::absolute(&dir).expect("absolute scratch dir");
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let room = dir.join("base.room");
        project.save(&room).expect("save base project");
        let mut editor = Editor::open(&room).expect("open base project");
        let first = editor
            .append_to_timeline(&[a], TimelineTarget::default())
            .expect("append a");
        let second = editor
            .append_to_timeline(&[b], TimelineTarget::default())
            .expect("append b");
        (editor, a, first[0], second[0])
    }

    #[test]
    fn supported_steps_apply_through_the_editor_as_one_undo_step() {
        let (mut editor, a, clip, _b) = editor_with_clips();
        let base = editor.project().clone();
        let plan = plan_from_edits(
            &base,
            vec![
                MagicEdit::Gain {
                    clip,
                    from: 0.0,
                    to: -3.0,
                },
                MagicEdit::AddMarker {
                    time: 1.0,
                    name: "Intro".to_string(),
                },
                MagicEdit::TrimTail {
                    clips: vec![clip],
                    from: 4.0,
                    to: 2.0,
                },
            ],
        )
        .expect("plan");
        let report = apply_plan(&mut editor, &plan).expect("apply");
        assert_eq!(report.unsupported_steps, 0, "{:?}", report.unsupported());
        assert_eq!(report.applied_steps, 3);
        assert!(report.matches_target);
        assert_eq!(report.undo_steps, 1, "the whole plan is one undo step");
        let sum: usize = report.steps.iter().map(|s| s.undo_steps).sum();
        assert_eq!(sum, 1);
        assert_eq!(editor.project().clip(clip).expect("clip").gain_db, -3.0);
        assert!((editor.project().clip(clip).expect("clip").end() - 2.0).abs() < 1e-6);
        assert!(editor.project().markers().iter().any(|m| m.name == "Intro"));
        let _ = a;
        editor.undo();
        assert_eq!(editor.project(), &base, "one undo restores every step");
    }

    #[test]
    fn previously_unsupported_steps_apply_through_the_editor() {
        let (mut editor, _a, clip_a, _b) = editor_with_clips();
        let plan = plan_from_edits(
            editor.project(),
            vec![
                MagicEdit::Look {
                    clip: clip_a,
                    name: "Mono".to_string(),
                },
                MagicEdit::Grade {
                    clip: clip_a,
                    key: MagicGradeKey::Exposure,
                    to: 0.5,
                },
                MagicEdit::SetFrame {
                    width: 1080,
                    height: 1920,
                },
                MagicEdit::AddMarker {
                    time: 1.0,
                    name: "Mark".to_string(),
                },
            ],
        )
        .expect("plan");
        let report = apply_plan(&mut editor, &plan).expect("apply");
        assert_eq!(report.unsupported_steps, 0, "{:?}", report.unsupported());
        assert_eq!(report.applied_steps, 4);
        assert!(report.matches_target);
        assert_eq!(
            (editor.project().width, editor.project().height),
            (1080, 1920)
        );
        let clip = editor.project().clip(clip_a).expect("clip");
        let grade = clip.grade.as_ref().expect("typed grade");
        assert_eq!(grade.look.as_deref(), Some("Mono"));
        assert!((grade.exposure - 0.5).abs() < 1e-9);
        assert!(editor.project().markers().iter().any(|m| m.name == "Mark"));
        editor.undo();
        assert_eq!(editor.project().width, 1920, "undo restores the frame");
        assert!(editor.project().clip(clip_a).expect("clip").grade.is_none());
    }

    #[test]
    fn a_title_place_type_and_fades_apply_and_undo_as_one_step() {
        let (mut editor, ..) = editor_with_clips();
        let v2 = editor.project().video_tracks[1].id;
        let mut title = new_title_clip(v2, 0.0, 2.0);
        title.kind = ClipKind::Text;
        let plan = plan_from_edits(
            editor.project(),
            vec![
                MagicEdit::Place {
                    clips: vec![title.clone()],
                    asset: None,
                },
                MagicEdit::Type {
                    clip: title.id,
                    text: "Trip".to_string(),
                },
                MagicEdit::FadeIn {
                    clip: title.id,
                    to: 0.4,
                },
                MagicEdit::FadeOut {
                    clip: title.id,
                    to: 0.5,
                },
            ],
        )
        .expect("plan");
        let report = apply_plan(&mut editor, &plan).expect("apply");
        assert_eq!(report.unsupported_steps, 0, "{:?}", report.unsupported());
        assert!(report.matches_target);
        assert_eq!(report.undo_steps, 1);
        let made = editor
            .project()
            .clip(title.id)
            .expect("title on the editor's timeline");
        assert_eq!(made.kind, ClipKind::Text);
        assert_eq!(made.text.string, "Trip");
        assert!((made.fade_in - 0.4).abs() < 1e-9);
        assert!((made.fade_out - 0.5).abs() < 1e-9);
        editor.undo();
        assert!(editor.project().clip(title.id).is_none());
        let _ = Track::new(TrackKind::Video);
    }

    #[test]
    fn place_and_blade_map_the_plan_ids() {
        let (mut editor, a, ..) = editor_with_clips();
        let project = editor.project().clone();
        let v1 = project.video_tracks[0].id;
        let now = project.end_of_track(v1);
        let mut clip_a = Clip {
            id: Uuid::new_v4(),
            track_id: v1,
            kind: ClipKind::Video,
            asset_id: Some(a),
            start: now,
            duration: 4.0,
            source_start: 0.0,
            speed: 1.0,
            ..Clip::default()
        };
        clip_a.gain_db = 0.0;
        let piece = Uuid::new_v4();
        let mut pieces = std::collections::BTreeMap::new();
        pieces.insert(clip_a.id.to_string(), piece.to_string());
        let plan = plan_from_edits(
            &project,
            vec![
                MagicEdit::Place {
                    clips: vec![clip_a.clone()],
                    asset: Some(a),
                },
                MagicEdit::Blade {
                    clips: vec![clip_a.id],
                    at: now + 2.0,
                    pieces,
                    link: None,
                },
                MagicEdit::Gain {
                    clip: piece,
                    from: 0.0,
                    to: -4.0,
                },
            ],
        )
        .expect("plan");
        let report = apply_plan(&mut editor, &plan).expect("apply");
        assert_eq!(report.unsupported_steps, 0, "{:?}", report.unsupported());
        assert!(report.matches_target, "editor should match the draft");
        assert_eq!(report.undo_steps, 1);
        let gained: Vec<_> = editor
            .project()
            .clips
            .iter()
            .filter(|clip| (clip.gain_db + 4.0).abs() < 1e-9)
            .collect();
        assert_eq!(gained.len(), 1);
        assert!((gained[0].start - (now + 2.0)).abs() < 1e-3);
    }

    #[test]
    fn move_speed_ramp_freeze_transition_zoom_mute_relayout_inout_loudness_apply() {
        let (mut editor, _a, clip_a, clip_b) = editor_with_clips();
        let audio_track = editor.project().audio_tracks[0].id;
        let v1 = editor.project().video_tracks[0].id;
        let new_video_track: TrackId = Uuid::new_v4();
        let edits = vec![
            MagicEdit::Move {
                clips: vec![clip_b],
                from: 4.0,
                to: 5.0,
                tracks: BTreeMap::new(),
            },
            MagicEdit::SetSpeed {
                clips: vec![clip_a],
                speed: 1.5,
            },
            MagicEdit::SetSpeedRamp {
                clips: vec![clip_a],
                ramp: Some(crate::ir::SpeedRamp {
                    in_from: 0.25,
                    in_to: 0.5,
                    out_from: 0.5,
                    out_to: 0.75,
                    start_speed: 0.75,
                    end_speed: 1.5,
                }),
            },
            MagicEdit::SetFreeze {
                clip: clip_b,
                on: true,
            },
            MagicEdit::Transition {
                clip: clip_b,
                transition: MagicTransition::dissolve(0.4),
            },
            MagicEdit::SetZoom {
                clips: vec![clip_a],
                scale: 1.2,
                mode: ZoomMode::In,
                smooth: true,
            },
            MagicEdit::ClearZoom {
                clips: vec![clip_a],
            },
            MagicEdit::SetMute {
                target: MuteTarget::Clip { clip: clip_a },
                muted: true,
            },
            MagicEdit::SetMute {
                target: MuteTarget::Track { track: audio_track },
                muted: true,
            },
            MagicEdit::AddTrack {
                kind: TrackKind::Video,
                track: new_video_track,
            },
            MagicEdit::Relayout {
                items: vec![RelayoutItem {
                    clips: vec![clip_b],
                    start: 1.0,
                }],
                label: "Reorder".to_string(),
            },
            MagicEdit::SetInOut {
                in_point: Some(0.5),
                out_point: Some(2.0),
            },
            MagicEdit::SetLoudness {
                target_lufs: -14.0,
                true_peak_db: -1.5,
            },
        ];
        let plan = plan_from_edits(editor.project(), edits).expect("plan");
        let report = apply_plan(&mut editor, &plan).expect("apply");
        assert_eq!(report.unsupported_steps, 0, "{:?}", report.unsupported());
        assert!(report.matches_target);
        assert_eq!(report.undo_steps, 1);
        let project = editor.project();
        assert!(project.track(new_video_track).is_some());
        assert!((project.clip(clip_b).expect("b").start - 1.0).abs() < 1e-6);
        assert_eq!(project.clip(clip_b).expect("b").freeze, Some(true));
        assert!(project.clip(clip_b).expect("b").transition_in.is_some());
        assert_eq!(project.clip(clip_a).expect("a").freeze, None);
        assert_eq!(
            project.clip(clip_a).expect("a").other.get("muted"),
            Some(&serde_json::Value::Bool(true)),
            "clip-level mute is stored where the export audio mixer reads it"
        );
        assert_eq!(project.in_point, Some(0.5));
        assert_eq!(project.out_point, Some(2.0));
        assert_eq!(editor.export_settings().loudness, Some(-14.0));
        assert_eq!(editor.export_settings().true_peak_db, Some(-1.5));
        let _ = v1;
        let _ = TrackSwitch::Muted;
    }
    #[test]
    fn loudness_targets_are_validated_before_anything_changes() {
        let (mut editor, ..) = editor_with_clips();
        let before = editor.project().clone();
        let revision = editor.revision();
        let bad = plan_from_edits(
            editor.project(),
            vec![
                MagicEdit::SetFrame {
                    width: 1080,
                    height: 1920,
                },
                MagicEdit::SetLoudness {
                    target_lufs: 5.0,
                    true_peak_db: -1.5,
                },
            ],
        )
        .expect("plan");
        let error = apply_plan(&mut editor, &bad).expect_err("out-of-range loudness refused");
        assert!(error.to_string().contains("loudness target"), "{error}");
        assert_eq!(editor.project(), &before, "nothing changed");
        assert_eq!(editor.export_settings().loudness, None);
        assert_eq!(editor.revision(), revision, "no undo step recorded");

        let bad_peak = plan_from_edits(
            editor.project(),
            vec![MagicEdit::SetLoudness {
                target_lufs: -14.0,
                true_peak_db: 0.5,
            }],
        )
        .expect("plan");
        let error = apply_plan(&mut editor, &bad_peak).expect_err("positive peak refused");
        assert!(error.to_string().contains("true-peak"), "{error}");
        assert_eq!(editor.export_settings().true_peak_db, None);
    }
}

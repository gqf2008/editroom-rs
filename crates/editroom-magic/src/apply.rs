//! Applying a plan to an open [`Editor`] through its public API.
//!
//! The original applies a plan to an open editor with one `model.mutate { … }`
//! — one undo step. `editroom-editor`'s `Editor` has no public method to
//! replace the whole project (its `project` field and `edit` helper are
//! crate-private), so this module does the next best thing, and says so
//! honestly:
//!
//! - Every step that an existing `Editor` method can do is done through it
//!   (append to the end of a track, trim, split/blade, delete, clip gain,
//!   add marker, track mute, in/out points). Each `Editor` call that changes
//!   the document is one undo step, so the report counts the undo steps the
//!   plan actually took.
//! - A step no `Editor` method can do (grade, look, transition, speed,
//!   title text, frame size, freeze, loudness, zoom, move, a clip placed
//!   anywhere but the end of its track, a new track…) is reported as
//!   `unsupported` with the reason; it is **not** silently dropped from the
//!   report.
//! - `matches_target` compares (id-free) the editor's document after the
//!   supported steps with the document the same plan produces on a draft
//!   `Project`, so a partial application is visible at a glance.
//!
//! The full application — every variant, one step of undo — is available on
//! a `Project` through [`crate::draft::apply_plan_with_history`] (the hidden
//! draft `MCPDraft` equivalent), and is what the CLI uses to save a `.room`.
//! Making it one undo step inside an open `Editor` needs a small public API
//! from `editroom-editor` (`Editor::apply_project(Project, label)` or an
//! `Editor::edit_with(label, impl FnOnce(&mut Project))`); that need is
//! recorded in the delivery report for core-parity.

use std::collections::{BTreeMap, HashMap, HashSet};

use editroom_editor::{Edge, Editor, TimelineTarget, TrackSwitch};
use editroom_project::{AssetId, Clip, ClipId, ClipKind, MediaKind, Project, TrackId, TrackKind};
use serde::{Deserialize, Serialize};

use crate::draft::{apply_plan_draft, project_fingerprint};
use crate::error::Result;
use crate::ir::{MagicEdit, MagicPlan, MuteTarget, parse_uuid};

/// What happened to one plan step when applied to an [`Editor`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StepOutcome {
    pub index: usize,
    pub label: String,
    pub preview: String,
    /// `"applied"`, `"unchanged"` or `"unsupported"`.
    pub status: String,
    /// Undo steps this step added to the editor's history.
    pub undo_steps: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The outcome of applying a plan to an [`Editor`].
#[derive(Clone, Debug)]
pub struct ApplyReport {
    pub undo_label: String,
    pub target_project: Project,
    pub steps: Vec<StepOutcome>,
    pub applied_steps: usize,
    pub unsupported_steps: usize,
    /// Undo steps the applied steps added to the editor's history.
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

fn map_clip(editor: &Editor, id_map: &HashMap<ClipId, ClipId>, draft_id: ClipId) -> Option<ClipId> {
    if let Some(mapped) = id_map.get(&draft_id) {
        return editor.project().clip(*mapped).map(|_| *mapped);
    }
    editor.project().clip(draft_id).map(|_| draft_id)
}

fn uuid_map(map: &BTreeMap<String, String>) -> Result<HashMap<ClipId, ClipId>> {
    let mut out = HashMap::new();
    for (from, to) in map {
        out.insert(
            parse_uuid(from, "step clip id")?,
            parse_uuid(to, "step piece id")?,
        );
    }
    Ok(out)
}

fn unsupported_reason(edit: &MagicEdit) -> String {
    match edit {
        MagicEdit::Place { clips, .. } => {
            let what = clips
                .first()
                .map(|clip| format!("{:?}", clip.kind))
                .unwrap_or_else(|| "clip".to_string());
            format!(
                "Editor has no API to place a {what} clip here (append_to_timeline only appends at the end of a track and sets sourceStart 0); needs Editor::apply_project from core-parity"
            )
        }
        MagicEdit::Move { .. } => {
            "Editor::move_clips is Unimplemented in editroom-editor".to_string()
        }
        MagicEdit::Type { .. } => "Editor has no API to set a title's text".to_string(),
        MagicEdit::Look { .. } => "Editor has no API for a clip look".to_string(),
        MagicEdit::Grade { .. } => "Editor has no API for a clip grade".to_string(),
        MagicEdit::Transition { .. } => "Editor has no API for a clip transition".to_string(),
        MagicEdit::SetSpeed { .. } | MagicEdit::SetSpeedRamp { .. } => {
            "Editor has no API to change clip speed or a speed ramp".to_string()
        }
        MagicEdit::SetFrame { .. } => {
            "Editor has no API to change the project's frame size".to_string()
        }
        MagicEdit::SetFreeze { .. } => "Editor has no API for a freeze frame".to_string(),
        MagicEdit::SetMute {
            target: MuteTarget::Clip { .. },
            ..
        } => "Editor has no API to mute a single clip (only a track)".to_string(),
        MagicEdit::SetLoudness { .. } => "Editor has no API for a loudness target".to_string(),
        MagicEdit::SetZoom { .. } | MagicEdit::ClearZoom { .. } => {
            "Editor has no API for a zoom move".to_string()
        }
        MagicEdit::AddTrack { .. } => "Editor has no API to add a track".to_string(),
        MagicEdit::Relayout { .. } => {
            "Editor has no API to move clips (Editor::move_clips is Unimplemented)".to_string()
        }
        _ => "Editor has no API for this edit".to_string(),
    }
}

/// Applies the steps of `plan` that [`Editor`]'s public API can do, in plan
/// order, and reports every step (applied, unchanged or unsupported with the
/// reason) and the undo steps it actually took. Never panics; a step that
/// cannot be done leaves the rest to run and is listed in
/// [`ApplyReport::unsupported`].
pub fn apply_plan(editor: &mut Editor, plan: &MagicPlan) -> Result<ApplyReport> {
    plan.validate()?;
    let target_project = apply_plan_draft(editor.project(), plan)?;
    let mut id_map: HashMap<ClipId, ClipId> = HashMap::new();
    let mut outcomes: Vec<StepOutcome> = Vec::with_capacity(plan.steps.len());
    let mut undo_steps_total = 0usize;

    for (index, step) in plan.steps.iter().enumerate() {
        let label = if step.label.is_empty() {
            step.edit.label()
        } else {
            step.label.clone()
        };
        let preview = step.edit.describe(Some(editor.project()));
        let before_rev = editor.revision();
        let outcome: std::result::Result<(), String> = match &step.edit {
            MagicEdit::Place { clips, asset } => apply_place(editor, &mut id_map, clips, *asset),
            MagicEdit::TrimHead { clips, to, .. } => {
                apply_trim(editor, &id_map, clips, Edge::Head, *to)
            }
            MagicEdit::TrimTail { clips, to, .. } => {
                apply_trim(editor, &id_map, clips, Edge::Tail, *to)
            }
            MagicEdit::Blade {
                clips,
                at,
                pieces,
                link,
            } => apply_blade(editor, &mut id_map, clips, *at, pieces, link.as_deref()),
            MagicEdit::Remove { clips, ripple } => {
                let mapped: Vec<ClipId> = clips
                    .iter()
                    .filter_map(|id| map_clip(editor, &id_map, *id))
                    .collect();
                if mapped.is_empty() && !clips.is_empty() {
                    Err("the clips this step names are not on the editor's timeline".to_string())
                } else {
                    editor
                        .delete(&mapped, *ripple)
                        .map_err(|error| format!("Editor::delete failed: {error}"))
                }
            }
            MagicEdit::Gain { clip, to, .. } => match map_clip(editor, &id_map, *clip) {
                Some(mapped) => {
                    let rounded = (to * 10.0).round() / 10.0;
                    editor
                        .set_clip_gain(mapped, rounded)
                        .map_err(|error| format!("Editor::set_clip_gain failed: {error}"))
                }
                None => Err("the clip this step names is not on the editor's timeline".to_string()),
            },
            MagicEdit::AddMarker { time, name } => editor
                .add_marker(*time, name.clone())
                .map(|_| ())
                .map_err(|error| format!("Editor::add_marker failed: {error}")),
            MagicEdit::SetMute {
                target: MuteTarget::Track { track },
                muted,
            } => {
                if editor.project().track(*track).is_none() {
                    Err("the track this step names is not in the editor's project".to_string())
                } else {
                    editor
                        .set_track_switch(*track, TrackSwitch::Muted, *muted)
                        .map_err(|error| format!("Editor::set_track_switch failed: {error}"))
                }
            }
            MagicEdit::SetInOut {
                in_point,
                out_point,
            } => {
                if in_point.is_none() && out_point.is_none() {
                    editor.clear_in_out();
                } else {
                    editor
                        .set_in_point(*in_point)
                        .map_err(crate::MagicError::Editor)?;
                    editor
                        .set_out_point(*out_point)
                        .map_err(crate::MagicError::Editor)?;
                }
                Ok(())
            }
            other => Err(unsupported_reason(other)),
        };
        let after_rev = editor.revision();
        let undo_steps = after_rev.saturating_sub(before_rev) as usize;
        undo_steps_total += undo_steps;
        match outcome {
            Ok(()) => outcomes.push(StepOutcome {
                index,
                label,
                preview,
                status: if undo_steps == 0 {
                    "unchanged".to_string()
                } else {
                    "applied".to_string()
                },
                undo_steps,
                reason: None,
            }),
            Err(reason) => outcomes.push(StepOutcome {
                index,
                label,
                preview,
                status: "unsupported".to_string(),
                undo_steps,
                reason: Some(reason),
            }),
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
        undo_label: plan.undo_label(plan.prompt.as_deref().unwrap_or("")),
        target_project,
        steps: outcomes,
        applied_steps,
        unsupported_steps,
        undo_steps: undo_steps_total,
        matches_target,
    })
}

/// `Place`: only media appended at the end of its track with the original
/// clip shape `append_to_timeline` makes is reachable through the Editor.
fn apply_place(
    editor: &mut Editor,
    id_map: &mut HashMap<ClipId, ClipId>,
    clips: &[Clip],
    asset: Option<AssetId>,
) -> std::result::Result<(), String> {
    let Some(asset_id) = asset else {
        return Err(unsupported_reason(&MagicEdit::Place {
            clips: clips.to_vec(),
            asset: None,
        }));
    };
    let Some(media) = editor.project().asset(asset_id).cloned() else {
        return Err(format!("asset {asset_id} is not in the editor's library"));
    };
    if clips.is_empty() {
        return Ok(());
    }
    // The clip(s) append_asset makes for this asset.
    let expected: Vec<(ClipKind, TrackKind)> = match media.kind {
        MediaKind::Audio => vec![(ClipKind::Audio, TrackKind::Audio)],
        MediaKind::Image => vec![(ClipKind::Image, TrackKind::Video)],
        MediaKind::Video if media.has_audio => vec![
            (ClipKind::Video, TrackKind::Video),
            (ClipKind::Audio, TrackKind::Audio),
        ],
        MediaKind::Video => vec![(ClipKind::Video, TrackKind::Video)],
    };
    if clips.len() != expected.len() {
        return Err(unsupported_reason(&MagicEdit::Place {
            clips: clips.to_vec(),
            asset,
        }));
    }
    let fps = editor.project().fps.max(1e-9);
    let payload_duration = if media.kind == MediaKind::Image {
        5.0
    } else {
        f64::max(1.0 / fps, (media.duration * fps + 1e-6).floor() / fps)
    };
    let mut video_index: Option<usize> = None;
    let mut audio_index: Option<usize> = None;
    for (clip, (kind, track_kind)) in clips.iter().zip(expected.iter()) {
        if clip.kind != *kind {
            return Err(unsupported_reason(&MagicEdit::Place {
                clips: clips.to_vec(),
                asset,
            }));
        }
        if (clip.source_start).abs() > 1e-9 || (clip.speed - 1.0).abs() > 1e-9 {
            return Err(unsupported_reason(&MagicEdit::Place {
                clips: clips.to_vec(),
                asset,
            }));
        }
        if (clip.duration - payload_duration).abs() > 1e-3 {
            // append_to_timeline uses the asset's payload length.
            return Err(
                "Editor::append_to_timeline places the asset at its full payload length only"
                    .to_string(),
            );
        }
        match track_kind {
            TrackKind::Video => {
                let Some(index) = editor
                    .project()
                    .video_tracks
                    .iter()
                    .position(|track| track.id == clip.track_id)
                else {
                    return Err("the placed clip's video track is not in the project".to_string());
                };
                if video_index.replace(index).is_some_and(|old| old != index) {
                    return Err("a single Place step spans several video tracks".to_string());
                }
                let end = editor.project().end_of_track(clip.track_id);
                if (clip.start - end).abs() > 1e-3 {
                    return Err(
                        "Editor::append_to_timeline only appends at the end of the track"
                            .to_string(),
                    );
                }
            }
            TrackKind::Audio => {
                let Some(index) = editor
                    .project()
                    .audio_tracks
                    .iter()
                    .position(|track| track.id == clip.track_id)
                else {
                    return Err("the placed clip's audio track is not in the project".to_string());
                };
                if audio_index.replace(index).is_some_and(|old| old != index) {
                    return Err("a single Place step spans several audio tracks".to_string());
                }
                let end = editor.project().end_of_track(clip.track_id);
                if (clip.start - end).abs() > 1e-3 {
                    return Err(
                        "Editor::append_to_timeline only appends at the end of the track"
                            .to_string(),
                    );
                }
            }
        }
        // The editor's own clips default to zero level and fades; a draft
        // clip with settings baked into Place would not match them.
        if clip.gain_db.abs() > 1e-9 || clip.fade_in.abs() > 1e-9 || clip.fade_out.abs() > 1e-9 {
            return Err(
                "Place carries gain/fades the Editor's append does not set; plans set them in their own steps"
                    .to_string(),
            );
        }
    }
    let target = TimelineTarget::new(video_index.unwrap_or(0), audio_index.unwrap_or(0));
    let created = editor
        .append_to_timeline(&[asset_id], target)
        .map_err(|error| format!("Editor::append_to_timeline failed: {error}"))?;
    // Map the draft clip ids to the ids the editor minted: by kind.
    let mut remaining: Vec<ClipId> = created;
    for clip in clips {
        let Some(position) = remaining.iter().position(|id| {
            editor
                .project()
                .clip(*id)
                .is_some_and(|made| made.kind == clip.kind)
        }) else {
            return Err("append_to_timeline made fewer clips than the step named".to_string());
        };
        let made = remaining.remove(position);
        id_map.insert(clip.id, made);
    }
    Ok(())
}

fn apply_trim(
    editor: &mut Editor,
    id_map: &HashMap<ClipId, ClipId>,
    clips: &[ClipId],
    edge: Edge,
    to: f64,
) -> std::result::Result<(), String> {
    let mapped: Vec<ClipId> = clips
        .iter()
        .filter_map(|id| map_clip(editor, id_map, *id))
        .collect();
    if mapped.is_empty() && !clips.is_empty() {
        return Err("the clips this step names are not on the editor's timeline".to_string());
    }
    // Clips whose edge moves by the same delta can be trimmed together as
    // one undo step (the editor's trim_group shares one delta); clips with
    // different deltas take one call each.
    let mut groups: BTreeMap<i64, Vec<ClipId>> = BTreeMap::new();
    for id in mapped {
        let Some(clip) = editor.project().clip(id) else {
            continue;
        };
        let edge_now = match edge {
            Edge::Head => clip.start,
            Edge::Tail => clip.end(),
        };
        let delta = to - edge_now;
        groups
            .entry((delta * 1e6).round() as i64)
            .or_default()
            .push(id);
    }
    let mut first_error: Option<String> = None;
    for ids in groups.values() {
        if let Err(error) = editor.trim_group(ids, edge, to) {
            first_error.get_or_insert_with(|| format!("Editor::trim_group failed: {error}"));
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn apply_blade(
    editor: &mut Editor,
    id_map: &mut HashMap<ClipId, ClipId>,
    clips: &[ClipId],
    at: f64,
    pieces: &BTreeMap<String, String>,
    _link: Option<&str>,
) -> std::result::Result<(), String> {
    let pieces = uuid_map(pieces).map_err(|error| error.to_string())?;
    let half = 0.5 / editor.project().fps.max(1e-9);
    let at = editor.project().snap_frame(at);
    let mut any = false;
    let mut directly_split: HashSet<ClipId> = HashSet::new();
    for draft_id in clips {
        let Some(piece) = pieces.get(draft_id) else {
            return Err(format!(
                "the blade step has no new clip id for clip {draft_id}"
            ));
        };
        let _ = piece;
        let Some(mapped) = map_clip(editor, id_map, *draft_id) else {
            return Err(format!(
                "clip {draft_id} is not on the editor's timeline for the blade"
            ));
        };
        let spans = editor
            .project()
            .clip(mapped)
            .is_some_and(|clip| clip.start + half < at && at < clip.end() - half);
        if !spans {
            continue;
        }
        match editor.split(mapped, at) {
            Ok(rights) => {
                if !rights.is_empty() {
                    any = true;
                    directly_split.insert(*draft_id);
                }
            }
            Err(error) => return Err(format!("Editor::split failed: {error}")),
        }
    }
    if !any {
        // Nothing crossed the cut: an unchanged step.
        return Ok(());
    }
    // The editor mints its own ids for the right-hand pieces. Find each one
    // on the left piece's track at the cut time and map the draft piece id;
    // a piece of a clip that was split and cannot be mapped is an error,
    // never a silent skip. (A linked partner split along with its picture
    // gets its right-hand piece mapped here too.)
    let used: HashSet<ClipId> = pieces
        .values()
        .filter_map(|piece| id_map.get(piece))
        .copied()
        .collect();
    let mut newly: Vec<(ClipId, ClipId)> = Vec::new();
    for draft_left in clips {
        let Some(piece) = pieces.get(draft_left) else {
            return Err(format!(
                "the blade step has no new clip id for clip {draft_left}"
            ));
        };
        if id_map.contains_key(piece) {
            continue;
        }
        let Some(editor_left) = map_clip(editor, id_map, *draft_left) else {
            return Err(format!(
                "clip {draft_left} vanished from the editor's timeline during the blade"
            ));
        };
        let Some(left) = editor.project().clip(editor_left).cloned() else {
            return Err(format!(
                "clip {draft_left} vanished from the editor's timeline during the blade"
            ));
        };
        let right = editor.project().clips.iter().find(|clip| {
            clip.track_id == left.track_id
                && clip.kind == left.kind
                && clip.asset_id == left.asset_id
                && (clip.start - at).abs() < 1e-3
                && clip.id != editor_left
                && !used.contains(&clip.id)
                && !newly.iter().any(|(_, mapped)| *mapped == clip.id)
        });
        match right {
            Some(right) => newly.push((*piece, right.id)),
            None if directly_split.contains(draft_left) => {
                return Err(format!(
                    "could not map the editor's new right-hand piece for clip {draft_left}"
                ));
            }
            None => {
                // This clip did not cross the cut itself.
            }
        }
    }
    for (piece, mapped) in newly {
        id_map.insert(piece, mapped);
    }
    Ok(())
}

/// Tells whether a step could be applied to an [`Editor`] at all (used by
/// the CLI/preview to warn before opening an editor).
pub fn step_supported(edit: &MagicEdit) -> bool {
    matches!(
        edit,
        MagicEdit::Place { .. }
            | MagicEdit::TrimHead { .. }
            | MagicEdit::TrimTail { .. }
            | MagicEdit::Blade { .. }
            | MagicEdit::Remove { .. }
            | MagicEdit::Gain { .. }
            | MagicEdit::AddMarker { .. }
            | MagicEdit::SetMute {
                target: MuteTarget::Track { .. },
                ..
            }
            | MagicEdit::SetInOut { .. }
    )
}

/// Unused helper kept for callers that need a track lookup in the editor.
#[allow(dead_code)]
fn _track_kind(project: &Project, track: TrackId) -> Option<TrackKind> {
    project.track(track).map(|track| track.kind)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draft::plan_from_edits;
    use crate::ir::MagicEdit;
    use editroom_editor::Editor;
    use editroom_project::{MediaAsset, Track};
    use uuid::Uuid;

    fn video_asset(project: &mut Project, name: &str, duration: f64) -> AssetId {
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

    /// An editor with a project holding two silent video assets (append does
    /// not touch the files; no ffmpeg is needed for these edits).
    fn editor_with_project() -> (Editor, AssetId, AssetId) {
        let mut project = Project::new(1920, 1080, 30.0);
        let a = video_asset(&mut project, "clip-a", 4.0);
        let b = video_asset(&mut project, "clip-b", 3.0);
        // Seed the editor through a scratch project file.
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("editroom-magic-tests"));
        let dir = base
            .join("editroom-magic-apply-tests")
            .join(Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let room = dir.join("base.room");
        project.save(&room).expect("save base project");
        let editor = Editor::open(&room).expect("open base project");
        (editor, a, b)
    }

    #[test]
    fn supported_steps_apply_through_the_editor_and_report_undo_steps() {
        let (mut editor, a, _b) = editor_with_project();
        let v1 = editor.project().video_tracks[0].id;
        let minted = editor
            .append_to_timeline(&[a], TimelineTarget::default())
            .expect("append");
        let clip = minted[0];
        let plan = plan_from_edits(
            editor.project(),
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
        assert!(report.undo_steps >= 3);
        assert_eq!(editor.project().clip(clip).expect("clip").gain_db, -3.0);
        assert!((editor.project().clip(clip).expect("clip").end() - 2.0).abs() < 1e-6);
        assert!(editor.project().markers().iter().any(|m| m.name == "Intro"));
        let _ = v1;
    }

    #[test]
    fn an_unreachable_step_is_reported_not_hidden() {
        let (mut editor, a, _b) = editor_with_project();
        let minted = editor
            .append_to_timeline(&[a], TimelineTarget::default())
            .expect("append");
        let clip = minted[0];
        let plan = plan_from_edits(
            editor.project(),
            vec![
                MagicEdit::Look {
                    clip,
                    name: "Mono".to_string(),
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
        assert_eq!(report.unsupported_steps, 2);
        assert_eq!(report.applied_steps, 1);
        assert!(!report.matches_target);
        let reasons = report.unsupported();
        assert_eq!(reasons.len(), 2);
        assert!(reasons[0].1.contains("look"));
        assert!(reasons[1].1.contains("frame"));
        // The marker still landed.
        assert!(editor.project().markers().iter().any(|m| m.name == "Mark"));
        // The draft target has the look and the frame the editor could not take.
        assert_eq!(report.target_project.width, 1080);
    }

    #[test]
    fn place_and_blade_map_the_editors_new_clip_ids() {
        let (mut editor, a, b) = editor_with_project();
        let project = editor.project().clone();
        let v1 = project.video_tracks[0].id;
        // Plan: append clip-a at the end of V1, blade it at 2 s, then append clip-b.
        let asset_a = project.asset(a).expect("asset a").clone();
        let mut clip_a = Clip {
            id: Uuid::new_v4(),
            track_id: v1,
            kind: ClipKind::Video,
            asset_id: Some(a),
            start: 0.0,
            duration: 4.0,
            source_start: 0.0,
            speed: 1.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            link_id: None,
            other: Default::default(),
            ..Clip::default()
        };
        // Make it look exactly like what append creates.
        let now = project.end_of_track(v1);
        clip_a.start = now;
        let piece = Uuid::new_v4();
        let mut pieces = BTreeMap::new();
        pieces.insert(clip_a.id.to_string(), piece.to_string());
        let second_asset = project.asset(b).expect("asset b").clone();
        let mut clip_b = clip_a.clone();
        clip_b.id = Uuid::new_v4();
        clip_b.asset_id = Some(b);
        clip_b.start = now;
        clip_b.duration = 3.0;
        let edits = vec![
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
        ];
        let plan = plan_from_edits(&project, edits).expect("plan");
        let report = apply_plan(&mut editor, &plan).expect("apply");
        assert_eq!(report.unsupported_steps, 0, "{:?}", report.unsupported());
        assert!(report.matches_target, "editor should match the draft");
        let _ = (asset_a, second_asset, clip_b);
        // The gain landed on the right-hand piece the editor minted.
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
    fn a_title_place_is_unsupported_with_a_clear_reason() {
        let (mut editor, ..) = editor_with_project();
        let v2 = editor.project().video_tracks[1].id;
        let mut title = crate::draft::new_title_clip(v2, 0.0, 2.0);
        title.kind = ClipKind::Text;
        let plan = plan_from_edits(
            editor.project(),
            vec![MagicEdit::Place {
                clips: vec![title],
                asset: None,
            }],
        )
        .expect("plan");
        let report = apply_plan(&mut editor, &plan).expect("apply");
        assert_eq!(report.unsupported_steps, 1);
        assert_eq!(report.undo_steps, 0);
        assert!(report.unsupported()[0].1.contains("Editor has no API"));
        let _ = Track::new(TrackKind::Video);
    }
}

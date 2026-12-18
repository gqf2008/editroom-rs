//! The local planner: turns a request into a [`MagicPlan`] with no network,
//! no key and no randomness (`LocalBrain`, `LocalPointed`, `LocalTitle`,
//! `LocalZoom`, `LocalCombined`, `AutoPlanner`, `Choreographer` and
//! `LocalImprover` in the original `Magic/`).
//!
//! The pieces:
//!
//! - [`plan`]: the rule planner. It reads the request into a
//!   [`LocalRecipe`](crate::brain::LocalRecipe), resolves mentions and the
//!   pointers, edits the working copy one step at a time and finally hands
//!   the edits to [`plan_from_edits`](crate::draft::plan_from_edits) for the
//!   dependency graph and the choreography.
//! - [`AutoPlanner`]: a new cut from the library — shots in deterministic
//!   round-robin windows at the requested length and pace, with music, a
//!   title and a look. The original's face / aesthetic / beat analysis is
//!   not ported (docs/REFERENCE-MAP.md §4), so the windows are plain and
//!   repeatable.
//! - [`Choreographer`]: turns an [`EditDecision`] into the edits that build
//!   the cut.
//! - [`LocalImprover`]: basic tighten (faster) / relax (slower) / re-pace.

use std::collections::{BTreeMap, HashSet};

use editroom_project::{AssetId, Clip, ClipId, ClipKind, MediaKind, Project, TrackId, TrackKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::brain::{self, FrameShape, LocalRecipe, MusicChoice, Pace, TitleSpot};
use crate::draft::{
    apply_edit, default_color, default_text, new_title_clip, pick_music_asset, plan_from_edits,
};
use crate::error::{MagicError, Result};
use crate::ir::{MagicEdit, MagicGradeKey, MagicPlan, MagicTransition, MuteTarget};
use crate::mentions::{self, MagicMention, MagicPointers};
use crate::provider::MagicContext;

/// A working copy plus the edits that built it, so every step is validated
/// as it is planned.
struct EditBuilder {
    work: Project,
    edits: Vec<MagicEdit>,
}

impl EditBuilder {
    fn new(project: &Project) -> EditBuilder {
        EditBuilder {
            work: project.clone(),
            edits: Vec::new(),
        }
    }

    fn push(&mut self, edit: MagicEdit) -> Result<()> {
        let mut next = self.work.clone();
        apply_edit(&mut next, &edit)?;
        self.work = next;
        self.edits.push(edit);
        Ok(())
    }

    fn push_all(&mut self, edits: &[MagicEdit]) -> Result<()> {
        for edit in edits {
            self.push(edit.clone())?;
        }
        Ok(())
    }
}

fn min_dur(project: &Project) -> f64 {
    let fps = if project.fps > 0.0 { project.fps } else { 30.0 };
    (1.0 / fps).max(editroom_project::MIN_CLIP)
}

fn visual_ids(project: &Project) -> Vec<ClipId> {
    let mut clips: Vec<&Clip> = project
        .clips
        .iter()
        .filter(|clip| {
            matches!(clip.kind, ClipKind::Video | ClipKind::Image)
                && !project.is_locked(clip.track_id)
        })
        .collect();
    clips.sort_by(|a, b| {
        a.start
            .partial_cmp(&b.start)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    clips.into_iter().map(|clip| clip.id).collect()
}

fn expand_linked(project: &Project, ids: &[ClipId]) -> Vec<ClipId> {
    let mut wanted: HashSet<ClipId> = ids.iter().copied().collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    let links: HashSet<Uuid> = project
        .clips
        .iter()
        .filter(|clip| wanted.contains(&clip.id))
        .filter_map(|clip| clip.link_id)
        .collect();
    if links.is_empty() {
        return ids.to_vec();
    }
    for clip in &project.clips {
        if clip.link_id.is_some_and(|link| links.contains(&link)) {
            wanted.insert(clip.id);
        }
    }
    project
        .clips
        .iter()
        .filter(|clip| wanted.contains(&clip.id))
        .map(|clip| clip.id)
        .collect()
}

fn clip_under_playhead(project: &Project, t: f64) -> Option<ClipId> {
    for track in project.video_tracks.iter().rev() {
        if let Some(clip) = project.clips.iter().find(|clip| {
            clip.track_id == track.id
                && matches!(
                    clip.kind,
                    ClipKind::Video | ClipKind::Image | ClipKind::Text
                )
                && clip.start <= t
                && t < clip.end()
        }) {
            return Some(clip.id);
        }
    }
    None
}

fn clips_in_range(project: &Project, start: f64, end: f64) -> Vec<ClipId> {
    project
        .clips
        .iter()
        .filter(|clip| {
            !project.is_locked(clip.track_id)
                && matches!(
                    clip.kind,
                    ClipKind::Video | ClipKind::Image | ClipKind::Text
                )
                && clip.start < end - 1e-6
                && clip.end() > start + 1e-6
        })
        .map(|clip| clip.id)
        .collect()
}

/// The clips the mentions point at (a `@clip:`, library item, folder,
/// marker time, playhead or `@selected`).
fn mentioned_clip_ids(
    mentions: &[mentions::MentionHit],
    pointers: &MagicPointers,
    project: &Project,
) -> Vec<ClipId> {
    let mut out: Vec<ClipId> = Vec::new();
    for hit in mentions {
        match &hit.mention {
            MagicMention::Clip(id) => {
                if project.clip(*id).is_some() {
                    out.push(*id);
                }
            }
            MagicMention::Media(id) => {
                for clip in &project.clips {
                    if clip.asset_id == Some(*id) {
                        out.push(clip.id);
                    }
                }
            }
            MagicMention::Folder(path, only) => {
                let request_mentions = mentions
                    .iter()
                    .filter_map(|h| match &h.mention {
                        MagicMention::Folder(p, _) if p == path => Some(p.as_str()),
                        _ => None,
                    })
                    .count();
                let _ = request_mentions;
                if let Some(folder) = mentions::folder_labels(project)
                    .into_iter()
                    .find(|folder| &folder.path == path)
                {
                    let files = folder.files_for("", *only);
                    for clip in &project.clips {
                        if clip.asset_id.is_some_and(|asset| files.contains(&asset)) {
                            out.push(clip.id);
                        }
                    }
                }
            }
            MagicMention::Marker(id) => {
                if let Some(time) = brain::marker_time(project, *id) {
                    for clip in &project.clips {
                        if matches!(clip.kind, ClipKind::Video | ClipKind::Image)
                            && clip.start <= time
                            && time < clip.end()
                        {
                            out.push(clip.id);
                        }
                    }
                }
            }
            MagicMention::Playhead => {
                if let Some(id) = clip_under_playhead(project, pointers.playhead) {
                    out.push(id);
                }
            }
            MagicMention::Selected => out.extend(pointers.selected.iter().copied()),
            MagicMention::Range => {
                if let Some((start, end)) = pointers.range {
                    out.extend(clips_in_range(project, start, end));
                }
            }
        }
    }
    let mut seen = HashSet::new();
    out.retain(|id| seen.insert(*id) && project.clip(*id).is_some());
    out
}

fn selection_ids(pointers: &MagicPointers, project: &Project) -> Vec<ClipId> {
    pointers
        .selected
        .iter()
        .copied()
        .filter(|id| project.clip(*id).is_some())
        .collect()
}

fn pure_audio_ids(project: &Project) -> Vec<ClipId> {
    project
        .clips
        .iter()
        .filter(|clip| {
            clip.kind == ClipKind::Audio
                && clip.link_id.is_none()
                && !project.is_locked(clip.track_id)
        })
        .map(|clip| clip.id)
        .collect()
}

fn blade_edit(project: &Project, at: f64, only: Option<&[ClipId]>) -> Option<MagicEdit> {
    let half = 0.5 / project.fps.max(1e-9);
    let at = project.snap_frame(at);
    let clips: Vec<&Clip> = project
        .clips
        .iter()
        .filter(|clip| {
            !project.is_locked(clip.track_id)
                && clip.start + half < at
                && at < clip.end() - half
                && only.is_none_or(|ids| ids.contains(&clip.id))
        })
        .collect();
    if clips.is_empty() {
        return None;
    }
    let mut pieces = BTreeMap::new();
    let mut needs_link = false;
    for clip in &clips {
        pieces.insert(clip.id.to_string(), Uuid::new_v4().to_string());
        needs_link |= clip.link_id.is_some();
    }
    Some(MagicEdit::Blade {
        clips: clips.iter().map(|clip| clip.id).collect(),
        at,
        pieces,
        link: needs_link.then(|| Uuid::new_v4().to_string()),
    })
}

/// Removes everything inside `[start, end]` on unlocked tracks and closes
/// the gap on every track (`LocalPointed`'s range remove).
fn remove_range(builder: &mut EditBuilder, start: f64, end: f64) -> Result<()> {
    for at in [start, end] {
        if let Some(blade) = blade_edit(&builder.work, at, None) {
            builder.push(blade)?;
        }
    }
    let inside: Vec<ClipId> = builder
        .work
        .clips
        .iter()
        .filter(|clip| {
            !builder.work.is_locked(clip.track_id)
                && clip.start >= start - 1e-6
                && clip.end() <= end + 1e-6
        })
        .map(|clip| clip.id)
        .collect();
    if !inside.is_empty() {
        builder.push(MagicEdit::Remove {
            clips: inside,
            ripple: true,
        })?;
    }
    if builder.work.in_point.is_some() || builder.work.out_point.is_some() {
        builder.push(MagicEdit::SetInOut {
            in_point: None,
            out_point: None,
        })?;
    }
    Ok(())
}

fn message_join(recipe: &LocalRecipe, fallback: &str) -> String {
    if recipe.cannot_do.is_empty() {
        fallback.to_string()
    } else {
        recipe.cannot_do.join("; ")
    }
}

/// The local rule planner: the default [`MagicProvider`](crate::provider::MagicProvider).
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalRules;

impl LocalRules {
    /// Plans `prompt` against `context`.
    pub fn plan(&self, prompt: &str, context: &MagicContext) -> Result<MagicPlan> {
        plan(prompt, context)
    }
}

/// Plans `prompt` against the project and pointers in `context`.
pub fn plan(prompt: &str, context: &MagicContext) -> Result<MagicPlan> {
    let project = &context.project;
    let recipe = LocalRecipe::parse(prompt, project);
    let mentions = &context.mentions;
    let pointers = &context.pointers;

    let has_visual_clips = !visual_ids(project).is_empty();
    let has_visual_assets = project.assets.iter().any(|asset| {
        matches!(asset.kind, MediaKind::Video | MediaKind::Image) && asset.duration > 0.05
    });
    let named_clip_ids = mentioned_clip_ids(mentions, pointers, project);
    let selected = selection_ids(pointers, project);
    let range = recipe.range.or_else(|| {
        if mentions
            .iter()
            .any(|hit| hit.mention == MagicMention::Range)
        {
            pointers.range
        } else {
            None
        }
    });
    // The original's Local flow makes a new cut from the library for a
    // request about the whole video (its length with a frame/music/look/
    // title/transition, a montage, "fitting every clip"), and edits the
    // existing timeline only when the request points at something on it.
    let points_at_timeline = !named_clip_ids.is_empty()
        || (recipe.says_selected && !selected.is_empty())
        || range.is_some()
        || recipe.remove
        || recipe.keep_only
        || recipe.split_at.is_some()
        || recipe.reorder
        || recipe.marker.is_some()
        || recipe.mute
        || recipe.zoom.is_some()
        || recipe.freeze.is_some()
        || recipe.speed.is_some();
    let global_cut_shape = recipe.title.is_some()
        || recipe.look.is_some()
        || recipe.music != MusicChoice::Unchanged
        || recipe.frame != FrameShape::Unchanged
        || recipe.transition.is_some();
    let wants_new_cut = recipe.whole_library
        || (has_visual_assets
            && (recipe.every
                || recipe.shots.is_some()
                || (!points_at_timeline
                    && (seconds_with_shape(&recipe, global_cut_shape, has_visual_clips)))));

    if wants_new_cut {
        return auto_plan(prompt, project, &recipe, mentions);
    }

    let mut builder = EditBuilder::new(project);

    // 1. Music off: remove free-standing audio clips.
    if recipe.music == MusicChoice::Off {
        let audio = pure_audio_ids(&builder.work);
        if !audio.is_empty() {
            builder.push(MagicEdit::Remove {
                clips: audio,
                ripple: true,
            })?;
        }
    }

    // 2. Reorder (the original LocalPointed.reorder): only the main picture
    //    track's shots, back to back.
    if recipe.reorder
        && let Some(edits) = reorder_edits(prompt, &builder.work, mentions)
    {
        builder.push_all(&edits)?;
    }

    // 3. Keep only the named media.
    if recipe.keep_only {
        let mut named = brain::named_assets(prompt, &builder.work);
        if named.is_empty() {
            named = mentions
                .iter()
                .filter_map(|hit| match &hit.mention {
                    MagicMention::Media(id) => Some(*id),
                    _ => None,
                })
                .collect();
        }
        if !named.is_empty() {
            let remove: Vec<ClipId> = builder
                .work
                .clips
                .iter()
                .filter(|clip| {
                    !builder.work.is_locked(clip.track_id)
                        && clip.asset_id.is_none_or(|asset| !named.contains(&asset))
                })
                .map(|clip| clip.id)
                .collect();
            if !remove.is_empty() {
                builder.push(MagicEdit::Remove {
                    clips: remove,
                    ripple: true,
                })?;
            }
        } else if !recipe.remove {
            return Err(MagicError::NothingToDo(
                "keep only: no media was named (use @clip-name)".to_string(),
            ));
        }
    }

    // 4. Remove clips / a range.
    if recipe.remove {
        if let Some((start, end)) = range {
            remove_range(&mut builder, start, end)?;
        } else if !named_clip_ids.is_empty() {
            let targets = expand_linked(&builder.work, &named_clip_ids);
            builder.push(MagicEdit::Remove {
                clips: targets,
                ripple: true,
            })?;
        } else if recipe.says_selected && !selected.is_empty() {
            let targets = expand_linked(&builder.work, &selected);
            builder.push(MagicEdit::Remove {
                clips: targets,
                ripple: true,
            })?;
        } else if (recipe.says_playhead
            || mentions.iter().any(|h| h.mention == MagicMention::Playhead))
            && let Some(id) = clip_under_playhead(&builder.work, pointers.playhead)
        {
            let targets = expand_linked(&builder.work, &[id]);
            builder.push(MagicEdit::Remove {
                clips: targets,
                ripple: true,
            })?;
        }
    }

    // 5. Speed on the pointed clips ("2x", "两倍速", "slow motion").
    if let Some(speed) = recipe.speed {
        let targets = if !named_clip_ids.is_empty() {
            named_clip_ids.clone()
        } else if !selected.is_empty() && (recipe.says_selected || mentions.is_empty()) {
            selected.clone()
        } else if let Some((start, end)) = range {
            clips_in_range(&builder.work, start, end)
        } else if !selected.is_empty() {
            selected.clone()
        } else {
            all_visual_with_sound(&builder.work)
        };
        let targets = expand_linked(&builder.work, &targets);
        if targets.is_empty() {
            return Err(MagicError::NothingToDo(
                "speed: nothing to change speed on".to_string(),
            ));
        }
        builder.push(MagicEdit::SetSpeed {
            clips: targets,
            speed,
        })?;
    }

    // 6. Pace: tighten (faster) or relax (slower) the edit.
    if recipe.speed.is_none() {
        match recipe.pace {
            Pace::Fast => {
                let targets = all_visual_with_sound(&builder.work);
                if !targets.is_empty() {
                    builder.push(MagicEdit::SetSpeed {
                        clips: targets,
                        speed: 1.25,
                    })?;
                }
            }
            Pace::Calm => {
                let targets = all_visual_with_sound(&builder.work);
                if !targets.is_empty() {
                    builder.push(MagicEdit::SetSpeed {
                        clips: targets,
                        speed: 0.8,
                    })?;
                }
            }
            Pace::Unchanged => {}
        }
    }

    // 7. Cut to a length.
    if let Some(target) = recipe.seconds {
        let total = builder.work.duration();
        let frame = 0.5 / builder.work.fps.max(1e-9);
        if target > 0.0 && total > target + frame {
            let md = min_dur(&builder.work);
            let trim: Vec<ClipId> = builder
                .work
                .clips
                .iter()
                .filter(|clip| {
                    !builder.work.is_locked(clip.track_id)
                        && clip.start < target - md
                        && clip.end() > target + frame
                })
                .map(|clip| clip.id)
                .collect();
            if !trim.is_empty() {
                builder.push(MagicEdit::TrimTail {
                    clips: trim,
                    from: total,
                    to: target,
                })?;
            }
            let remove: Vec<ClipId> = builder
                .work
                .clips
                .iter()
                .filter(|clip| !builder.work.is_locked(clip.track_id) && clip.start >= target - md)
                .map(|clip| clip.id)
                .collect();
            if !remove.is_empty() {
                builder.push(MagicEdit::Remove {
                    clips: remove,
                    ripple: false,
                })?;
            }
        }
    }

    // 8. Split at a time ("在 00:10 切开").
    if let Some(at) = recipe.split_at {
        if let Some(blade) = blade_edit(&builder.work, at, None) {
            builder.push(blade)?;
        } else {
            return Err(MagicError::NothingToDo(format!(
                "no clip crosses {at:.2}s to split"
            )));
        }
    }

    // 9. Music bed.
    if recipe.music == MusicChoice::Add {
        add_music_bed(&mut builder, &recipe)?;
    }

    // 10. Title.
    if let Some(words) = &recipe.title {
        add_title(&mut builder, words, recipe.title_spot, pointers.playhead)?;
    }

    // 11. Frame size.
    if recipe.frame != FrameShape::Unchanged {
        let long = builder.work.width.max(builder.work.height);
        let short = builder.work.width.min(builder.work.height);
        let (width, height) = match recipe.frame {
            FrameShape::Vertical => (short, long),
            FrameShape::Horizontal => (long, short),
            FrameShape::Square => (short, short),
            FrameShape::Unchanged => (builder.work.width, builder.work.height),
        };
        if width != builder.work.width || height != builder.work.height {
            builder.push(MagicEdit::SetFrame { width, height })?;
        }
    }

    // 12. Look and grade.
    let visual_targets: Vec<ClipId> = {
        let pointed = named_clip_ids.clone();
        if !pointed.is_empty() {
            pointed
        } else if let Some((start, end)) = range {
            clips_in_range(&builder.work, start, end)
        } else if recipe.says_selected && !selected.is_empty() {
            selected
                .iter()
                .filter(|id| {
                    builder
                        .work
                        .clip(**id)
                        .is_some_and(|c| matches!(c.kind, ClipKind::Video | ClipKind::Image))
                })
                .copied()
                .collect()
        } else {
            visual_ids(&builder.work)
        }
    };
    if let Some(look) = &recipe.look {
        for id in &visual_targets {
            if builder
                .work
                .clip(*id)
                .is_some_and(|c| matches!(c.kind, ClipKind::Video | ClipKind::Image))
            {
                builder.push(MagicEdit::Look {
                    clip: *id,
                    name: look.clone(),
                })?;
            }
        }
    }
    let grade_wishes: [(Option<f64>, MagicGradeKey); 5] = [
        (recipe.exposure_delta, MagicGradeKey::Exposure),
        (recipe.contrast_delta, MagicGradeKey::Contrast),
        (recipe.saturation_delta, MagicGradeKey::Saturation),
        (recipe.temperature_delta, MagicGradeKey::Temperature),
        (recipe.tint_delta, MagicGradeKey::Tint),
    ];
    for id in &visual_targets {
        let is_visual = builder
            .work
            .clip(*id)
            .is_some_and(|c| matches!(c.kind, ClipKind::Video | ClipKind::Image));
        if !is_visual {
            continue;
        }
        for (delta, key) in grade_wishes {
            let Some(delta) = delta else {
                continue;
            };
            let current = builder
                .work
                .clip(*id)
                .and_then(|clip| clip.other.get("grade"))
                .map(|grade| key.value(Some(grade)))
                .unwrap_or(0.0);
            let (lo, hi) = key.range();
            let next = (current + delta).clamp(lo, hi);
            if (next - current).abs() > 1e-9 {
                builder.push(MagicEdit::Grade {
                    clip: *id,
                    key,
                    to: next,
                })?;
            }
        }
    }

    // 13. Transitions between shots.
    if let Some(transition) = recipe.transition {
        let targets: Vec<ClipId> = if !named_clip_ids.is_empty() {
            named_clip_ids
                .iter()
                .copied()
                .filter(|id| {
                    builder
                        .work
                        .clip(*id)
                        .is_some_and(|c| matches!(c.kind, ClipKind::Video | ClipKind::Image))
                })
                .collect()
        } else if recipe.says_selected && !selected.is_empty() {
            selected.clone()
        } else {
            transition_targets(&builder.work)
        };
        if targets.is_empty() {
            return Err(MagicError::NothingToDo(
                "a transition needs at least two shots on a video track".to_string(),
            ));
        }
        for id in targets {
            builder.push(MagicEdit::Transition {
                clip: id,
                transition,
            })?;
        }
    }

    // 14. Zoom.
    if let Some(zoom) = recipe.zoom {
        let mut targets = if !named_clip_ids.is_empty() {
            named_clip_ids.clone()
        } else if recipe.says_selected && !selected.is_empty() {
            selected.clone()
        } else if let Some((start, end)) = range {
            clips_in_range(&builder.work, start, end)
        } else if let Some(id) = clip_under_playhead(&builder.work, pointers.playhead) {
            vec![id]
        } else {
            Vec::new()
        };
        targets.retain(|id| {
            builder
                .work
                .clip(*id)
                .is_some_and(|clip| matches!(clip.kind, ClipKind::Video | ClipKind::Image))
        });
        if targets.is_empty() {
            return Err(MagicError::NothingToDo(
                "zoom: select a clip or put the playhead on one".to_string(),
            ));
        }
        if zoom.clear {
            builder.push(MagicEdit::ClearZoom { clips: targets })?;
        } else {
            builder.push(MagicEdit::SetZoom {
                clips: targets,
                scale: zoom.scale,
                mode: zoom.mode,
                smooth: zoom.smooth,
            })?;
        }
    }

    // 15. Freeze frame.
    if let Some(on) = recipe.freeze {
        let mut targets = if !named_clip_ids.is_empty() {
            named_clip_ids.clone()
        } else if recipe.says_selected && !selected.is_empty() {
            selected.clone()
        } else if let Some((start, end)) = range {
            clips_in_range(&builder.work, start, end)
        } else if let Some(id) = clip_under_playhead(&builder.work, pointers.playhead) {
            vec![id]
        } else {
            Vec::new()
        };
        targets.retain(|id| {
            builder
                .work
                .clip(*id)
                .is_some_and(|clip| matches!(clip.kind, ClipKind::Video | ClipKind::Image))
        });
        if targets.is_empty() {
            return Err(MagicError::NothingToDo(
                "freeze: select a clip or put the playhead on one".to_string(),
            ));
        }
        for id in targets {
            builder.push(MagicEdit::SetFreeze { clip: id, on })?;
        }
    }

    // 16. Mute.
    if recipe.mute {
        let mut targets: Vec<ClipId> = if !named_clip_ids.is_empty() {
            named_clip_ids.clone()
        } else if recipe.says_selected && !selected.is_empty() {
            selected.clone()
        } else {
            Vec::new()
        };
        targets.retain(|id| {
            builder
                .work
                .clip(*id)
                .is_some_and(|clip| clip.kind == ClipKind::Audio)
        });
        if targets.is_empty() {
            targets = pure_audio_ids(&builder.work);
        }
        if targets.is_empty() {
            targets = builder
                .work
                .clips
                .iter()
                .filter(|clip| {
                    clip.kind == ClipKind::Audio && !builder.work.is_locked(clip.track_id)
                })
                .map(|clip| clip.id)
                .collect();
        }
        for id in targets {
            builder.push(MagicEdit::SetMute {
                target: MuteTarget::Clip { clip: id },
                muted: true,
            })?;
        }
    }

    // 17. Loudness.
    if let Some((target_lufs, true_peak_db)) = recipe.loudness {
        builder.push(MagicEdit::SetLoudness {
            target_lufs,
            true_peak_db,
        })?;
    }

    // 18. Marker.
    if let Some((time, name)) = &recipe.marker {
        let marker_time = time
            .or_else(|| {
                mentions.iter().find_map(|hit| match &hit.mention {
                    MagicMention::Marker(id) => brain::marker_time(&builder.work, *id),
                    _ => None,
                })
            })
            .unwrap_or(pointers.playhead)
            .max(0.0);
        builder.push(MagicEdit::AddMarker {
            time: marker_time,
            name: name.clone(),
        })?;
    }

    if builder.edits.is_empty() {
        return Err(MagicError::NothingToDo(message_join(
            &recipe,
            "no local rule matched this request (try: cut to a length, vertical, music, a title, warm/brighter, a dissolve, a zoom, a marker)",
        )));
    }
    let mut plan = plan_from_edits(project, builder.edits)?;
    plan.prompt = Some(prompt.to_string());
    plan.choreograph()?;
    Ok(plan)
}

/// The original makes a new cut when the request gives a length together
/// with a whole-video setting (frame, music, look, title, transition), or
/// when there is nothing on the timeline yet.
fn seconds_with_shape(
    recipe: &LocalRecipe,
    global_cut_shape: bool,
    has_visual_clips: bool,
) -> bool {
    recipe.seconds.is_some() && (global_cut_shape || !has_visual_clips)
}

fn all_visual_with_sound(project: &Project) -> Vec<ClipId> {
    let visual = visual_ids(project);
    expand_linked(project, &visual)
}

fn transition_targets(project: &Project) -> Vec<ClipId> {
    let mut out = Vec::new();
    for track in &project.video_tracks {
        if track.locked {
            continue;
        }
        let mut shots: Vec<&Clip> = project
            .clips
            .iter()
            .filter(|clip| {
                clip.track_id == track.id && matches!(clip.kind, ClipKind::Video | ClipKind::Image)
            })
            .collect();
        shots.sort_by(|a, b| {
            a.start
                .partial_cmp(&b.start)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for clip in shots.into_iter().skip(1) {
            out.push(clip.id);
        }
    }
    out
}

fn add_music_bed(builder: &mut EditBuilder, recipe: &LocalRecipe) -> Result<()> {
    let total = builder.work.duration();
    if total <= 0.05 {
        return Err(MagicError::NothingToDo(
            "music: the timeline is empty, nothing to put music under".to_string(),
        ));
    }
    let md = min_dur(&builder.work);
    // An existing free-standing audio clip already starting at 0 is the
    // music bed: level it instead of stacking another one on top.
    if let Some(existing) = builder
        .work
        .clips
        .iter()
        .find(|clip| {
            clip.kind == ClipKind::Audio
                && clip.link_id.is_none()
                && clip.start <= 0.05
                && clip.end() > 0.5
        })
        .map(|clip| (clip.id, clip.duration, clip.gain_db))
    {
        let (id, duration, gain) = existing;
        if (gain - -2.0).abs() > 0.05 {
            builder.push(MagicEdit::Gain {
                clip: id,
                from: gain,
                to: -2.0,
            })?;
        }
        builder.push(MagicEdit::FadeIn { clip: id, to: 0.3 })?;
        builder.push(MagicEdit::FadeOut {
            clip: id,
            to: (duration / 3.0).min(0.8),
        })?;
        return Ok(());
    }
    let Some(asset) = pick_music_asset(&builder.work, recipe.music_asset).cloned() else {
        return Err(MagicError::NothingToDo(
            "music: no audio in the library to use as music".to_string(),
        ));
    };
    let duration = asset.duration.min(total).max(md);
    let music_track = builder
        .work
        .audio_tracks
        .iter()
        .find(|track| {
            !track.locked
                && !builder.work.clips.iter().any(|clip| {
                    clip.track_id == track.id && clip.start < duration - 1e-6 && clip.end() > 1e-6
                })
        })
        .map(|track| track.id)
        .unwrap_or_else(|| {
            let id = Uuid::new_v4();
            let mut fresh = editroom_project::Track::new(TrackKind::Audio);
            fresh.id = id;
            builder.work.audio_tracks.push(fresh);
            id
        });
    let mut clip = Clip {
        id: Uuid::new_v4(),
        track_id: music_track,
        kind: ClipKind::Audio,
        asset_id: Some(asset.id),
        start: 0.0,
        duration: builder.work.snap_frame(duration).max(md),
        source_start: 0.0,
        speed: 1.0,
        gain_db: 0.0,
        fade_in: 0.0,
        fade_out: 0.0,
        link_id: None,
        other: BTreeMap::new(),
        ..Clip::default()
    };
    clip.other.insert("color".to_string(), default_color());
    clip.other.insert("text".to_string(), default_text());
    let clip_id = clip.id;
    builder.push(MagicEdit::Place {
        clips: vec![clip],
        asset: Some(asset.id),
    })?;
    builder.push(MagicEdit::FadeIn {
        clip: clip_id,
        to: 0.3,
    })?;
    builder.push(MagicEdit::FadeOut {
        clip: clip_id,
        to: (duration / 3.0).min(0.8),
    })?;
    if recipe.music == MusicChoice::Add {
        builder.push(MagicEdit::Gain {
            clip: clip_id,
            from: 0.0,
            to: -2.0,
        })?;
    }
    Ok(())
}

fn add_title(builder: &mut EditBuilder, words: &str, spot: TitleSpot, playhead: f64) -> Result<()> {
    let visuals: Vec<&Clip> = builder
        .work
        .clips
        .iter()
        .filter(|clip| matches!(clip.kind, ClipKind::Video | ClipKind::Image))
        .collect();
    let first = visuals
        .iter()
        .map(|clip| clip.start)
        .fold(f64::INFINITY, f64::min);
    let last = visuals
        .iter()
        .map(|clip| clip.end())
        .fold(f64::NEG_INFINITY, f64::max);
    if !first.is_finite() || !last.is_finite() || last <= first {
        return Err(MagicError::NothingToDo(
            "title: there is no edit on the timeline to put a title on".to_string(),
        ));
    }
    let md = min_dur(&builder.work);
    let total = last - first;
    let length = (total * 0.25).clamp(1.0, 3.0).min(total.max(md));
    let start = match spot {
        TitleSpot::Start => first,
        TitleSpot::End => (last - length).max(first),
        TitleSpot::Playhead => playhead.clamp(first, (last - length).max(first)),
        TitleSpot::At(time) => time.clamp(first, (last - length).max(first)),
    };
    let start = builder.work.snap_frame(start).max(0.0);
    let duration = builder.work.snap_frame(length).max(md);
    // Above the picture: the first video track above V1 that is free over
    // this range, else a new one on top.
    let mut track_id = None;
    for track in builder.work.video_tracks.iter().skip(1) {
        if track.locked {
            continue;
        }
        let busy = builder.work.clips.iter().any(|clip| {
            clip.track_id == track.id
                && clip.start < start + duration - 1e-6
                && clip.end() > start + 1e-6
        });
        if !busy {
            track_id = Some(track.id);
            break;
        }
    }
    let track_id = match track_id {
        Some(id) => id,
        None => {
            let id = Uuid::new_v4();
            builder.push(MagicEdit::AddTrack {
                kind: TrackKind::Video,
                track: id,
            })?;
            id
        }
    };
    let mut clip = new_title_clip(track_id, start, duration);
    if let Some(text) = clip.other.get_mut("text").and_then(Value::as_object_mut) {
        text.insert("size".to_string(), Value::from(130.0));
    }
    let clip_id = clip.id;
    builder.push(MagicEdit::Place {
        clips: vec![clip],
        asset: None,
    })?;
    builder.push(MagicEdit::Type {
        clip: clip_id,
        text: words.to_string(),
    })?;
    builder.push(MagicEdit::FadeIn {
        clip: clip_id,
        to: 0.4,
    })?;
    builder.push(MagicEdit::FadeOut {
        clip: clip_id,
        to: 0.5,
    })?;
    Ok(())
}

/// Reorder the main picture track's shots (`LocalPointed.reorder`).
fn reorder_edits(
    prompt: &str,
    project: &Project,
    mentions: &[mentions::MentionHit],
) -> Option<Vec<MagicEdit>> {
    let lower = prompt.to_lowercase();
    let track = project.video_tracks.iter().find(|track| {
        !track.locked
            && project.clips.iter().any(|clip| {
                clip.track_id == track.id && matches!(clip.kind, ClipKind::Video | ClipKind::Image)
            })
    })?;
    let mut shots: Vec<&Clip> = project
        .clips
        .iter()
        .filter(|clip| {
            clip.track_id == track.id && matches!(clip.kind, ClipKind::Video | ClipKind::Image)
        })
        .collect();
    shots.sort_by(|a, b| {
        a.start
            .partial_cmp(&b.start)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if shots.len() < 2 {
        return None;
    }
    // The shots named, in the order the request names them: mentions first,
    // then file names found in the text (by position).
    let mut named: Vec<ClipId> = Vec::new();
    for hit in mentions {
        let id = match &hit.mention {
            MagicMention::Clip(id) => Some(*id),
            MagicMention::Media(asset) => shots
                .iter()
                .find(|clip| clip.asset_id == Some(*asset))
                .map(|clip| clip.id),
            _ => None,
        };
        if let Some(id) = id
            && shots.iter().any(|clip| clip.id == id)
            && !named.contains(&id)
        {
            named.push(id);
        }
    }
    let mut by_name: Vec<(usize, ClipId)> = Vec::new();
    for clip in &shots {
        if named.contains(&clip.id) {
            continue;
        }
        let Some(asset) = clip.asset_id.and_then(|id| project.asset(id)) else {
            continue;
        };
        let name = asset.name.to_lowercase();
        if name.chars().count() >= 3
            && let Some(position) = lower.find(&name)
            && !by_name.iter().any(|(_, id)| *id == clip.id)
        {
            by_name.push((position, clip.id));
        }
    }
    by_name.sort_by_key(|(position, _)| *position);
    for (_, id) in by_name {
        named.push(id);
    }
    if named.is_empty() {
        return None;
    }
    let swap = mentions::contains_any(
        &lower,
        &["swap", "switch", "exchange", "交换", "对调", "换一下"],
    );
    let before = mentions::contains_any(
        &lower,
        &[
            "in front of",
            "before",
            "ahead of",
            "放到",
            "移到",
            "放前面",
            "前面",
        ],
    );
    let after = mentions::contains_any(&lower, &["after", "behind", "following", "后面", "之后"]);
    let to_start = mentions::contains_any(
        &lower,
        &[
            "to the start",
            "to the beginning",
            "to the front",
            "at the start",
            "open on",
            "open with",
            "start with",
            "first shot",
            "移到最前",
            "放到最前",
            "最前面",
            "开头",
        ],
    );
    let to_end = mentions::contains_any(
        &lower,
        &[
            "to the end",
            "at the end",
            "end on",
            "end with",
            "last shot",
            "move to the end",
            "移到最后",
            "放到最后",
            "最后面",
            "结尾",
        ],
    );
    let mut order: Vec<ClipId> = shots.iter().map(|clip| clip.id).collect();
    if named.len() >= 2 && swap {
        let a = named[0];
        let b = named[1];
        let i = order.iter().position(|id| *id == a)?;
        let j = order.iter().position(|id| *id == b)?;
        order.swap(i, j);
    } else if named.len() >= 2 && before {
        let a = named[0];
        let b = named[1];
        order.retain(|id| *id != a);
        let j = order.iter().position(|id| *id == b)?;
        order.insert(j, a);
    } else if named.len() >= 2 && after {
        let a = named[0];
        let b = named[1];
        order.retain(|id| *id != a);
        let j = order.iter().position(|id| *id == b)?;
        order.insert(j + 1, a);
    } else if to_start && !to_end {
        let a = named[0];
        order.retain(|id| *id != a);
        order.insert(0, a);
    } else if to_end {
        let a = named[0];
        order.retain(|id| *id != a);
        order.push(a);
    } else if before && named.len() == 1 {
        let a = named[0];
        order.retain(|id| *id != a);
        order.insert(0, a);
    } else if after && named.len() == 1 {
        let a = named[0];
        order.retain(|id| *id != a);
        order.push(a);
    } else {
        return None;
    }
    if order == shots.iter().map(|clip| clip.id).collect::<Vec<_>>() {
        return None;
    }
    // Back to back from where the edit starts, all at once (a reorder's
    // moves overlap while they happen, so it is one atomic step — the
    // original's `.change` closure).
    let by_id: BTreeMap<ClipId, &Clip> = shots.iter().map(|clip| (clip.id, *clip)).collect();
    let mut t = shots[0].start;
    let mut items: Vec<crate::ir::RelayoutItem> = Vec::new();
    for id in order {
        let clip = by_id[&id];
        if (clip.start - t).abs() > 1e-6 {
            items.push(crate::ir::RelayoutItem {
                clips: expand_linked(project, &[id]),
                start: t,
            });
        }
        t += clip.duration;
    }
    if items.is_empty() {
        None
    } else {
        Some(vec![MagicEdit::Relayout {
            items,
            label: "Move".to_string(),
        }])
    }
}

/// A new cut decided before anything is on the timeline (`EditDecision` in
/// `AutoPlanner.swift`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditDecision {
    pub shots: Vec<DecisionShot>,
    #[serde(default)]
    pub music: Option<DecisionMusic>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub title_at_end: bool,
    #[serde(default)]
    pub look: Option<String>,
    #[serde(default)]
    pub transition: Option<MagicTransition>,
    pub total: f64,
}

/// One shot of a new cut.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DecisionShot {
    pub asset: AssetId,
    pub source: f64,
    pub duration: f64,
    pub kind: ClipKind,
}

/// The music under a new cut.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DecisionMusic {
    pub asset: AssetId,
    pub source: f64,
    pub duration: f64,
    pub fade_out: f64,
}

/// Picks which moments of which clips make the cut (`AutoPlanner.decide`).
/// Deterministic and offline: shots are short windows taken round-robin
/// across the library's video and image items, sized by the requested
/// length and pace. The original's face / aesthetic / beat scoring is not
/// ported (docs/REFERENCE-MAP.md §4), so there is no "best moment" choice.
#[derive(Clone, Copy, Debug, Default)]
pub struct AutoPlanner;

impl AutoPlanner {
    /// Decides the cut from the project's library, optionally restricted to
    /// `only` (the assets the request named).
    pub fn decide(
        project: &Project,
        recipe: &LocalRecipe,
        only: Option<&[AssetId]>,
    ) -> Result<EditDecision> {
        let usable: Vec<&editroom_project::MediaAsset> = project
            .assets
            .iter()
            .filter(|asset| {
                matches!(asset.kind, MediaKind::Video | MediaKind::Image)
                    && (asset.kind == MediaKind::Image || asset.duration > 0.2)
                    && only.is_none_or(|ids| ids.contains(&asset.id))
            })
            .collect();
        if usable.is_empty() {
            return Err(MagicError::EmptyTimeline(
                "no video or image media in the library to make a cut from".to_string(),
            ));
        }
        let asset_duration = |asset: &editroom_project::MediaAsset| -> f64 {
            if asset.kind == MediaKind::Image {
                5.0
            } else {
                asset.duration
            }
        };
        let library_total: f64 = usable.iter().map(|asset| asset_duration(asset)).sum();
        let target = recipe
            .seconds
            .unwrap_or_else(|| library_total.clamp(1.0, 20.0))
            .clamp(0.2, 3600.0);
        let mut shot_len = match recipe.pace {
            Pace::Fast => 1.2,
            Pace::Calm => 3.0,
            Pace::Unchanged => 2.0,
        };
        if let Some(shots) = recipe.shots {
            shot_len = target / shots.max(1) as f64;
        }
        if recipe.every {
            shot_len = shot_len.min(target / usable.len() as f64);
        }
        let shot_len = shot_len.max(0.2);
        let mut cursors: Vec<f64> = vec![0.0; usable.len()];
        let mut shots: Vec<DecisionShot> = Vec::new();
        let mut t = 0.0_f64;
        let mut guard = 0usize;
        while t < target - 1e-6 && guard < 2000 {
            guard += 1;
            let index = shots.len() % usable.len();
            let asset = usable[index];
            let duration_of_asset = asset_duration(asset);
            let take = if asset.kind == MediaKind::Image {
                shot_len.min(target - t)
            } else {
                let mut remaining = duration_of_asset - cursors[index];
                if remaining < 0.2 {
                    cursors[index] = 0.0;
                    remaining = duration_of_asset;
                }
                shot_len.min(remaining).min(target - t)
            };
            if take < 0.2 {
                break;
            }
            let source = if asset.kind == MediaKind::Image {
                0.0
            } else {
                cursors[index]
            };
            if asset.kind != MediaKind::Image {
                cursors[index] += take;
            }
            shots.push(DecisionShot {
                asset: asset.id,
                source,
                duration: take,
                kind: if asset.kind == MediaKind::Image {
                    ClipKind::Image
                } else {
                    ClipKind::Video
                },
            });
            t += take;
        }
        if shots.is_empty() {
            return Err(MagicError::EmptyTimeline(
                "no usable shot length from the library".to_string(),
            ));
        }
        let total = t;
        let music = if recipe.music == MusicChoice::Add {
            pick_music_asset(project, recipe.music_asset).map(|asset| {
                let duration = asset.duration.min(total).max(0.2);
                DecisionMusic {
                    asset: asset.id,
                    source: 0.0,
                    duration,
                    fade_out: (duration / 3.0).min(0.8),
                }
            })
        } else {
            None
        };
        let title_at_end = matches!(recipe.title_spot, TitleSpot::End);
        Ok(EditDecision {
            shots,
            music,
            title: recipe.title.clone(),
            title_at_end,
            look: recipe.look.clone(),
            transition: recipe.transition,
            total,
        })
    }
}

/// Turns an [`EditDecision`] into the edits that build the cut
/// (`Choreographer.plan`, without the on-screen swarm animation).
#[derive(Clone, Copy, Debug, Default)]
pub struct Choreographer;

impl Choreographer {
    /// The edits that build `decision` on `project`'s timeline.
    pub fn choreograph(
        project: &Project,
        decision: &EditDecision,
        recipe: &LocalRecipe,
    ) -> Result<Vec<MagicEdit>> {
        if decision.shots.is_empty() {
            return Err(MagicError::EmptyTimeline(
                "the cut has no shots".to_string(),
            ));
        }
        let mut edits: Vec<MagicEdit> = Vec::new();
        let existing: Vec<ClipId> = project
            .clips
            .iter()
            .filter(|clip| !project.is_locked(clip.track_id))
            .map(|clip| clip.id)
            .collect();
        if !existing.is_empty() {
            edits.push(MagicEdit::Remove {
                clips: existing,
                ripple: false,
            });
        }
        if project.in_point.is_some() || project.out_point.is_some() {
            edits.push(MagicEdit::SetInOut {
                in_point: None,
                out_point: None,
            });
        }
        let mut video_tracks: Vec<TrackId> = project.video_tracks.iter().map(|t| t.id).collect();
        let mut audio_tracks: Vec<TrackId> = project.audio_tracks.iter().map(|t| t.id).collect();
        for (kind, tracks) in [
            (TrackKind::Video, &mut video_tracks),
            (TrackKind::Audio, &mut audio_tracks),
        ] {
            let need = 2;
            while tracks.len() < need {
                let id = Uuid::new_v4();
                edits.push(MagicEdit::AddTrack { kind, track: id });
                tracks.push(id);
            }
        }
        let v1 = video_tracks[0];
        let v2 = video_tracks[1];
        let a1 = audio_tracks[0];
        let a2 = audio_tracks[1];
        let md = min_dur(project);
        let mut t = 0.0_f64;
        let count = decision.shots.len();
        for (index, shot) in decision.shots.iter().enumerate() {
            let duration = shot.duration.max(md);
            let has_audio = shot.kind == ClipKind::Video
                && project
                    .asset(shot.asset)
                    .is_some_and(|asset| asset.has_audio);
            let link = has_audio.then(Uuid::new_v4);
            let mut video =
                new_media_clip(v1, shot.kind, shot.asset, t, duration, shot.source, link);
            if let Some(text) = video.other.get_mut("text").and_then(Value::as_object_mut) {
                text.insert("string".to_string(), Value::String("Text".to_string()));
            }
            let video_id = video.id;
            let mut group = vec![video.clone()];
            if let Some(link) = link {
                group.push(new_media_clip(
                    a1,
                    ClipKind::Audio,
                    shot.asset,
                    t,
                    duration,
                    shot.source,
                    Some(link),
                ));
            }
            video.link_id = link;
            edits.push(MagicEdit::Place {
                clips: group,
                asset: Some(shot.asset),
            });
            if let Some(look) = &decision.look {
                edits.push(MagicEdit::Look {
                    clip: video_id,
                    name: look.clone(),
                });
                edits.push(MagicEdit::Grade {
                    clip: video_id,
                    key: MagicGradeKey::Contrast,
                    to: 12.0,
                });
                edits.push(MagicEdit::Grade {
                    clip: video_id,
                    key: MagicGradeKey::Saturation,
                    to: 18.0,
                });
            }
            if index > 0
                && let Some(transition) = decision.transition
            {
                edits.push(MagicEdit::Transition {
                    clip: video_id,
                    transition,
                });
            }
            if index + 1 == count {
                edits.push(MagicEdit::FadeOut {
                    clip: video_id,
                    to: 0.6,
                });
            }
            t += duration;
        }
        let total = t;
        if let Some(title) = &decision.title
            && !title.is_empty()
        {
            let length = (total * 0.12).clamp(2.0, 3.0).min(total.max(md));
            let start = if decision.title_at_end {
                (total - length).max(0.0)
            } else {
                0.0
            };
            let start = project.snap_frame(start);
            let length = project.snap_frame(length).max(md);
            let mut title_clip = new_title_clip(v2, start, length);
            if let Some(text) = title_clip
                .other
                .get_mut("text")
                .and_then(Value::as_object_mut)
            {
                text.insert("size".to_string(), Value::from(130.0));
            }
            let title_id = title_clip.id;
            edits.push(MagicEdit::Place {
                clips: vec![title_clip],
                asset: None,
            });
            edits.push(MagicEdit::Type {
                clip: title_id,
                text: title.clone(),
            });
            edits.push(MagicEdit::FadeIn {
                clip: title_id,
                to: 0.4,
            });
            edits.push(MagicEdit::FadeOut {
                clip: title_id,
                to: 0.5,
            });
        }
        if let Some(music) = &decision.music {
            let duration = music.duration.min(total).max(md);
            let clip = new_media_clip(
                a2,
                ClipKind::Audio,
                music.asset,
                0.0,
                duration,
                music.source,
                None,
            );
            let clip_id = clip.id;
            edits.push(MagicEdit::Place {
                clips: vec![clip],
                asset: Some(music.asset),
            });
            edits.push(MagicEdit::FadeIn {
                clip: clip_id,
                to: 0.3,
            });
            edits.push(MagicEdit::FadeOut {
                clip: clip_id,
                to: music.fade_out.min(duration / 3.0),
            });
            edits.push(MagicEdit::Gain {
                clip: clip_id,
                from: 0.0,
                to: -2.0,
            });
        }
        if recipe.frame != FrameShape::Unchanged {
            let long = project.width.max(project.height);
            let short = project.width.min(project.height);
            let (width, height) = match recipe.frame {
                FrameShape::Vertical => (short, long),
                FrameShape::Horizontal => (long, short),
                FrameShape::Square => (short, short),
                FrameShape::Unchanged => (project.width, project.height),
            };
            edits.push(MagicEdit::SetFrame { width, height });
        }
        Ok(edits)
    }
}

fn new_media_clip(
    track_id: TrackId,
    kind: ClipKind,
    asset: AssetId,
    start: f64,
    duration: f64,
    source_start: f64,
    link_id: Option<Uuid>,
) -> Clip {
    let mut clip = new_title_clip(track_id, start, duration);
    clip.kind = kind;
    clip.asset_id = Some(asset);
    clip.source_start = source_start;
    clip.link_id = link_id;
    clip
}

fn auto_plan(
    prompt: &str,
    project: &Project,
    recipe: &LocalRecipe,
    mentions: &[mentions::MentionHit],
) -> Result<MagicPlan> {
    let only: Vec<AssetId> = mentions
        .iter()
        .filter_map(|hit| match &hit.mention {
            MagicMention::Media(id) => Some(*id),
            _ => None,
        })
        .collect();
    let only = if only.is_empty() { None } else { Some(only) };
    let decision = AutoPlanner::decide(project, recipe, only.as_deref())?;
    let edits = Choreographer::choreograph(project, &decision, recipe)?;
    let mut plan = plan_from_edits(project, edits)?;
    plan.prompt = Some(prompt.to_string());
    plan.choreograph()?;
    Ok(plan)
}

/// Basic improvements on an edit that is already on the timeline
/// (`LocalImprover` in the original): tighten (faster), relax (slower), and
/// re-pace at a given speed. The original's shot scoring and beat re-cut
/// are not ported.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalImprover;

impl LocalImprover {
    /// Makes the edit more compact: every shot and its own sound at 1.25×
    /// (keeps the footage; the timeline gets shorter).
    pub fn tighten(project: &Project) -> Result<MagicPlan> {
        Self::repace(project, 1.25)
    }

    /// Relaxes the edit: every shot and its own sound at 0.8×.
    pub fn relax(project: &Project) -> Result<MagicPlan> {
        Self::repace(project, 0.8)
    }

    /// Plays the main picture's shots (and their linked sound) at `speed`.
    pub fn repace(project: &Project, speed: f64) -> Result<MagicPlan> {
        if !speed.is_finite() || speed <= 0.0 {
            return Err(MagicError::InvalidPlan(format!(
                "speed must be a positive number, got {speed}"
            )));
        }
        let targets = all_visual_with_sound(project);
        if targets.is_empty() {
            return Err(MagicError::EmptyTimeline(
                "no video clips to re-pace".to_string(),
            ));
        }
        let edits = vec![MagicEdit::SetSpeed {
            clips: targets,
            speed: speed.clamp(0.05, 100.0),
        }];
        plan_from_edits(project, edits)
    }
}

/// Used by [`crate::draft`] to look at a clip's grade the same way.
pub fn grade_value(clip: &Clip, key: MagicGradeKey) -> f64 {
    key.value(clip.other.get("grade"))
}

/// Silences an unused-import warning when the module is compiled without
/// tests: `MagicPointers` is used in signatures above.
#[allow(dead_code)]
fn _pointers_type(_: &MagicPointers) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draft::{apply_plan_draft, project_fingerprint};
    use crate::provider::MagicContext;
    use editroom_project::{Marker, MediaAsset};
    use uuid::Uuid;

    fn video_asset(project: &mut Project, name: &str, duration: f64, audio: bool) -> AssetId {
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
            has_audio: audio,
            bookmark: None,
            other: Default::default(),
        });
        id
    }

    fn audio_asset(project: &mut Project, name: &str, duration: f64) -> AssetId {
        let id = Uuid::new_v4();
        project.assets.push(MediaAsset {
            id,
            path: format!("/media/{name}.m4a"),
            relative_path: None,
            playable_path: None,
            name: name.to_string(),
            kind: MediaKind::Audio,
            duration,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        });
        id
    }

    fn timeline_project() -> (Project, AssetId, AssetId, AssetId) {
        let mut project = Project::new(1920, 1080, 30.0);
        let a = video_asset(&mut project, "clip-a", 12.0, true);
        let b = video_asset(&mut project, "clip-b", 10.0, true);
        let c = video_asset(&mut project, "clip-c", 8.0, true);
        let m = audio_asset(&mut project, "music", 20.0);
        let v1 = project.video_tracks[0].id;
        let a1 = project.audio_tracks[0].id;
        let mut start = 0.0;
        for id in [a, b, c] {
            let duration = project.asset(id).expect("asset").duration;
            let link = Uuid::new_v4();
            let mut v = new_title_clip(v1, start, duration);
            v.kind = ClipKind::Video;
            v.asset_id = Some(id);
            v.link_id = Some(link);
            let mut au = new_title_clip(a1, start, duration);
            au.kind = ClipKind::Audio;
            au.asset_id = Some(id);
            au.link_id = Some(link);
            project.clips.push(v);
            project.clips.push(au);
            start += duration;
        }
        (project, a, b, m)
    }

    fn context(
        project: Project,
        prompt: &str,
        playhead: f64,
        selected: Vec<ClipId>,
    ) -> MagicContext {
        MagicContext::from_project(project, prompt, playhead, selected)
    }

    #[test]
    fn the_evidence_prompt_plans_cut_vertical_music_title_and_dissolve() {
        let (project, ..) = timeline_project();
        let prompt = "剪成 10 秒，竖屏，配乐，开头加标题『Trip』，加一个叠化";
        let ctx = context(project.clone(), prompt, 0.0, Vec::new());
        let plan = plan(prompt, &ctx).expect("plan");
        assert!(!plan.is_empty());
        let target = apply_plan_draft(&project, &plan).expect("applies");
        assert_eq!(target.width, 1080);
        assert_eq!(target.height, 1920);
        // Cut to 10 s: nothing extends past it.
        assert!(target.clips.iter().all(|clip| clip.end() <= 10.0 + 1e-6));
        // Music bed on an audio track at 0, gain -2.
        let music = target
            .clips
            .iter()
            .find(|clip| {
                clip.kind == ClipKind::Audio
                    && clip.link_id.is_none()
                    && (clip.start - 0.0).abs() < 1e-6
            })
            .expect("music bed");
        assert_eq!(music.gain_db, -2.0);
        // A title at the start with the quoted words.
        let title = target
            .clips
            .iter()
            .find(|clip| clip.kind == ClipKind::Text)
            .expect("title");
        assert_eq!(title.text.string, "Trip");
        assert_eq!(title.start, 0.0);
        // A dissolve into the second shot.
        let dissolves = target
            .clips
            .iter()
            .filter(|clip| clip.transition_in.is_some())
            .count();
        assert!(dissolves >= 1);
        // The preview has one line per step with the action and target.
        let preview = plan.preview(Some(&project));
        assert!(preview.lines().count() == plan.steps.len());
        assert!(preview.contains("Trim") || preview.contains("Delete"));
    }

    #[test]
    fn english_prompt_cuts_and_adds_title_and_music() {
        let (project, ..) = timeline_project();
        let prompt = "make it 8 seconds vertical with music and a title \"Summer\"";
        let ctx = context(project.clone(), prompt, 0.0, Vec::new());
        let plan = plan(prompt, &ctx).expect("plan");
        let target = apply_plan_draft(&project, &plan).expect("applies");
        assert_eq!((target.width, target.height), (1080, 1920));
        assert!(target.clips.iter().all(|clip| clip.end() <= 8.0 + 1e-6));
        assert!(
            target
                .clips
                .iter()
                .any(|clip| clip.kind == ClipKind::Text && clip.text.string == "Summer")
        );
        assert!(
            target
                .clips
                .iter()
                .any(|clip| clip.kind == ClipKind::Audio && clip.link_id.is_none())
        );
    }

    #[test]
    fn pointed_edits_target_the_selected_clip() {
        let (project, ..) = timeline_project();
        let v1 = project.video_tracks[0].id;
        let second = project
            .clips
            .iter()
            .filter(|clip| clip.track_id == v1)
            .nth(1)
            .expect("second shot")
            .id;
        // "warm this clip, add a dissolve" on the selected clip.
        let prompt = "warm this clip, add a dissolve";
        let ctx = context(project.clone(), prompt, 0.0, vec![second]);
        let plan = plan(prompt, &ctx).expect("plan");
        let target = apply_plan_draft(&project, &plan).expect("applies");
        let clip = target.clip(second).expect("clip");
        let grade = clip.grade.as_ref().expect("grade");
        assert_eq!(grade.temperature, 15.0);
        assert_eq!(grade.look, None);
        assert_eq!(
            clip.transition_in.as_ref().map(|t| t.kind),
            Some(editroom_project::TransitionKind::Dissolve)
        );
        // Other clips are untouched.
        let first = target
            .clips
            .iter()
            .find(|clip| clip.track_id == v1 && clip.id != second)
            .expect("first shot");
        assert!(first.grade.is_none());
    }

    #[test]
    fn pointing_at_a_named_clip_and_removing_it_closes_the_gap() {
        let (project, ..) = timeline_project();
        let prompt = "删掉 @clip-c";
        let ctx = context(project.clone(), prompt, 0.0, Vec::new());
        let plan = plan(prompt, &ctx).expect("plan");
        let target = apply_plan_draft(&project, &plan).expect("applies");
        assert!(
            !target
                .clips
                .iter()
                .any(|clip| clip.asset_id.is_some_and(|id| id == project.assets[2].id))
        );
        assert!(target.duration() < project.duration());
    }

    #[test]
    fn split_at_time_and_marker_and_loudness_work() {
        let (project, ..) = timeline_project();
        let prompt = "在 00:10 切开，在 0:05 加标记 Intro";
        let ctx = context(project.clone(), prompt, 0.0, Vec::new());
        let split_plan = plan(prompt, &ctx).expect("plan");
        let target = apply_plan_draft(&project, &split_plan).expect("applies");
        assert!(target.clips.len() > project.clips.len());
        assert!(target.markers().iter().any(|m| m.name == "Intro"));
        // Every split clip is different after the blade.
        assert!(
            target
                .clips
                .iter()
                .any(|clip| (clip.end() - 10.0).abs() < 1e-3)
        );

        let loud = context(project.clone(), "响度归一化到 -14 LUFS", 0.0, Vec::new());
        let loud_plan = plan("响度归一化到 -14 LUFS", &loud).expect("plan");
        let target = apply_plan_draft(&project, &loud_plan).expect("applies");
        assert_eq!(
            target.other["loudness"]["targetLUFS"],
            serde_json::json!(-14.0)
        );
    }

    #[test]
    fn zoom_and_freeze_use_the_clip_under_the_playhead() {
        let (project, ..) = timeline_project();
        let prompt = "zoom in and freeze";
        let ctx = context(project.clone(), prompt, 3.0, Vec::new());
        let plan = plan(prompt, &ctx).expect("plan");
        let target = apply_plan_draft(&project, &plan).expect("applies");
        let zoomed = target
            .clips
            .iter()
            .find(|clip| clip.transform.as_ref().is_some_and(|t| t.zoom.is_some()))
            .expect("zoomed clip");
        let transform = zoomed.transform.as_ref().expect("transform");
        let zoom = transform.zoom.as_ref().expect("zoom");
        assert_eq!(zoom.mode, editroom_project::effects::ZoomMode::ZoomIn);
        assert_eq!(zoomed.freeze, Some(true));
    }

    #[test]
    fn auto_plan_builds_a_new_cut_from_the_library() {
        let mut project = Project::new(1920, 1080, 30.0);
        let _a = video_asset(&mut project, "clip-a", 12.0, true);
        let _b = video_asset(&mut project, "clip-b", 10.0, true);
        let _m = audio_asset(&mut project, "music", 20.0);
        let prompt = "make a 6 second vertical video with music and a title 'Trip'";
        let ctx = context(project.clone(), prompt, 0.0, Vec::new());
        let first_plan = plan(prompt, &ctx).expect("plan");
        let target = apply_plan_draft(&project, &first_plan).expect("applies");
        assert_eq!((target.width, target.height), (1080, 1920));
        assert!((target.duration() - 6.0).abs() < 0.2);
        assert!(target.clips.iter().any(|clip| clip.kind == ClipKind::Text));
        assert!(
            target
                .clips
                .iter()
                .any(|clip| clip.kind == ClipKind::Audio && clip.link_id.is_none())
        );
        // The same library always gives the same cut.
        let ctx2 = context(project.clone(), prompt, 0.0, Vec::new());
        let plan2 = plan(prompt, &ctx2).expect("plan again");
        assert_eq!(
            project_fingerprint(&apply_plan_draft(&project, &plan2).expect("applies")),
            project_fingerprint(&target)
        );
    }

    #[test]
    fn a_chinese_range_remove_does_not_panic_and_removes_the_range() {
        // Reported crash: byte-slicing `start - 12` inside a Chinese prompt
        // panicked (CLI exit 101) before the span was read.
        let (project, ..) = timeline_project();
        let prompt = "把视频从 5 秒到 8 秒剪掉";
        let ctx = context(project.clone(), prompt, 0.0, Vec::new());
        let plan = plan(prompt, &ctx).expect("plan");
        let target = apply_plan_draft(&project, &plan).expect("applies");
        assert!(
            (target.duration() - (project.duration() - 3.0)).abs() < 0.05,
            "3 s removed from {} -> {}",
            project.duration(),
            target.duration()
        );
        // The right-hand piece after the removed range now starts at 5 s.
        assert!(
            target
                .clips
                .iter()
                .any(|clip| (clip.start - 5.0).abs() < 0.05)
        );
    }

    #[test]
    fn pace_tightens_the_edit() {
        let (project, ..) = timeline_project();
        let prompt = "紧凑一点";
        let ctx = context(project.clone(), prompt, 0.0, Vec::new());
        let plan = plan(prompt, &ctx).expect("plan");
        let target = apply_plan_draft(&project, &plan).expect("applies");
        assert!(target.duration() < project.duration());
        assert!(
            target
                .clips
                .iter()
                .any(|clip| (clip.speed - 1.25).abs() < 1e-9)
        );

        let improved = LocalImprover::tighten(&project).expect("improve");
        let improved_project = apply_plan_draft(&project, &improved).expect("applies");
        assert!(improved_project.duration() < project.duration());
    }

    #[test]
    fn reorder_swaps_named_shots() {
        let (project, ..) = timeline_project();
        let prompt = "swap @clip-a and @clip-c";
        let ctx = context(project.clone(), prompt, 0.0, Vec::new());
        let plan = plan(prompt, &ctx).expect("plan");
        let target = apply_plan_draft(&project, &plan).expect("applies");
        let v1 = target.video_tracks[0].id;
        let first = target
            .clips
            .iter()
            .filter(|clip| clip.track_id == v1)
            .min_by(|a, b| {
                a.start
                    .partial_cmp(&b.start)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .expect("first shot");
        assert_eq!(first.asset_id, Some(project.assets[2].id));
        // The shots stay back to back.
        let mut shots: Vec<&Clip> = target.clips.iter().filter(|c| c.track_id == v1).collect();
        shots.sort_by(|a, b| {
            a.start
                .partial_cmp(&b.start)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for pair in shots.windows(2) {
            assert!((pair[0].end() - pair[1].start).abs() < 1e-6);
        }
    }

    #[test]
    fn empty_or_nonsense_requests_give_clear_errors() {
        let (project, ..) = timeline_project();
        let ctx = context(project.clone(), "hello there", 0.0, Vec::new());
        let error = plan("hello there", &ctx).expect_err("nothing to do");
        assert!(matches!(error, MagicError::NothingToDo(_)), "{error:?}");

        let empty = Project::new(1920, 1080, 30.0);
        let ctx = context(empty.clone(), "剪成 10 秒", 0.0, Vec::new());
        let error = plan("剪成 10 秒", &ctx).expect_err("no media");
        assert!(
            matches!(
                error,
                MagicError::NothingToDo(_) | MagicError::EmptyTimeline(_)
            ),
            "{error:?}"
        );
    }

    #[test]
    fn a_marker_mention_names_a_time_for_a_split_and_markers_parse() {
        let (mut project, ..) = timeline_project();
        project.markers = Some(vec![Marker::new(1.0, "Jump")]);
        let prompt = "在 @Jump 切开";
        let ctx = context(project.clone(), prompt, 0.0, Vec::new());
        let split_plan = plan(prompt, &ctx).expect("plan at the marker's time");
        let target = apply_plan_draft(&project, &split_plan).expect("applies");
        assert!(
            target
                .clips
                .iter()
                .any(|clip| (clip.end() - 1.0).abs() < 1e-3)
        );
        let prompt = "在 0:02 加标记 Intro";
        let ctx = context(project.clone(), prompt, 0.0, Vec::new());
        let marker_plan = plan(prompt, &ctx).expect("marker plan");
        let target = apply_plan_draft(&project, &marker_plan).expect("applies");
        assert!(
            target
                .markers()
                .iter()
                .any(|m| m.name == "Intro" && (m.time - 2.0).abs() < 1e-6)
        );
    }
}
